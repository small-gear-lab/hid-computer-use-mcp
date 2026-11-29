//! Firmware for the USB HID device (M5StickS3).
//!
//! It shows up to the target machine as a USB composite device (CDC serial, HID keyboard, HID
//! absolute mouse). The host sends commands over the CDC port (docs/protocol.md) and the device
//! replays them as HID. All the logic lives in `hid-device-core`, which is tested on the host;
//! this file only connects it to the hardware.
//!
//! Pins (docs/firmware/m5sticks3-hardware.md): USB D- = GPIO19, D+ = GPIO20 (native USB),
//! KEY1 = GPIO11 (emergency stop), KEY2 = GPIO12 (resume). The buttons have external pull-ups
//! and read low when pressed.
//!
//! The screen (`display.rs`) shows whether a host is connected, whether the stop is engaged and
//! how many requests were handled. Holding both buttons for two seconds opens a settings menu
//! (screen rotation), whose choices are kept in flash (`store.rs`).

#![no_std]
#![no_main]

use core::cell::Cell;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use embassy_executor::Spawner;
use embassy_futures::select::{Either3, select3};
use embassy_sync::blocking_mutex::Mutex as BlockingMutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::mutex::Mutex;
use embassy_time::{Duration, Instant, Timer};
use embassy_usb::class::cdc_acm::{CdcAcmClass, Receiver, Sender, State as CdcState};
use embassy_usb::class::hid::{
    Config as HidConfig, HidBootProtocol, HidSubclass, HidWriter, State as HidState,
};
use embassy_usb::driver::EndpointError;
use embassy_usb::{Builder, Config as UsbConfig, UsbDevice};
use esp_hal::Blocking;
use esp_hal::clock::CpuClock;
use esp_hal::efuse;
use esp_hal::gpio::{DriveMode, Input, InputConfig, Pull};
use esp_hal::i2c::master::{Config as I2cConfig, I2c};
use esp_hal::ledc::channel::{self, ChannelIFace};
use esp_hal::ledc::timer::{self, TimerIFace};
use esp_hal::ledc::{LSGlobalClkSource, Ledc, LowSpeed};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_hal::usb::otg::Usb;
use esp_hal::usb::otg::embassy_usb_device::{Config as OtgConfig, Driver};
use hid_device_core::buttons::{ButtonAction, MenuGesture, StopButtons};
use hid_device_core::display::{PIXELS, Power, Status};
use hid_device_core::menu::{Event as MenuEvent, Menu, Outcome as MenuOutcome};
use hid_device_core::program::{Program, Recorder, Step};
use hid_device_core::report::{
    KEYBOARD_DESCRIPTOR, KEYBOARD_REPORT_LEN, MOUSE_REPORT_ID, POINTER_DESCRIPTOR,
    POINTER_REPORT_MAX, REL_MOUSE_REPORT_ID,
};
use hid_device_core::settings::{DEFAULT_BRIGHTNESS, Rotation, Settings};
use hid_device_core::watchdog::Liveness;
use hid_device_core::{Device, HidReports, Line, LineReader, Reply};
use static_cell::StaticCell;

#[path = "../display.rs"]
mod display;
#[path = "../pm1.rs"]
mod pm1;
#[path = "../store.rs"]
mod store;

esp_bootloader_esp_idf::esp_app_desc!();

/// Boot progress, printed only with the `debug-log` feature (otherwise it compiles to nothing).
macro_rules! trace {
    ($($arg:tt)*) => {{
        #[cfg(feature = "debug-log")]
        esp_println::println!($($arg)*);
    }};
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    // Nothing useful can be done with the USB stack in an unknown state. The host's next
    // command times out, and the device is released by being unplugged or reset.
    // With `debug-log` the message is repeated, so a reader that connects later still gets it.
    #[cfg(feature = "debug-log")]
    loop {
        esp_println::println!("PANIC: {info}");
        esp_hal::delay::Delay::new().delay_millis(500);
    }
    #[cfg(not(feature = "debug-log"))]
    {
        let _ = info;
        loop {}
    }
}

const FIRMWARE: &str = env!("CARGO_PKG_VERSION");
const DEVICE: &str = "m5stick-s3";

// A development VID/PID pair (pid.codes test range). Replace before distributing devices.
const USB_VID: u16 = 0x1209;
const USB_PID: u16 = 0x0001;
/// The HID country code of Japan (the keyboard says it is a Japanese one).
const HID_COUNTRY_JAPAN: u8 = 15;

type UsbDriver = Driver<'static>;
type KeyboardWriter = HidWriter<'static, UsbDriver, KEYBOARD_REPORT_LEN>;
/// The pointer interface: the absolute and the relative mouse share this one endpoint (their
/// reports start with a report ID), because the ESP32-S3's USB core does not have enough endpoints
/// for one each (the fifth IN endpoint was never polled).
type PointerWriter = HidWriter<'static, UsbDriver, POINTER_REPORT_MAX>;

/// The device logic and the report recorder it drives. Locked only for the short, synchronous
/// work of handling a line; playing a program happens outside the lock.
struct Core {
    device: Device,
    reports: HidReports<Recorder>,
}

static CORE: Mutex<CriticalSectionRawMutex, Option<Core>> = Mutex::new(None);

/// The HID endpoints. Whoever plays a program holds this for the duration.
struct Writers {
    keyboard: KeyboardWriter,
    pointer: PointerWriter,
}

static WRITERS: Mutex<CriticalSectionRawMutex, Option<Writers>> = Mutex::new(None);

/// Set the instant a stop is engaged, before anything else, so a program that is being played
/// drops the rest of its presses at the next step.
static STOPPED: AtomicBool = AtomicBool::new(false);

/// A program has the serial port open (for the screen).
static HOST_CONNECTED: AtomicBool = AtomicBool::new(false);

/// Requests handled since power-up (for the screen).
static COMMANDS: AtomicU32 = AtomicU32::new(0);

/// The M5PM1's watchdog resets the device after this many seconds without a feed.
const WATCHDOG_SECONDS: u8 = 10;

/// Counters that say a task is still going round its loop (`hid_device_core::watchdog`): the screen
/// task feeds the watchdog only while these keep moving. The serial task's counts only while a host
/// is connected, because without one it waits for as long as it takes.
static BUTTON_BEAT: AtomicU32 = AtomicU32::new(0);
static SERIAL_BEAT: AtomicU32 = AtomicU32::new(0);

fn beat(counter: &AtomicU32) {
    counter.fetch_add(1, Ordering::Relaxed);
}

/// The settings menu while it is open (it takes over the buttons and the screen).
static MENU: BlockingMutex<CriticalSectionRawMutex, Cell<Option<Menu>>> =
    BlockingMutex::new(Cell::new(None));

/// How the screen is turned: 0 = `Rotation::Normal`, 1 = `Rotation::Flipped`. The screen task turns
/// the panel when this changes.
static ROTATION: AtomicU8 = AtomicU8::new(0);

/// The backlight in percent. The screen task sets the PWM duty when this changes.
static BRIGHTNESS: AtomicU8 = AtomicU8::new(DEFAULT_BRIGHTNESS);

/// Makes `settings` the ones in force: the screen task turns and dims the panel when it sees them.
fn apply(settings: Settings) {
    ROTATION.store(settings.rotation as u8, Ordering::Relaxed);
    BRIGHTNESS.store(settings.brightness, Ordering::Relaxed);
}

fn brightness() -> u8 {
    BRIGHTNESS.load(Ordering::Relaxed)
}

fn rotation() -> Rotation {
    match ROTATION.load(Ordering::Relaxed) {
        1 => Rotation::Flipped,
        _ => Rotation::Normal,
    }
}

/// Lines the device volunteers (stop and resume events), written out by the CDC task.
static EVENTS: Channel<CriticalSectionRawMutex, Reply, 4> = Channel::new();

fn now_ms() -> u64 {
    Instant::now().as_millis()
}

/// How long a HID report may wait to be taken by the host. A report is taken at the endpoint's next
/// poll, a few milliseconds away; an endpoint the host does not poll would otherwise hold a write
/// (and with it the whole CDC task, so the device would stop answering) for ever.
const REPORT_TIMEOUT: Duration = Duration::from_millis(200);

/// Writes one HID report with a time limit (`REPORT_TIMEOUT`). `false` if the host did not take it.
/// A macro, because the three writers are different types with the same `write`.
macro_rules! write_report {
    ($name:expr, $writer:expr, $report:expr) => {{
        match embassy_time::with_timeout(REPORT_TIMEOUT, $writer.write($report)).await {
            Ok(Ok(())) => true,
            Ok(Err(_e)) => {
                trace!("hid: {} write failed: {:?}", $name, _e);
                false
            }
            Err(_) => {
                trace!(
                    "hid: {} write timed out (the host is not polling it)",
                    $name
                );
                false
            }
        }
    }};
}

/// Plays a recorded program on the HID endpoints. While stopped, only the steps that release
/// things are played (see `Program::next_step`). A report the host does not take within
/// `REPORT_TIMEOUT` ends the program.
async fn play(mut program: Program) {
    let mut guard = WRITERS.lock().await;
    let Some(writers) = guard.as_mut() else {
        return;
    };
    while let Some(step) = program.next_step(STOPPED.load(Ordering::SeqCst)) {
        beat(&SERIAL_BEAT);
        let taken = match step {
            Step::Keyboard(report) => write_report!("keyboard", writers.keyboard, &report),
            Step::Mouse(report) => {
                let mut out = [0u8; POINTER_REPORT_MAX];
                out[0] = MOUSE_REPORT_ID;
                out[1..1 + report.len()].copy_from_slice(&report);
                write_report!("mouse", writers.pointer, &out[..1 + report.len()])
            }
            Step::RelMouse(report) => {
                let mut out = [0u8; POINTER_REPORT_MAX];
                out[0] = REL_MOUSE_REPORT_ID;
                out[1..1 + report.len()].copy_from_slice(&report);
                write_report!("relative mouse", writers.pointer, &out[..1 + report.len()])
            }
            Step::Wait(ms) => {
                // In slices, so that a long wait is not taken for a stuck task.
                let mut left = ms as u64;
                while left > 0 {
                    let slice = left.min(1_000);
                    Timer::after_millis(slice).await;
                    left -= slice;
                    beat(&SERIAL_BEAT);
                }
                true
            }
        };
        if !taken {
            break;
        }
    }
}

/// Handles one request line: works the command out, plays it, and returns the response.
async fn handle(line: &[u8]) -> Reply {
    COMMANDS.fetch_add(1, Ordering::Relaxed);
    let mut reply = Reply::new();
    let program = {
        let mut guard = CORE.lock().await;
        let core = guard.as_mut().expect("initialised in main");
        core.device
            .handle_line(line, now_ms(), &mut core.reports, &mut reply);
        core.reports.usb().take()
    };
    // The answer goes out after the action has been handed to the USB stack.
    play(program).await;
    reply
}

/// Releases everything, for a lost host or a stop.
async fn release_everything(disconnect: bool) {
    let program = {
        let mut guard = CORE.lock().await;
        let core = guard.as_mut().expect("initialised in main");
        if disconnect {
            core.device.on_disconnect(&mut core.reports);
        } else {
            hid_device_core::Hid::release_all(&mut core.reports);
        }
        core.reports.usb().take()
    };
    play(program).await;
}

/// Writes one line to the CDC port, split into packets, ending with a zero-length packet when
/// the last one was full (so the host sees the end of the transfer).
async fn write_line(
    sender: &mut Sender<'static, UsbDriver>,
    line: &str,
) -> Result<(), EndpointError> {
    let max = sender.max_packet_size() as usize;
    let bytes = line.as_bytes();
    for chunk in bytes.chunks(max) {
        sender.write_packet(chunk).await?;
    }
    sender.write_packet(b"\n").await?;
    Ok(())
}

#[embassy_executor::task]
async fn usb_task(mut usb: UsbDevice<'static, UsbDriver>) -> ! {
    usb.run().await
}

#[embassy_executor::task]
async fn cdc_task(
    mut sender: Sender<'static, UsbDriver>,
    mut receiver: Receiver<'static, UsbDriver>,
) -> ! {
    let mut packet = [0u8; 64];
    loop {
        receiver.wait_connection().await;
        sender.wait_connection().await;
        beat(&SERIAL_BEAT);
        HOST_CONNECTED.store(true, Ordering::Relaxed);
        let mut lines = LineReader::new();

        'connected: loop {
            beat(&SERIAL_BEAT);
            let event = EVENTS.receive();
            let incoming = receiver.read_packet(&mut packet);
            let idle = Timer::after(Duration::from_secs(1));
            match select3(incoming, event, idle).await {
                Either3::First(Ok(n)) => {
                    for byte in &packet[..n] {
                        let reply = match lines.push(*byte) {
                            Some(Line::Complete(line)) => handle(line).await,
                            Some(Line::TooLong) => {
                                let mut guard = CORE.lock().await;
                                let core = guard.as_mut().expect("initialised in main");
                                let mut reply = Reply::new();
                                core.device.line_too_long(&mut reply);
                                reply
                            }
                            None => continue,
                        };
                        if write_line(&mut sender, &reply).await.is_err() {
                            break 'connected;
                        }
                    }
                }
                // The port was closed or unplugged: let go of everything.
                Either3::First(Err(EndpointError::Disabled)) => break 'connected,
                // A packet larger than the buffer cannot happen (the endpoint's maximum is 64
                // bytes); if it ever does, there is nothing to act on.
                Either3::First(Err(EndpointError::BufferOverflow)) => {}
                Either3::Second(event) => {
                    if write_line(&mut sender, &event).await.is_err() {
                        break 'connected;
                    }
                }
                Either3::Third(()) => {
                    // A held button that nobody releases is let go after ten quiet seconds.
                    let program = {
                        let mut guard = CORE.lock().await;
                        let core = guard.as_mut().expect("initialised in main");
                        if core.device.tick(now_ms(), &mut core.reports) {
                            core.reports.usb().take()
                        } else {
                            Program::new()
                        }
                    };
                    play(program).await;
                }
            }
        }
        HOST_CONNECTED.store(false, Ordering::Relaxed);
        release_everything(true).await;
    }
}

/// The emergency stop: first the flag, so a program being played stops at once; then the device
/// state; then the releases, which are allowed to play while stopped.
async fn engage_stop() {
    STOPPED.store(true, Ordering::SeqCst);
    let (event, program) = {
        let mut guard = CORE.lock().await;
        let core = guard.as_mut().expect("initialised in main");
        let mut event = Reply::new();
        core.device.press_stop(&mut core.reports, &mut event);
        (event, core.reports.usb().take())
    };
    play(program).await;
    let _ = EVENTS.try_send(event);
}

async fn resume() {
    let event = {
        let mut guard = CORE.lock().await;
        let core = guard.as_mut().expect("initialised in main");
        let mut event = Reply::new();
        core.device.release_stop(&mut event);
        event
    };
    STOPPED.store(false, Ordering::SeqCst);
    let _ = EVENTS.try_send(event);
}

/// KEY1 stops and KEY2 resumes; both held for two seconds open the settings menu, where KEY1 moves
/// the cursor and KEY2 chooses (`hid_device_core::menu`). The menu opens with the device stopped and
/// leaves it stopped, so nothing is sent to the target while it is used, and KEY2 resumes afterwards.
#[embassy_executor::task]
async fn button_task(
    key1: Input<'static>,
    key2: Input<'static>,
    mut store: store::Store,
    mut settings: Settings,
) -> ! {
    let mut buttons = StopButtons::new();
    let mut gesture = MenuGesture::new();
    loop {
        beat(&BUTTON_BEAT);
        // Pressed = low (external pull-up, switch to ground).
        let action = buttons.update(key1.is_low(), key2.is_low(), now_ms());
        let (held1, held2) = buttons.held();
        let opened = gesture.update(held1, held2, now_ms());
        match MENU.lock(|menu| menu.get()) {
            Some(mut menu) => {
                let event = match action {
                    Some(ButtonAction::Stop) => Some(MenuEvent::Next),
                    Some(ButtonAction::Resume) => Some(MenuEvent::Select),
                    None => None,
                };
                if let Some(event) = event {
                    match menu.press(event) {
                        MenuOutcome::None => MENU.lock(|m| m.set(Some(menu))),
                        MenuOutcome::Changed => {
                            // Turn or dim the screen now, so the choice can be seen.
                            apply(menu.settings());
                            MENU.lock(|m| m.set(Some(menu)));
                        }
                        MenuOutcome::Exit { save } => {
                            MENU.lock(|m| m.set(None));
                            if save {
                                settings = menu.settings();
                                let _saved = store.save(&settings);
                                trace!("settings: saved = {}", _saved);
                            }
                        }
                    }
                }
            }
            None if opened => {
                engage_stop().await;
                MENU.lock(|m| m.set(Some(Menu::open(settings))));
            }
            None => match action {
                Some(ButtonAction::Stop) => engage_stop().await,
                Some(ButtonAction::Resume) => resume().await,
                None => {}
            },
        }
        Timer::after_millis(10).await;
    }
}

/// Keeps the screen in step with the device: redraws only when something shown has changed.
#[embassy_executor::task]
async fn display_task(
    mut panel: display::Panel,
    mut i2c: I2c<'static, Blocking>,
    frame: &'static mut [u16; PIXELS],
    bytes: &'static mut [u8; 2 * display::CHUNK_PIXELS],
) -> ! {
    let mut turned = rotation();
    panel.init(turned).await;
    // The first picture goes in with the backlight off, and the backlight comes on after it, so
    // the panel's memory is never seen full of noise.
    let first = Status::default();
    panel.draw(&first, frame, bytes);
    let mut lit = brightness();
    panel.set_brightness(lit);
    let mut shown = Some(first);
    let mut power: Option<Power> = None;
    let mut liveness = Liveness::<2>::new();
    loop {
        // The watchdog is fed only while the other tasks are going round; if one is stuck, the
        // chip resets the device a few seconds later, and the host sees it plugged in anew with
        // every key and button let go.
        let marks = [
            Some(BUTTON_BEAT.load(Ordering::Relaxed)),
            HOST_CONNECTED
                .load(Ordering::Relaxed)
                .then_some(SERIAL_BEAT.load(Ordering::Relaxed)),
        ];
        if liveness.alive(now_ms(), marks) {
            let _fed = pm1::watchdog_feed(&mut i2c);
        }
        // A failed read keeps the last good one on the screen.
        power = pm1::read_power(&mut i2c).or(power);
        let status = Status {
            host: HOST_CONNECTED.load(Ordering::Relaxed),
            stopped: STOPPED.load(Ordering::SeqCst),
            commands: COMMANDS.load(Ordering::Relaxed),
            power,
            menu: MENU.lock(|menu| menu.get()),
        };
        // A new rotation turns the panel, and the whole picture has to be drawn again.
        if rotation() != turned {
            turned = rotation();
            panel.set_rotation(turned);
            shown = None;
        }
        if brightness() != lit {
            lit = brightness();
            panel.set_brightness(lit);
        }
        if shown != Some(status) {
            panel.draw(&status, frame, bytes);
            shown = Some(status);
        }
        Timer::after_millis(200).await;
    }
}

#[esp_rtos::main]
async fn main(spawner: Spawner) -> ! {
    trace!("boot: main started");
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    trace!("boot: esp_hal::init done");

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    trace!("boot: esp_rtos::start done");

    // The settings kept in flash (the screen's rotation and brightness), read before anything is drawn.
    let mut store = store::Store::new(peripherals.FLASH);
    let settings = store.load();
    apply(settings);
    trace!(
        "settings: rotation flipped = {}, brightness = {}",
        settings.rotation == Rotation::Flipped,
        settings.brightness
    );

    // The buttons have external pull-ups, so no internal pull is needed.
    let input = InputConfig::default().with_pull(Pull::None);
    let key1 = Input::new(peripherals.GPIO11, input);
    let key2 = Input::new(peripherals.GPIO12, input);

    // Native USB on GPIO20 (D+) and GPIO19 (D-). The board is bus powered, so no VBUS sensing.
    static EP_OUT_BUFFER: StaticCell<[u8; 256]> = StaticCell::new();
    let ep_out_buffer = EP_OUT_BUFFER.init([0; 256]);
    trace!("boot: about to take over the USB pins (the JTAG-serial log ends here)");
    let usb = Usb::new_fs(peripherals.USB_FS, peripherals.GPIO20, peripherals.GPIO19);
    let mut otg = OtgConfig::default();
    otg.vbus_detection = false;
    let driver = Driver::new(usb, ep_out_buffer, otg);

    let mut config = UsbConfig::new(USB_VID, USB_PID);
    config.manufacturer = Some("Small Gear Lab");
    config.product = Some("HID computer-use device");
    // The serial number is the chip's own MAC address (12 hex digits), so every unit is told apart and
    // Windows keeps its per-device settings for it. Written by hand: no integer formatting here (the
    // shipped `core` formats integers wrongly, see docs/firmware/toolchain.md).
    static SERIAL: StaticCell<[u8; 12]> = StaticCell::new();
    let serial = SERIAL.init([b'0'; 12]);
    for (i, byte) in efuse::base_mac_address()
        .as_bytes()
        .iter()
        .take(6)
        .enumerate()
    {
        serial[2 * i] = b"0123456789ABCDEF"[(byte >> 4) as usize];
        serial[2 * i + 1] = b"0123456789ABCDEF"[(byte & 0x0F) as usize];
    }
    config.serial_number = core::str::from_utf8(serial).ok();
    config.max_power = 100;
    config.self_powered = false;

    static CONFIG_DESCRIPTOR: StaticCell<[u8; 256]> = StaticCell::new();
    static BOS_DESCRIPTOR: StaticCell<[u8; 64]> = StaticCell::new();
    static MSOS_DESCRIPTOR: StaticCell<[u8; 64]> = StaticCell::new();
    static CONTROL_BUF: StaticCell<[u8; 64]> = StaticCell::new();
    let mut builder = Builder::new(
        driver,
        config,
        CONFIG_DESCRIPTOR.init([0; 256]),
        BOS_DESCRIPTOR.init([0; 64]),
        MSOS_DESCRIPTOR.init([0; 64]),
        CONTROL_BUF.init([0; 64]),
    );

    // Interface 1-2: CDC ACM, the control channel to the host.
    static CDC_STATE: StaticCell<CdcState<'static>> = StaticCell::new();
    let cdc = CdcAcmClass::new(&mut builder, CDC_STATE.init(CdcState::new()), 64);

    // Interface 3: boot keyboard (input only; the LED output report is accepted over the
    // control endpoint).
    static KEYBOARD_STATE: StaticCell<HidState<'static>> = StaticCell::new();
    let keyboard: KeyboardWriter = HidWriter::new(
        &mut builder,
        KEYBOARD_STATE.init(HidState::new()),
        HidConfig {
            report_descriptor: KEYBOARD_DESCRIPTOR,
            request_handler: None,
            poll_ms: 5,
            max_packet_size: KEYBOARD_REPORT_LEN as u16,
            hid_subclass: HidSubclass::Boot,
            hid_boot_protocol: HidBootProtocol::Keyboard,
            // Says "Japan" to hosts that look at the country code. Which keys get through depends on
            // the report descriptor (the usages it declares) and on the host's keyboard layout.
            country_code: HID_COUNTRY_JAPAN,
        },
    );

    // Interface 4: the pointer, an absolute mouse (report ID 1) and a relative mouse (report ID 2) in
    // one interface. Not a boot device: the boot protocol is relative only.
    static POINTER_STATE: StaticCell<HidState<'static>> = StaticCell::new();
    let pointer: PointerWriter = HidWriter::new(
        &mut builder,
        POINTER_STATE.init(HidState::new()),
        HidConfig {
            report_descriptor: &POINTER_DESCRIPTOR,
            request_handler: None,
            poll_ms: 5,
            max_packet_size: POINTER_REPORT_MAX as u16,
            hid_subclass: HidSubclass::No,
            hid_boot_protocol: HidBootProtocol::None,
            country_code: 0,
        },
    );

    let usb_device = builder.build();

    *CORE.lock().await = Some(Core {
        device: Device::new(FIRMWARE, DEVICE),
        reports: HidReports::new(Recorder::new()),
    });
    *WRITERS.lock().await = Some(Writers { keyboard, pointer });

    let (sender, receiver) = cdc.split();
    spawner.spawn(usb_task(usb_device).unwrap());
    spawner.spawn(cdc_task(sender, receiver).unwrap());
    spawner.spawn(button_task(key1, key2, store, settings).unwrap());

    // The M5PM1 switches the rail the LCD is on; do it before the panel is started.
    let mut i2c = I2c::new(peripherals.I2C0, I2cConfig::default())
        .expect("a valid I2C configuration")
        .with_sda(peripherals.GPIO47)
        .with_scl(peripherals.GPIO48);
    let l3b_answered = pm1::enable_l3b(&mut i2c);
    let _ = l3b_answered; // only read by `trace!` under `debug-log`
    trace!("pm1: l3b answered = {}", l3b_answered);
    // From here the screen task has to feed it; it starts a moment from now.
    let watchdog_started = pm1::watchdog_start(&mut i2c, WATCHDOG_SECONDS);
    let _ = watchdog_started; // only read by `trace!` under `debug-log`
    trace!("pm1: watchdog started = {}", watchdog_started);

    // The backlight is driven by PWM: 20 kHz, so that it neither flickers nor sings, 8 bits of duty. It
    // starts off (duty 0); the screen task lights it to the set brightness once the first picture is in.
    let mut ledc = Ledc::new(peripherals.LEDC);
    ledc.set_global_slow_clock(LSGlobalClkSource::APBClk);
    static BACKLIGHT_TIMER: StaticCell<timer::Timer<'static, LowSpeed>> = StaticCell::new();
    let backlight_timer = BACKLIGHT_TIMER.init(ledc.timer::<LowSpeed>(timer::Number::Timer0));
    backlight_timer
        .configure(timer::config::Config {
            duty: timer::config::Duty::Duty8Bit,
            clock_source: timer::LSClockSource::APBClk,
            frequency: Rate::from_khz(20),
        })
        .expect("a valid PWM timer for the backlight");
    let mut backlight = ledc.channel::<LowSpeed>(channel::Number::Channel0, peripherals.GPIO38);
    backlight
        .configure(channel::config::Config {
            timer: &*backlight_timer,
            duty_pct: 0,
            drive_mode: DriveMode::PushPull,
        })
        .expect("a valid PWM channel for the backlight");

    static FRAME: StaticCell<[u16; PIXELS]> = StaticCell::new();
    static PANEL_BYTES: StaticCell<[u8; 2 * display::CHUNK_PIXELS]> = StaticCell::new();
    let panel = display::Panel::new(display::Pins {
        spi: peripherals.SPI2,
        sck: peripherals.GPIO40,
        mosi: peripherals.GPIO39,
        cs: peripherals.GPIO41,
        dc: peripherals.GPIO45,
        reset: peripherals.GPIO21,
        backlight,
    });
    spawner.spawn(
        display_task(
            panel,
            i2c,
            FRAME.init([0; PIXELS]),
            PANEL_BYTES.init([0; 2 * display::CHUNK_PIXELS]),
        )
        .unwrap(),
    );

    loop {
        Timer::after(Duration::from_secs(3600)).await;
    }
}

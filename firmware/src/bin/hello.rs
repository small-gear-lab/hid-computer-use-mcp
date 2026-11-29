#![no_std]
#![no_main]
// Temporary bring-up binary. It formats a few integers into a probe that records what the
// formatter does (how many writes, how long, which bytes) in RAM, so the result can be read with
// OpenOCD (`mdw LOG 64`) when the serial console cannot be read. It also lights the backlight.
use core::fmt::Write;

use esp_hal::{
    delay::Delay,
    gpio::{Level, Output, OutputConfig},
    main,
};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("PANIC: {info}");
    loop {}
}

/// Eight words per probe: result (1 ok, 2 error), calls, first three lengths, first three bytes.
#[unsafe(no_mangle)]
pub static mut LOG: [u32; 64] = [0; 64];

struct Probe {
    slot: usize,
    calls: usize,
}

impl Write for Probe {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let base = self.slot * 8;
        if self.calls < 3 {
            unsafe {
                LOG[base + 2 + self.calls] = s.len() as u32;
                LOG[base + 5 + self.calls] = s.as_bytes().first().copied().unwrap_or(0) as u32;
            }
        }
        self.calls += 1;
        Ok(())
    }
}

fn probe(slot: usize, run: impl FnOnce(&mut Probe) -> core::fmt::Result) {
    let mut p = Probe { slot, calls: 0 };
    let result = run(&mut p);
    unsafe {
        LOG[slot * 8] = if result.is_ok() { 1 } else { 2 };
        LOG[slot * 8 + 1] = p.calls as u32;
    }
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());
    let mut bl = Output::new(p.GPIO38, Level::High, OutputConfig::default());
    // Slot 7 is a marker that the probes ran.
    probe(0, |p| write!(p, "{}", 5u8));
    probe(1, |p| write!(p, "{}", 12345u32));
    probe(2, |p| write!(p, "{}", 1234567890123u64));
    probe(3, |p| write!(p, "{}", -42i32));
    probe(4, |p| write!(p, "{:x}", 0xbeefu32));
    probe(5, |p| write!(p, "{}", "abc"));
    probe(6, |p| write!(p, "{:?}", 7u32));
    unsafe { LOG[7 * 8] = 0xd0ae };
    let d = Delay::new();
    loop {
        bl.toggle();
        d.delay_millis(500);
    }
}

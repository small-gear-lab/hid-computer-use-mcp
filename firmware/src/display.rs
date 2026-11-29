//! The M5StickS3's screen: a 1.14" ST7789 panel (135x240, used in landscape) on SPI2.
//! What is drawn comes from `hid_device_core::display`; this file only talks to the panel.
//!
//! Pins (docs/firmware/m5sticks3-hardware.md): MOSI 39, SCK 40, CS 41, DC 45, RESET 21, backlight 38.
//!
//! Checked on a unit (photo of the screen): the scan direction (`MADCTL`) and the colour order are
//! right, the text reads correctly. The row offset was first 52 and left the bottom row of the screen
//! showing stale memory (a thin bright line); the first visible row is 53 in the usual landscape
//! (`MADCTL` 0x60) and 52 with the picture turned half a turn (0xA0, used here). If a different unit shows
//! the picture shifted, `COLUMN_OFFSET` and `ROW_OFFSET` are what to change.

use embassy_time::Timer;
use esp_hal::Blocking;
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::peripherals::{GPIO21, GPIO38, GPIO39, GPIO40, GPIO41, GPIO45, SPI2};
use esp_hal::spi::Mode;
use esp_hal::spi::master::{Config, Spi};
use esp_hal::time::Rate;
use hid_device_core::display::{self, HEIGHT, PIXELS, Status, WIDTH};

/// Where the 240x135 window starts inside the controller's 320x240 memory, in landscape.
const COLUMN_OFFSET: u16 = 40;
const ROW_OFFSET: u16 = 52;
/// Memory access control: rows and columns exchanged (landscape), mirrored in y, RGB order. This
/// is the picture turned half a turn from the usual landscape (0x60); the first visible row moves
/// from 53 to 52 with it (240 - (53 + 135)).
const MADCTL: u8 = 0xA0;

/// The backlight is lit when the pin is high. Measured on a unit; the schematic shows a PMOS in
/// the path, which suggested the opposite, so the polarity stays one constant.
pub const BACKLIGHT_ON_IS_LOW: bool = false;

const SWRESET: u8 = 0x01;
const SLPOUT: u8 = 0x11;
const INVON: u8 = 0x21;
const NORON: u8 = 0x13;
const DISPON: u8 = 0x29;
const CASET: u8 = 0x2A;
const RASET: u8 = 0x2B;
const RAMWR: u8 = 0x2C;
const MADCTL_REG: u8 = 0x36;
const COLMOD: u8 = 0x3A;

/// Pixels per SPI write, so the byte buffer stays small.
pub const CHUNK_PIXELS: usize = 1024;

pub struct Panel {
    spi: Spi<'static, Blocking>,
    cs: Output<'static>,
    dc: Output<'static>,
    reset: Output<'static>,
    backlight: Output<'static>,
}

pub struct Pins {
    pub spi: SPI2<'static>,
    pub sck: GPIO40<'static>,
    pub mosi: GPIO39<'static>,
    pub cs: GPIO41<'static>,
    pub dc: GPIO45<'static>,
    pub reset: GPIO21<'static>,
    pub backlight: GPIO38<'static>,
}

impl Panel {
    pub fn new(pins: Pins) -> Self {
        let config = Config::default()
            .with_frequency(Rate::from_mhz(20))
            .with_mode(Mode::_0);
        let spi = Spi::new(pins.spi, config)
            .expect("a valid SPI configuration")
            .with_sck(pins.sck)
            .with_mosi(pins.mosi);
        let out = OutputConfig::default();
        Self {
            spi,
            cs: Output::new(pins.cs, Level::High, out),
            dc: Output::new(pins.dc, Level::High, out),
            reset: Output::new(pins.reset, Level::High, out),
            // Started off; `backlight` turns it on once the first picture is in the panel.
            backlight: Output::new(pins.backlight, Level::Low, out),
        }
    }

    fn command(&mut self, command: u8, data: &[u8]) {
        self.cs.set_low();
        self.dc.set_low();
        let _ = self.spi.write(&[command]);
        if !data.is_empty() {
            self.dc.set_high();
            let _ = self.spi.write(data);
        }
        self.cs.set_high();
    }

    /// Resets and starts the panel. Waits with timers, so USB keeps being served meanwhile.
    pub async fn init(&mut self) {
        self.reset.set_low();
        Timer::after_millis(20).await;
        self.reset.set_high();
        Timer::after_millis(120).await;
        self.command(SWRESET, &[]);
        Timer::after_millis(150).await;
        self.command(SLPOUT, &[]);
        Timer::after_millis(120).await;
        self.command(COLMOD, &[0x55]); // 16 bits per pixel
        self.command(MADCTL_REG, &[MADCTL]);
        self.command(INVON, &[]); // these panels are wired inverted
        self.command(NORON, &[]);
        Timer::after_millis(10).await;
        self.command(DISPON, &[]);
        Timer::after_millis(20).await;
    }

    /// Switches the backlight. `on_level` is the pin level that lights it (low, if the PMOS
    /// reading of the schematic is right), so the polarity is one constant.
    pub fn backlight(&mut self, on: bool) {
        let level = if on == BACKLIGHT_ON_IS_LOW {
            Level::Low
        } else {
            Level::High
        };
        self.backlight.set_level(level);
    }

    /// Draws the whole screen for `status`. `frame` and `bytes` are work areas.
    pub fn draw(&mut self, status: &Status, frame: &mut [u16; PIXELS], bytes: &mut [u8]) {
        status.render(frame);
        let x0 = COLUMN_OFFSET;
        let x1 = COLUMN_OFFSET + WIDTH as u16 - 1;
        let y0 = ROW_OFFSET;
        let y1 = ROW_OFFSET + HEIGHT as u16 - 1;
        self.command(
            CASET,
            &[(x0 >> 8) as u8, x0 as u8, (x1 >> 8) as u8, x1 as u8],
        );
        self.command(
            RASET,
            &[(y0 >> 8) as u8, y0 as u8, (y1 >> 8) as u8, y1 as u8],
        );
        self.cs.set_low();
        self.dc.set_low();
        let _ = self.spi.write(&[RAMWR]);
        self.dc.set_high();
        for chunk in frame.chunks(CHUNK_PIXELS) {
            let out = &mut bytes[..chunk.len() * 2];
            display::to_panel_bytes(chunk, out);
            let _ = self.spi.write(out);
        }
        self.cs.set_high();
    }
}

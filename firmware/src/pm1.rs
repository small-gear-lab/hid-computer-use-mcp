//! A little of the M5PM1 power-management chip (I2C 0x6E on GPIO47 SDA / GPIO48 SCL), the part
//! this firmware needs: switching its GPIO2, which is the enable (`PYG2_L3B_EN`) of the 3V3_L3B rail.
//! The LCD is listed on that rail in the schematic's power overview (docs/firmware/m5sticks3-hardware.md),
//! and the factory firmware has to switch it on, because the chip does not do it by itself.
//!
//! Registers (M5PM1 datasheet, GPIO section): `GPIO_MODE` 0x10 (1 = output), `GPIO_OUT` 0x11,
//! `GPIO_DRV` 0x13 (0 = push-pull, 1 = open drain; open drain is the default), `GPIO_FUNC0` 0x16
//! (bits 5:4 of GPIO2; 00 = plain GPIO).

use esp_hal::Blocking;
use esp_hal::i2c::master::I2c;
use hid_device_core::display::Power;

const ADDRESS: u8 = 0x6E;
const GPIO_MODE: u8 = 0x10;
const GPIO_OUT: u8 = 0x11;
const GPIO_DRV: u8 = 0x13;
const GPIO_FUNC0: u8 = 0x16;
const PWR_SRC: u8 = 0x04;
const GPIO_IN: u8 = 0x12;
const VBAT_L: u8 = 0x22;
const VBAT_H: u8 = 0x23;

/// Sets or clears the bits of `mask` in a register. False if the chip did not answer.
fn modify(i2c: &mut I2c<'_, Blocking>, register: u8, mask: u8, set: bool) -> bool {
    let mut value = [0u8];
    if i2c.write_read(ADDRESS, &[register], &mut value).is_err() {
        return false;
    }
    let new = if set {
        value[0] | mask
    } else {
        value[0] & !mask
    };
    i2c.write(ADDRESS, &[register, new]).is_ok()
}

/// Drives the M5PM1's GPIO2 high as a push-pull output (switches the 3V3_L3B rail on).
/// Returns whether the chip answered every step.
pub fn enable_l3b(i2c: &mut I2c<'_, Blocking>) -> bool {
    const GPIO2: u8 = 1 << 2;
    let mut ok = modify(i2c, GPIO_FUNC0, 0b0011_0000, false); // plain GPIO
    ok &= modify(i2c, GPIO_DRV, GPIO2, false); // push-pull
    ok &= modify(i2c, GPIO_OUT, GPIO2, true); // high before it becomes an output
    ok &= modify(i2c, GPIO_MODE, GPIO2, true); // output
    ok
}

/// The software watchdog (M5PM1 datasheet, system registers): `WDT_CNT` is a countdown in seconds
/// that is 0 (off) after power-up, and writing 0xA5 to `WDT_KEY` reloads it. When it runs out the
/// chip resets the system. Entering the download mode stops it.
const WDT_CNT: u8 = 0x0A;
const WDT_KEY: u8 = 0x0B;
const WDT_FEED: u8 = 0xA5;

/// Starts the watchdog with a countdown of `seconds` (1 to 255). False if the chip did not answer.
pub fn watchdog_start(i2c: &mut I2c<'_, Blocking>, seconds: u8) -> bool {
    i2c.write(ADDRESS, &[WDT_CNT, seconds]).is_ok() && watchdog_feed(i2c)
}

/// Reloads the countdown. False if the chip did not answer.
pub fn watchdog_feed(i2c: &mut I2c<'_, Blocking>) -> bool {
    i2c.write(ADDRESS, &[WDT_KEY, WDT_FEED]).is_ok()
}

fn read(i2c: &mut I2c<'_, Blocking>, register: u8) -> Option<u8> {
    let mut value = [0u8];
    i2c.write_read(ADDRESS, &[register], &mut value).ok()?;
    Some(value[0])
}

/// The battery and the charger. `None` if the chip did not answer.
///
/// `PWR_SRC` (0x04): bit 2 battery valid, bit 0 5VIN (USB) valid. `VBAT_L/H` (0x22/0x23): the
/// battery voltage in mV. The charger's status pin is wired to the M5PM1's GPIO0 (`PYG0_CHG_STAT`
/// in the schematic) and is read here as an input; **low is taken to mean charging** (the usual
/// polarity of a charger's status pin), with USB present. Checked on units: a battery below full
/// with USB present reads low and shows CHARGING, a full one reads high.
pub fn read_power(i2c: &mut I2c<'_, Blocking>) -> Option<Power> {
    let source = read(i2c, PWR_SRC)?;
    let low = read(i2c, VBAT_L)?;
    let high = read(i2c, VBAT_H)?;
    let gpio = read(i2c, GPIO_IN)?;
    let millivolts = u16::from_le_bytes([low, high]);
    let usb = source & 0b001 != 0;
    Some(Power {
        battery_cv: millivolts / 10,
        battery: source & 0b100 != 0,
        usb,
        charging: usb && gpio & 1 == 0,
    })
}

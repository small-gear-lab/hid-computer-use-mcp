# M5StickS3 hardware facts used by the firmware

Everything here was read from M5Stack's published documents and is what the firmware relies
on. Most of it was checked on a unit (the pins, the buttons, USB, the screen); what is still open is
listed at the end.

Sources (official, M5Stack):

- Product page: <https://docs.m5stack.com/en/core/StickS3>
- Schematic, `K150_Stick_S3_PRJ_V0.6_20251111` (4 pages), linked from the product page:
  <https://m5stack-doc.oss-cn-shenzhen.aliyuncs.com/1207/K150_Stick_S3_PRJ_V0.6_20251111_2025_11_17_16_10_24.pdf>
- M5PM1 power-management IC datasheet:
  <https://m5stack-doc.oss-cn-shenzhen.aliyuncs.com/1207/M5PM1_Datasheet_EN.pdf>

The documents are not copied into this repository.

## SoC and board

- SoC: `ESP32-S3-PICO-1-N8R8` (Xtensa LX7, 8 MB flash, 8 MB PSRAM).
- Power-management IC: the schematic names a `PY32L020F15U6`; M5Stack's datasheet calls it the
  M5PM1. It is on the internal I²C bus.

## Pins the firmware uses

| Function | GPIO | Notes |
| --- | --- | --- |
| USB D− | 19 | Native USB, through a common-mode choke and 22 Ω series resistors |
| USB D+ | 20 | same |
| KEY1 | 11 | Direct to the SoC; 10 kΩ pull-up to 3V3_L2, switch to GND, 1 nF to GND. **Pressed = low.** |
| KEY2 | 12 | Same circuit as KEY1 |
| Internal I²C SDA | 47 | M5PM1 (0x6E) and the IMU |
| Internal I²C SCL | 48 | |
| Boot (strap) | 0 | 10 kΩ pull-up; brought out as `G0_BOOT_OUT` and also driven by the M5PM1 (`BOOT_OUT`) |

Other pins on the board, for reference: LCD (ST7789-class, 1.14") MOSI 39, SCK 40, CS 41, DC 45,
RESET 21, backlight 38; infrared TX 46, RX 42; I²S audio 14–18; the HAT connector and Grove use
GPIO 1–8, 9, 10, 43, 44. The device has **three** buttons (the schematic's `BUTTON … KEY*3`): KEY1 (GPIO11, the front button
under the display) and KEY2 (GPIO12) are plain inputs of the SoC, and the **power button** is a
separate switch (S1, the `PWR_BTN` net) that goes to the M5PM1, not to a GPIO. The sticker on the
back (`HOLD: BOOT  Double: OFF  Press: ON`) describes the power button, not KEY1. On the unit, the power
button is the small separate one (see "Entering download mode" below); KEY1 and KEY2 are the two the
firmware reads.

## Power

- The M5PM1 enables the 3.3 V rails by default (`DCDC_3V3_EN` and `LDO_3V3_EN` high) and leaves
  the 5 V output off (`DCDC_5V_EN` low). The firmware therefore does not have to initialise the
  M5PM1 to keep the SoC and the buttons powered.
- Its software watchdog (`WDT_CNT`, register 0x0A, a countdown in seconds, 0 = off; writing 0xA5 to
  `WDT_KEY`, 0x0B, reloads it) is off after power-up, so a firmware that never touches I²C is not
  reset. The datasheet's revision history says the default was changed to disabled; read on a unit
  (with a throwaway build that drew the register on the screen) after a fresh power-up it was 0.
- **This firmware starts the watchdog** at 10 s. The screen task feeds it every 200 ms, but only while
  the button task, and the serial task when a host is connected, keep going round their loops
  (`hid_device_core::watchdog`; a counter that stands still for 5 s means a stuck task). A task that
  hangs gets the device reset a few seconds later: USB is enumerated anew and the host lets go of every
  key and button, which a hung firmware cannot do itself. Entering the download mode stops the
  watchdog (datasheet), so flashing is not interrupted. The datasheet counts the watchdog reset as
  a reset like the button's (the chip's GPIO and power registers go back to their defaults, which
  the firmware sets again at start-up).
  Seen on a unit with a build that stopped feeding on purpose after 30 s: the device went away from
  the USB bus and came back about 40 s after it started (30 s and the 10 s countdown). The real
  build then ran for five minutes without a reset, with the host having configured the USB device
  and nobody having opened the serial port.
  What it does not catch: the serial task counts as "has a host" as soon as the host enables the
  CDC interface (enumeration does that, nobody has to open the port), and then goes round at least
  once a second on its own timer, so a stall of the USB stack itself is not seen, and an idle device
  is never reset. A host that opens the port and stops reading it makes the serial task wait on a
  write; after 5 s that counts as stuck and the device is reset (not measured; Windows keeps
  receiving into its own buffer, so it should be rare).
- The power button (`PWR_BTN`, its own switch S1) is handled by the M5PM1 (single click, double
  click, long press), not by the firmware. It is **not** KEY1, so using KEY1 and KEY2 as the
  emergency stop and resume buttons does not interfere with it.

## What this means for the firmware

- The USB device uses the native USB pins directly (GPIO19/20), no external PHY.
- The emergency stop can use KEY1 and KEY2 as plain inputs: no M5PM1 setup, no internal pull-up
  needed (the board has one); debouncing is already partly done by the 1 nF capacitor. Both held for two
  seconds open the settings menu (`hid-device-core` `menu`, `buttons`), where KEY1 moves the cursor and
  KEY2 chooses.
- GPIO0 must not be driven by the firmware.
- The USB-Serial/JTAG controller and the USB OTG controller share the same USB pins on the
  ESP32-S3, so once the OTG device is running, the console cannot also use the USB port. Logs
  go elsewhere (UART pins, or the LCD).

## Entering download mode

M5Stack's page says: connect the USB-C data cable, **hold the power button until the green LED
blinks, then release**. The LED is on the **top edge of the case, at the left end of the black
grid of the Hat2 connector** (the end away from the USB-C port); the screen may go dark.

The M5PM1 decides what a long press does: `BTN_CFG` (0x49) has `DL_LOCK` (bit 7, 1 disables
download mode) and `LONG` (bits 4:3, long press = 1/2/3/4 s, default 2 s); the register is reset
to 0x2A by default (download mode enabled, long press 2 s). Firmware that is already running may
have changed these or may be using the button, so starting from the powered-off state (double-click to
power off, unplug, then hold the button while plugging in) is the way that does not depend on it. An
earlier version of this note said that holding the button while the factory firmware ran did nothing;
that was most likely KEY1 pressed in place of the power button. The M5PM1 can also
be told to enter download mode over I2C (`CMD` = 11 in the command register).

This firmware leaves `BTN_CFG` alone, so with it the button keeps those defaults: holding it for the
long-press time enters the download mode while the firmware is running (reported on the units), and a
**short click resets the device** (the datasheet's `SINGLE_RESET_DIS` bit is 0 by default). The click
also leaves the download mode into the firmware that was just flashed (seen on a unit), so the cable
does not have to be unplugged.

## The screen and the battery (measured on a unit)

- **The LCD needs the 3V3_L3B rail**, which the M5PM1 switches with its **GPIO2** (`PYG2_L3B_EN`). It is
  off by default: with the rail off, nothing appears even with the backlight on. The firmware sets
  GPIO2 of the M5PM1 (I2C 0x6E, SDA GPIO47, SCL GPIO48) as a push-pull output and drives it high
  before starting the panel (`firmware/src/pm1.rs`).
- **The backlight (GPIO38) is lit when the pin is high.** The schematic shows a PMOS in the path
  (`G38_LCD_BL`), which suggested the opposite; the unit showed it lit on high. Its brightness is PWM on
  that pin (the LEDC peripheral: a low-speed timer at 20 kHz with 8 bits of duty, so it neither flickers
  nor whines); the duty is the share of each period the pin is high. The settings menu sets it (25, 50, 75
  or 100 %); it starts at 0 and the screen task raises it once the first picture is in the panel. Tried on a
  unit: the steps work.
- The panel is an ST7789 on SPI2 (MOSI 39, SCK 40, CS 41, DC 45, RESET 21), 240x135 in landscape
  with the usual offsets for a 135x240 module (column 40, row 52), MADCTL 0xA0 (the picture turned half a
  turn from the usual landscape, 0x60, which is the default because it is easier to read that way on the
  user's desk), colour inversion on. The settings menu switches between the two (`0 DEG` = 0xA0 with row
  52, `180 DEG` = 0x60 with row 53; the column is 40 either way); checked on the unit: both look right.
  Text, layout and colours came out right on the unit. With row 52 the bottom screen row showed stale
  memory (a thin bright line): the first visible row is 53 with MADCTL 0x60 and 52 with 0xA0.
- **Battery** (M5PM1 registers): `PWR_SRC` 0x04 (bit 2 battery present, bit 0 USB power present),
  `VBAT_L/H` 0x22/0x23 (millivolts), and the charger's status pin on the M5PM1's GPIO0
  (`PYG0_CHG_STAT`), read through `GPIO_IN` 0x12. The firmware takes **low as charging** (with USB
  present). Seen on the units with USB present: a full battery shows `4.19V FULL` (charger not
  charging), and a battery below full shows `35% CHARGING`, so the polarity is right.

## Settings kept in flash

The settings menu stores its choices (the screen rotation and the brightness) in the first sector of the
partition table's `nvs` data partition (0x9000 with `espflash`'s default table; `firmware/src/store.rs`).
The record is eight bytes with a tag, a version, one byte per setting and a checksum (`hid-device-core`
`settings`); flash that was never written, or a record that does not check out, gives the defaults. Version 1
(the rotation only, written before the brightness existed) is still read, with the brightness at its default
(100 %), so updating the firmware keeps the rotation. The firmware uses NVS for nothing
else, and flashing a new firmware leaves the partition alone (an erase of the whole flash does not).
Writing erases a sector, which stops the chip for some tens of milliseconds, so it happens only when the
menu is left, with the device stopped. Checked on a unit: the rotation is still there after unplugging.

## USB findings (measured on a unit)

- The USB serial number is the chip's MAC address (12 hex digits). Windows takes a changed serial for a
  new device and may give it another COM number (COM5 became COM6 after the first flash with it); the
  `mousevdesk` filter matches by hardware ID and bound again by itself.
- The keyboard descriptor declares usages up to 0x91 and says "Japan" in its HID country code. With the
  limit at 0x73, 変換, 無変換 and ひらがな and the JIS `_`, `\` and `|` never got through (the host ignores
  an undeclared usage); the Logical Maximum above 127 needs the two-byte form.
- The main firmware enumerates on Windows as CDC + HID keyboard + HID pointer.
- embassy-usb 0.6 allows 4 interfaces by default (`max-interface-count`); a fifth makes the
  builder panic. A relative mouse added as a separate fifth interface also had an IN endpoint that
  the host never polled, so it is a second top-level collection (report ID 2) of the pointer
  interface; the absolute mouse is report ID 1.
- A HID write blocks forever when the host does not poll. The firmware wraps every report write in a
  200 ms timeout and stops the running program when one fails.
- After a panic the app keeps the USB-Serial/JTAG port (303A:1001) alive, so espflash can flash
  without the button. Resetting through RTS from the serial port puts the chip back into download
  mode until the next power cycle without the button.

## Checked on the device, and what is still open

Checked: KEY1 and KEY2 read low when pressed; the M5PM1 answers at 0x6E (the LCD rail comes on through
it); the firmware enumerates as CDC + HID keyboard + HID pointer on Windows (the biggest risk, because
the esp-hal USB OTG driver is only partially supported on the S3); the power button and the download
mode work as described above; with our firmware running, the USB-Serial/JTAG port is gone, so flashing
needs the download mode (the button); on the screen, the battery line with its `%`; the settings menu
(opening it with both buttons, the rotation and the brightness steps, and that the settings are kept
after unplugging).

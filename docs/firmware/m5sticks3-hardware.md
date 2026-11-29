# M5StickS3 hardware facts used by the firmware

Everything here was read from M5Stack's published documents and is what the firmware relies
on. It has **not been verified on a device yet**; checks to do first are listed at the end.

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
GPIO 1–8, 9, 10, 43, 44. The power button is **not** a separate button: the sticker on the back of the case reads
`KEY1: G11  HOLD: BOOT  Double: OFF  Press: ON`, so **KEY1, the large blue button on the front
under the display, is also the power button** (one press switches on, a double click switches
off, holding it enters download mode). KEY2 (GPIO12) is the small button on the side.

## Power

- The M5PM1 enables the 3.3 V rails by default (`DCDC_3V3_EN` and `LDO_3V3_EN` high) and leaves
  the 5 V output off (`DCDC_5V_EN` low). The firmware therefore does not have to initialise the
  M5PM1 to keep the SoC and the buttons powered.
- Its software watchdog (`WDT_CNT`, register 0x0A) is disabled by default (0), so a firmware
  that never touches I²C is not reset. The datasheet's revision history says the default was
  changed to disabled, so check the register on the device.
- The power button (`PWR_BTN`) is handled by the M5PM1 (single click, double click, long press),
  not by the firmware. It is the same physical button as KEY1, so the schematic's `G11_KEY1`
  and `PWR_BTN` nets belong to one button: **using KEY1 as the emergency stop means it also
  switches the device off on a double click and enters download mode on a long press.** That
  may be acceptable for a stop button (an off device sends nothing), but it is not what
  "KEY1 stops, KEY2 resumes" assumed, and it has to be checked on the device before the
  assignment is kept.

## What this means for the firmware

- The USB device uses the native USB pins directly (GPIO19/20), no external PHY.
- The emergency stop can use KEY1 and KEY2 as plain inputs: no M5PM1 setup, no internal pull-up
  needed (the board has one); debouncing is already partly done by the 1 nF capacitor.
- GPIO0 must not be driven by the firmware.
- The USB-Serial/JTAG controller and the USB OTG controller share the same USB pins on the
  ESP32-S3, so once the OTG device is running, the console cannot also use the USB port. Logs
  go elsewhere (UART pins, or the LCD).

## To verify on the device before relying on it

0. Whether KEY1 reads low in firmware while the M5PM1 also sees the press, and what a double
   click and a long press do to a running firmware (the assignment of the emergency stop
   depends on it).

1. KEY1 and KEY2 read low when pressed and high otherwise, with USB power only.
2. The M5PM1 answers at 0x6E and `WDT_CNT` reads 0.
3. A minimal firmware enumerates as CDC + HID keyboard + HID mouse on the target; this is the
   biggest risk, because the esp-hal USB OTG driver is only partially supported on the S3.
4. How to enter download mode (hold KEY?/GPIO0 via the M5PM1) and whether flashing works with
   the native USB without a button press.

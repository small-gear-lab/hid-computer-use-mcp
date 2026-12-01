# Building the firmware toolchain

The firmware is Rust for the ESP32-S3, which is an Xtensa chip. Standard Rust does not generate
Xtensa code, so this needs a Rust built from [esp-rs/rust](https://github.com/esp-rs/rust)
(Espressif's LLVM fork) and an Xtensa GCC for the linker. [`espup`](https://github.com/esp-rs/espup)
installs both ready-made; this page describes building them from source instead, to keep the
dependencies few and the toolchain reproducible. Use `espup` if you do not need that.

Everything lives outside the repository. Allow roughly 15 GB of disk, 12+ GB of RAM and
about an hour on twelve cores.

## 1. Xtensa GCC and binutils (crosstool-NG)

Rust's build checks that `xtensa-esp-elf-gcc` exists, and linking needs it. Build Espressif's
[crosstool-NG](https://github.com/espressif/crosstool-NG) at a release tag, with the submodules
(`git submodule update --init --depth 1`):

```sh
./bootstrap && ./configure --enable-local && make
./ct-ng xtensa-esp-elf          # loads Espressif's sample configuration
```

No libc, C++ or debugger is needed (the firmware is `no_std`), so edit `.config` to build only
the compiler and binutils: set `CT_LIBC_NONE=y` (and remove `CT_LIBC_NEWLIB`), turn off
`CT_CC_LANG_CXX` and `CT_CC_GCC_USE_GRAPHITE`, and change `--enable-threads=posix` to
`--enable-threads=single` in `CT_CC_GCC_EXTRA_CONFIG_ARRAY` (without a libc, libgcc cannot find
`pthread.h`). Then `./ct-ng build`.

The sample configuration also tries to build Picolibc afterwards, which fails without a libc.
That is harmless: the compiler and binutils are installed before it.

The tools load a per-chip library (`xtensa_esp32s3.so`) at run time and select it with
`-mdynconfig=`. Espressif's own wrapper does this; a small shell script is enough. Put these
on `PATH`, with the library directory in `LD_LIBRARY_PATH`:

```sh
#!/bin/sh
# xtensa-esp32s3-elf-gcc: the name rustc and esp-hal look for
export LD_LIBRARY_PATH="$PREFIX/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
exec "$PREFIX/bin/xtensa-esp-elf-gcc" -mdynconfig=xtensa_esp32s3.so "$@"
```

and the same for `xtensa-esp-elf-gcc` itself (without the `-mdynconfig` flag), and for the other
binutils you use. `-mcpu=` does not exist in this GCC.

## 2. Rust

```sh
git clone --depth 1 --branch esp-<version> https://github.com/esp-rs/rust.git
cd rust
./configure --experimental-targets=Xtensa --release-channel=nightly --enable-lld \
  --tools=cargo --target=x86_64-unknown-linux-gnu,xtensa-esp32s3-none-elf \
  --prefix=<install dir> --set install.sysconfdir=etc \
  --set llvm.link-jobs=2 --set build.docs=false --set llvm.download-ci-llvm=false
PATH=<dir with the xtensa wrappers>:$PATH python3 x.py install
rustup toolchain link esp <install dir>
```

`install.sysconfdir` must point somewhere writable, otherwise the install step stops at a
permission check before building anything. `llvm.link-jobs=2` keeps memory in check while
linking LLVM. The build is resumable: run `x.py install` again after an interruption.

The result is a toolchain with `rustc`, `cargo` and `rust-std` for the host and for
`xtensa-esp32s3-none-elf`. The firmware nevertheless builds `core` itself (section 3).

## 3. Build the firmware

**Library source.** `firmware/.cargo/config.toml` sets `build-std = ["core"]`, so cargo needs the
library source in the toolchain. Link the fork's checkout there once:

```sh
SR=$(rustc +esp --print sysroot)
mkdir -p "$SR/lib/rustlib/src/rust"
ln -sfn <checkout of esp-rs/rust>/library "$SR/lib/rustlib/src/rust/library"
```

Why not the `core` that the toolchain ships: the one produced by this build formats integers
wrongly. Measured on the device (a probe that records what `write!` hands to its `Write`):
a negative number's digits come with a length that is a stack address, `{:x}` of `0xbeef` is one
byte short, and `{:?}` of a `u32` has an address as its length. A line such as
`{"id":1,...}` was cut off at the number, so the device never completed an answer. With `core`
built with the firmware's own profile all of these are right. The cause was not isolated (a code
generation problem in the Xtensa LLVM of the fork at that revision, or in how the shipped `core`
was built); treat it as a reason to keep `build-std` and to test formatting on the device after
a toolchain change.

**Vendored crates.** `firmware/vendor/xtensa-lx-rt` is a patched copy (see `firmware/vendor/README.md`):
with this fork, `Reset` was emitted out of order and the chip stopped in the ROM's debug exception
vector before running any of our code. `firmware/vendor/embassy-usb` is a copy of 0.6.0 that lets the
keyboard say which country it is for (the HID country code; the crate fixes it at 0).

```sh
cd firmware
PATH=<dir with the xtensa wrappers>:$PATH cargo build --release
```

`firmware/rust-toolchain.toml` selects the `esp` toolchain. The linker prints a warning about a
LOAD segment with RWX permissions; that is how `esp-hal`'s linker scripts lay out the chip's
memory and is expected.

`scripts/check.sh` builds the firmware when the `esp` toolchain and `xtensa-esp32s3-elf-gcc` are
present and skips it otherwise (CI does not have them). The `esp` toolchain has no `rustfmt`, so
formatting uses stable rustfmt (`cargo +stable fmt`).

## 4. Flashing

Two behaviours of the board that cost time:

- After the power button was used to enter the download mode, the chip **stays** in it: a reset by
  `espflash` (or the DTR/RTS lines) boots into the download mode again (`boot:0x0
  DOWNLOAD(USB/UART0)` in the ROM output). To boot the flashed firmware, click the power button
  briefly (it resets out of the download mode), or unplug the cable and plug it in **without**
  touching the button.
- When the firmware is running normally and still shows the USB-Serial/JTAG port (303A:1001), flashing
  works without any button. Once the firmware owns the USB pins (VID 1209) that port is gone, and the
  download mode has to be entered by hand.

Flashing is done with [`espflash`](https://github.com/esp-rs/espflash). When the firmware is
built in WSL2, the simplest route needs no USB passthrough (and so no `usbipd` and no
administrator rights): run the **Windows** build of `espflash` on the ELF that WSL2 built. The
device then appears as a COM port on the Windows side.

1. Download `espflash-x86_64-pc-windows-msvc.zip` from the
   [releases](https://github.com/esp-rs/espflash/releases), compare its SHA-256 with the digest
   GitHub shows for the asset, and unzip `espflash.exe` somewhere in your user directory.
2. Convert the ELF without touching a device, to check the whole path:

   ```sh
   espflash.exe save-image --chip esp32s3 --merge \\wsl.localhost\<distro>\...\hid-device-firmware out.bin
   ```

   `wslpath -w <path>` gives the Windows form of a WSL2 path. The merged image holds the second
   stage bootloader at 0x0, the partition table at 0x8000 and the application at 0x10000; both
   the bootloader and the partition table come with `espflash`, so there is nothing to build for
   them (the bootloader is an ESP-IDF binary).
3. With the device connected: `espflash.exe board-info`, then **`espflash.exe read-flash` to keep
   a copy of the factory firmware**, then `espflash.exe flash <elf>`.

The settings the device keeps (the screen rotation and the brightness) live in the `nvs` partition, which `espflash flash`
leaves alone; erasing the whole flash, or writing back the factory image, clears them.

Tried on a real M5StickS3, Windows host:

- `espflash.exe flash <elf>` works over the native USB port with no button press while the unit shows
  USB-Serial/JTAG (303A:1001), that is, with the factory firmware or a firmware that did not take
  the USB pins over. The device's own USB (VID 1209) hides that port.
- **Entering the download mode** (needed when the port is gone, or the unit does not boot): unplug the
  cable, hold the **power button** (the small one at the lower left, see
  [m5sticks3-hardware.md](m5sticks3-hardware.md)), plug the cable in with the button held, and let go when
  the green LED at the top edge blinks. Then 303A:1001 is back. Holding the power button while this
  firmware is running works as well (2 s by default). An earlier note said that holding it while
  the factory firmware ran did nothing; that was most likely KEY1, the large button on the front,
  pressed in place of the power button (the small one at the lower left). Starting from unplugged is
  the way that does not depend on what the running firmware does with the button.
- To go back to the factory firmware: enter the download mode and run
  `espflash.exe write-bin 0 <factory backup>` (the whole 8 MB image taken with `read-flash`).
- After flashing from the download mode, click the power button briefly (seen to boot the new
  firmware), or unplug the cable and plug it in without the button (see above).

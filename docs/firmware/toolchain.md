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
`xtensa-esp32s3-none-elf`, so the firmware builds without `-Zbuild-std`.

## 3. Build the firmware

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

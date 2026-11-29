# Vendored crates

## xtensa-lx-rt 0.23.0

A copy of [`xtensa-lx-rt` 0.23.0](https://crates.io/crates/xtensa-lx-rt) (from esp-hal,
`MIT OR Apache-2.0`; the license is named in its `Cargo.toml`), used through `[patch.crates-io]`
in `../Cargo.toml`.

**The one change** is in `src/lib.rs`: the startup function `Reset` was split over three
`global_asm!` blocks (up to `memw`; the timer set-up; the `vecbase` set-up and the calls to
`__post_init` and `main`) that rely on being emitted one after the other. With the
`esp-1.100.0.0` fork of rustc that this project builds from source (docs/firmware/toolchain.md)
the blocks are not kept in that order: the second half ended up *before* `Reset`, so `Reset` ran
off its end into zeroed memory (an illegal instruction), before `vecbase` was set, and the chip
stopped in the ROM's debug exception vector. The blocks are now one `cfg_global_asm!` block, which
is emitted as written. Nothing else is changed; compare with the published 0.23.0 to see it.

To check a build: `xtensa-esp-elf-objdump -d <elf>` and look at `Reset`: after `memw` it must go on
to `wsr.vecbase`, `__post_init` and `main`, not into `__default_naked_exception`.

Remove this copy (and the `[patch]`) once the rustc fork or the crate keeps the order.

## embassy-usb 0.6.0

A copy of [`embassy-usb` 0.6.0](https://crates.io/crates/embassy-usb) (`MIT OR Apache-2.0`, named in
its `Cargo.toml`), used through `[patch.crates-io]` in `../Cargo.toml`. Only `Cargo.lock` is left out.

**The one change** is in `src/class/hid.rs`: the HID class descriptor has a country code, and the
published crate always writes 0 ("not localized") in both places (the configuration descriptor and the
answer to `GET_DESCRIPTOR(HID)`). `Config` has a new field, `country_code`, that is written there
instead. The firmware sets 15 (Japan) on the keyboard, so that a host that looks at the country code
takes it for a Japanese keyboard. Every place that builds a `HidConfig` has to give the new field.

Remove this copy (and the `[patch]`) once the crate lets the country code be set.

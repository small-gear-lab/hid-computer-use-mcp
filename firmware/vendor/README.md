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

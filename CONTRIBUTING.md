# Contributing

Thanks for helping. A few things keep the project easy to work on.

## Before you commit

Run the standard checks; CI runs the same ones:

```sh
scripts/check.sh
```

On Linux it builds every feature, including `helper-portal`'s `screencast` (a PipeWire client), so it needs
`libpipewire-0.3-dev`, `libclang-dev` and `pkg-config` (`sudo apt install libpipewire-0.3-dev libclang-dev pkg-config`).

It runs `cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings` and the
tests, and when `cargo.exe` is reachable from WSL2 it repeats clippy and the tests natively on
Windows (so `cfg(windows)` code is really compiled). Keep formatting-only changes in their own
commit.

## Design rules that matter

- Backends sit behind the traits in `core`. New capture/input ways are new backends, not
  special cases in the server.
- Coordinate conversion and its rounding live in `core` and nowhere else.
- Anything that can be decided without the operating system (planning events, parsing,
  conversions) is plain code with tests; the code that calls an OS API stays thin.
- Hardware-dependent checks are `#[ignore]` tests that say how to run them; everything else must
  run without hardware, using the mocks in `core`.
- A backend that cannot do something returns an error rather than doing something else.

## Commits and pull requests

English, imperative subject line, with a body that says why when it is not obvious.

## Keep private things out

This repository is public. Do not commit secrets, machine- or organisation-specific paths and
settings, or screenshots of real screens. Use `config.example.toml`-style placeholders in docs
and tests; keep your own configuration outside the repository.

# Contributing to Kite

Thank you for wanting to help. This page says how to build Kite, how to check a change,
and what is expected of one.

## Building

What Kite needs is in the README, under [Building](README.md#building). In short:

```sh
crates/kweb/servo-patches/prepare.sh      # once, and after pulling changes to the patches
cargo build
./target/debug/kite
```

`prepare.sh` makes `third_party/servo`: the Servo crates kweb is built on, with Kite's
patches applied, and pdf.js, and parakeet.cpp with ggml. That folder is not in git, and nothing builds without it.

## Checking a change

`scripts/check.sh` runs what `.github/workflows/ci.yml` runs on every push and pull
request: the Rust tests, the JavaScript tests, and `cargo audit` where it is installed.

A change that fixes something comes with a test that fails without it, where one can be
written: a unit test beside the code. For a fault of kweb's in how a page looks or
behaves, a small test page with the pull request helps (kweb's own regression pages are
not in the repository).

## Changes to Servo (kweb)

kweb's changes to Servo live as patches in `crates/kweb/servo-patches/`, one per crate.
Change the code in `third_party/servo`, then write the patches anew:

```sh
crates/kweb/servo-patches/update-patches.sh
```

Each change gets a row in `crates/kweb/servo-patches/README.md`: what was wrong, what was
done, and which files. Servo does not take contributions written with a language model
(its AI policy); a fault worth reporting there is reported in a person's own words, with
a small test page.

## Style

- Rust: rustfmt's layout, with Kite's line length (`rustfmt.toml`). Run
  `cargo fmt -p kite -p kite-core -p kite-bus -p kweb -p kweb-mse -p kweb-capture -p kweb-rtc -p kweb-print -p kweb-spelling -p kweb-editing -p kweb-eme`
  before committing; not `--all`, which would format the Servo crates in `third_party/servo` too. CI
  checks it.
  Every `unsafe` block has a `// SAFETY:` comment saying why it holds (the crates warn
  about one without, `clippy::undocumented_unsafe_blocks`).
- Comments and documentation say what a thing is for and why, in plain words.
- A behaviour that people may want otherwise becomes a setting, with a sensible default.
- Files that hold secrets are written with `kite_core::util::write_private`, and every
  other file Kite keeps with `write_atomic`.

## Documentation

User-facing changes go into the README; kweb's into [docs/kweb.md](docs/kweb.md); the
architecture into [docs/architecture.md](docs/architecture.md).

## Security

Please don't report security problems in public issues: see [SECURITY.md](SECURITY.md).

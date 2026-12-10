# Vendored crate patches

| Directory | Upstream | Why | Record |
|---|---|---|---|
| [embassy-usb](embassy-usb) | `embassy-usb 0.6.0` | Byte-exact NanoVNA USB descriptors (USB 1.1, BOS stall, Call Management, fixed endpoint addresses) | [PATCHES.md](embassy-usb/PATCHES.md), [P1-PROBE.md](embassy-usb/P1-PROBE.md) |

Nothing here is wired into `rust/Cargo.toml` yet.  Wiring is L1 pin work;
the retained backend builds without these directories.

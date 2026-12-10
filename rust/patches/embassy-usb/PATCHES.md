# NanoVNA patch set for embassy-usb 0.6.0

This directory is a vendored copy of the crates.io `embassy-usb 0.6.0`
release with the minimal NanoVNA patch applied.  It is the
`[patch.crates-io]` candidate named by `docs/rust-port/EMBASSY-PORT-PLAN.md`
(section 0 item 3, the section 3.2 USB row, M0 and M2) and by
`FEASIBILITY.md` section 5.1 / F5.

- Upstream crate SHA-256 (registry `.crate` file):
  `a25746d8b152b72fbf2a217f489a083dbbe243f281f09184a1f2cfbe9bbb245f`
- The unified diff against the pristine release is
  [nanovna-0.6.0.patch](nanovna-0.6.0.patch) (3 files, verified to apply
  with `patch -p1` and to reproduce this tree).
- Line numbers below are pristine `embassy-usb 0.6.0` unless marked
  "patched".  C line numbers are the pinned baseline copy that
  `rust/checks/c-baseline` prints (commit in `rust/checks/c-baseline.pin`).

It is **not wired into the workspace yet**.  There is no Embassy consumer
and no Embassy entry in `rust/Cargo.toml` or `rust/Cargo.lock`; adding the
`[patch.crates-io]` table and the lock entries is L1 pin work.  Until then
nothing in a retained build can see this code.

## Hunk map

| # | File (pristine line) | Change | Plan and C basis |
|---|---|---|---|
| 1 | `src/builder.rs:14` | Add `UsbVersion::OneOne = 0x0110`.  No other edit is needed, because `src/descriptor.rs:328-329` already writes the enum value into the device descriptor. | Plan section 3.2 USB row item 1; FEASIBILITY 5.1 item 1.  Pinned C device descriptor, `bcdUSB 0x0110` at `usbcfg.c:40`. |
| 2 | `src/lib.rs:723` | In `handle_get_descriptor`, answer `GET_DESCRIPTOR(BOS)` with `InResponse::Rejected` (STALL) when `bcd_usb < 0x0201`.  The 12 byte BOS that `Builder::new` writes at `src/builder.rs:198` is still written, so the 12 byte BOS buffer is still required. | Plan section 0 item 3 and M0 P1; FEASIBILITY 5.1 item 1.  Pinned C `get_descriptor` at `usbcfg.c:241-262` returns NULL for unlisted types, BOS included. |
| 3 | `src/class/cdc_acm.rs:25` and after the Header descriptor (`:254-261` area) | Add `CDC_TYPE_CALL_MANAGEMENT = 0x01` and insert the 5 byte Call Management functional descriptor (`[0x01, 0x00, data_if]`) between Header and ACM.  It is inserted for both constructors, so every `CdcAcmClass` from this fork carries it. | Plan section 3.2 USB row item 2; FEASIBILITY 5.1 item 2.  Pinned C `usbcfg.c:89-95`.  This is the 5 bytes that take the stock 62 byte configuration to the required 67 bytes. |
| 4 | `src/class/cdc_acm.rs:243,281,287-288` | Keep `CdcAcmClass::new` with its stock signature (all addresses `None`).  Add `CdcAcmClass::new_with_endpoints(builder, state, max_packet_size, comm_ep_addr, read_ep_addr, write_ep_addr)`, where each address is an `Option<EndpointAddress>`.  Both go through one private `new_inner`.  No builder edit is needed, because the endpoint helpers already accept `Option<EndpointAddress>` (`src/builder.rs:542` area). | Plan section 3.2 USB row item 3; FEASIBILITY 5.1 item 3.  Pinned C endpoint addresses at `usbcfg.c:112` (0x82), `:128` (0x01) and `:133` (0x81).  The M2 caller passes `Some(0x82)`, `Some(0x01)`, `Some(0x81)`. |
| 5 | `src/lib.rs:771` | In `handle_get_descriptor`, answer `GET_DESCRIPTOR(DEVICE_QUALIFIER)` with `InResponse::Rejected` (STALL) when `bcd_usb < 0x0200`, in the same style as the BOS gate (hunk 2).  A USB 1.1 device has no qualifier. | Lead decision (W1 lane).  A device qualifier is a USB 2.0 high-speed concept, and the pinned C `get_descriptor` at `usbcfg.c:241-262` returns NULL for it, which the ChibiOS stack stalls. |

## What the caller must still set (no patch hunk)

Byte equality also depends on the `Config` values the board passes.  These
are M2 code, not patch hunks, and the P1 probe in
[P1-PROBE.md](P1-PROBE.md) used exactly these values:
`Config::new(0x0483, 0x5740)`, `bcd_usb = OneOne`, `device_class = 0x02`,
`device_sub_class = 0`, `device_protocol = 0`, `composite_with_iads = false`,
`device_release = 0x0200`, `self_powered = true`, `max_power = 500`,
manufacturer `"nanovna.com"`, product `"NanoVNA-H4"`, and the serial chosen
at boot (`"400"`, or the 12 char mixed-UID string of pinned
`usbcfg.c:215-232`; see `rust/checks/usb_p1.py`).  Builder buffers are
72 byte configuration, 12 byte BOS and 64 byte control, as in plan M2.

## Former residual, now closed by hunk 5

`GET_DESCRIPTOR(DEVICE_QUALIFIER)` was answered with `Accepted` at
pristine `src/lib.rs:771` for every `bcd_usb`.  The lead decided to
close this in the W1 lane, so hunk 5 stalls it whenever
`bcd_usb < 0x0200`.  It does not affect the 18 byte or 67 byte
descriptor audit, but it makes the control behaviour at USB 1.1 match
the pinned C stack.

## Upstreaming note

Hunk 1 is generally useful and is the natural upstream candidate
(FEASIBILITY 5.1).  Hunks 3 and 4 change class behaviour for every user of
this fork.  They are small enough to rebase, but they are the reason this
stays a fork until upstream accepts an equivalent.

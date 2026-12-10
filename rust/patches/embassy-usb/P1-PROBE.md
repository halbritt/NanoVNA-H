# P1 probe record (lane L2, base ae6f6e50)

Question (EMBASSY-PORT-PLAN M0 P1, FEASIBILITY section 7 P1): can the
patched `embassy-usb 0.6.0` in this directory construct the NanoVNA device
with a dummy driver, the M2 buffer sizes (72 byte configuration, 12 byte
BOS, 64 byte control), and emit byte-exact descriptors?

## Result: the construction half of P1 passes in a scratch probe

The probe ran outside the deliverable tree (a scratch copy of this crate
under `$HOME/.cache/build/l2-usb-p1/probe-crate`), because the workspace
has no Embassy dependencies yet (see blockers).  It adds a crate-internal
test module, so it can reach the private descriptor state.  The dummy
driver honours explicit endpoint addresses and records every allocation.
The device was built with the Config values listed in
[PATCHES.md](PATCHES.md) and `CdcAcmClass::new_with_endpoints` with
0x82, 0x01 and 0x81.

Evidence, command and output:

```
$ cargo test p1_ -- --nocapture --test-threads=1
running 2 tests
test p1_probe::p1_bos_gate_threshold_and_uid_serial_mode ... ok
test p1_probe::p1_descriptors_match_pinned_c ... buffer_usage: UsbBufferReport { config_descriptor_used: 67, bos_descriptor_used: 12, msos_descriptor_used: 0, control_buffer_size: 64 }
ok
test result: ok. 2 passed; 0 failed
```

```
$ cargo check --lib --target thumbv7em-none-eabihf
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 5.13s
```

What those two tests assert:

1. The built device descriptor equals the 18 byte expectation and the
   configuration descriptor equals the 67 byte expectation, byte for
   byte.  The same bytes are anchored independently in
   `rust/checks/usb_p1.py` from the pinned C source, so this is a second
   construction agreeing with the harness, not the harness quoting
   itself.
2. Endpoint allocations, in order, are interrupt 0x82 (8 bytes, interval
   255), bulk OUT 0x01 (64 bytes) and bulk IN 0x81 (64 bytes).
3. `GET_DESCRIPTOR(DEVICE)` and `GET_DESCRIPTOR(CONFIGURATION)` through
   the real `handle_get_descriptor` return those bytes.
4. `GET_DESCRIPTOR(BOS)` is rejected (STALL) at `bcdUSB 0x0110` and at
   `0x0200`, and accepted at `0x0210`.  This proves the gate threshold,
   not only the NanoVNA point.
5. Buffer use is 67 of 72 byte configuration, 12 of 12 byte BOS and
   64 byte control, so the M2 sizes are sufficient and tight.
6. The UID serial mode was exercised as a `Config` serial string (the
   12 char vector from `usb_p1.py`).  The serial text itself appears
   only in the string descriptor path, which embassy-usb generates from
   that `&str`; its byte form is covered by the `usb_p1.py` vectors.

Host build notes, for whoever repeats this: the scratch crate needed a
host `critical-section` std implementation as a dev-dependency to link
the test binary, and one online `cargo` fetch (the offline attempt
failed on a missing `proc-macro-error2` for the optional `defmt` chain).
The thumb target check used the workspace `rust-toolchain.toml`
(Rust 1.99.1 with the thumb targets installed).

## What blocks P1 as a landed workspace gate

The probe passes, but P1 cannot be *completed* as a workspace check from
this lane alone.  Each blocker names its owner lane:

1. **L1 pins.** `rust/Cargo.toml` and `rust/Cargo.lock` contain no
   `embassy-*` entries at this base, so there is nowhere to attach the
   `[patch.crates-io]` table or a `--locked` test.  L1 owns dependency
   pins, vendoring and the lock (SWARM-PROMPT lane table; plan M0
   "Dependency Lock").  Wiring needed after L1:
   `embassy-usb = { path = "patches/embassy-usb" }` under
   `[patch.crates-io]`, plus the locked 0.6.0 dependency set.
2. **L3 layout.** The dummy-driver test wants a home that survives: a
   host test in the parallel Embassy board package, or a small dedicated
   probe crate.  That package split is L3 work.  Until it exists, the
   probe stays scratch and this record is its evidence.
3. **L9 verb.** A `rust/run` Embassy check verb should run the harness
   compare modes against candidate bytes that the landed probe prints.
   `rust/run usb-p1` already runs the byte-audit harness self-tests and
   its pinned anchoring, and its `compare` mode takes candidate hex or a
   file.  Joining the two is L9 work once items 1 and 2 land.

So the honest P1 status is: descriptor patch proof **passed** at probe
level (the FEASIBILITY F5 claim), P1 as a landed M0 exit gate is
**blocked on L1 pins and the L3 package home**, not on USB behaviour.
L5 (M2 transport) does not need to stop for descriptor reasons.  Nothing
here proves enumeration on a real host; that remains M8 bench work.

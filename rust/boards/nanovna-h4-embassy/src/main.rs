//! Board binary shim: the real P3 slice entrypoint is ARM-only
//! (`main_arm.rs`).  On the host this bin is an empty `main` so the
//! locked P1 probe test (`tests/p1_probe.rs`) can build the package
//! without the ARM-only HAL crates.
#![cfg_attr(target_arch = "arm", no_std)]
#![cfg_attr(target_arch = "arm", no_main)]

#[cfg(target_arch = "arm")]
include!("main_arm.rs");

#[cfg(not(target_arch = "arm"))]
fn main() {}

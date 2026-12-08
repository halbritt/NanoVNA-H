use std::env;

fn main() {
    let board = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo::rerun-if-changed=memory.x");
    println!("cargo::rustc-link-search={board}");
    println!("cargo::rustc-link-arg-bins=-Tlink.x");
}

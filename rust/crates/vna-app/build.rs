use std::{env, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let mut date = Command::new("date");
    date.env("LC_ALL", "C").arg("-u");
    if let Ok(epoch) = env::var("SOURCE_DATE_EPOCH") {
        let epoch: u64 = epoch
            .parse()
            .expect("SOURCE_DATE_EPOCH must be a Unix timestamp");
        date.arg(format!("--date=@{epoch}"));
    }
    let output = date
        .arg("+%b %e %Y - %H:%M:%S")
        .output()
        .expect("run date for the build timestamp");
    assert!(
        output.status.success(),
        "could not format the build timestamp"
    );
    let stamp = std::str::from_utf8(&output.stdout).unwrap().trim_end();
    println!("cargo:rustc-env=VNA_BUILD_TIME={stamp}");
}

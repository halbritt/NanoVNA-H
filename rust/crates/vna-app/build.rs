use std::{env, process::Command};

#[path = "src/version_spec.rs"]
mod version_spec;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/version_spec.rs");
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    println!("cargo:rerun-if-env-changed=VERSION");
    let version = match env::var("VERSION") {
        Ok(value) => version_spec::normalize_version(Some(&value))
            .unwrap_or_else(|msg| panic!("{msg}"))
            .to_owned(),
        Err(env::VarError::NotPresent) => version_spec::DEFAULT_VERSION.to_owned(),
        Err(env::VarError::NotUnicode(_)) => panic!("VERSION must be valid UTF-8"),
    };
    println!("cargo:rustc-env=VNA_VERSION={version}");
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

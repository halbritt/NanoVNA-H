//! Host WI-7 fixture built from either of the pinned later-C revisions.
extern crate std;
use self::std::{
    format, fs,
    path::{Path, PathBuf},
    process::Command,
    string::{String, ToString},
    vec::Vec,
};

#[derive(Default, Copy, Clone, Debug)]
pub struct Faults {
    pub read_error: Option<usize>,
    pub short_read: Option<usize>,
    pub close_error: bool,
    pub open_error: bool,
    pub write_limit: Option<usize>,
}

#[derive(Debug)]
pub struct COracle(pub PathBuf);

impl COracle {
    pub fn new(revision: &str, chip: &str) -> Self {
        static NEXT: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
        let index = NEXT.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let build = here.join("../../../tests/sd-read/build-oracle.sh"); // c-source-guard: allow (test harness archives only the two immutable later-C revisions)
        let test_bin = std::env::current_exe().unwrap();
        let path = test_bin.parent().unwrap().join(format!(
            "sd-read-{}-{index}-{revision}-{chip}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        let dir = Self(path);
        let built = Command::new(build)
            .args([revision, chip])
            .arg(&dir.0)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        dir
    }

    pub fn run(&self, keyword: &str, size: u64, fault: Faults) -> (String, Vec<u8>) {
        let block = |n: Option<usize>| n.map_or(-1, |n| n as i32).to_string();
        let c = Command::new(self.0.join("oracle"))
            .arg(keyword)
            .arg(size.to_string())
            .arg(block(fault.read_error))
            .arg(block(fault.short_read))
            .arg(if fault.close_error { "1" } else { "0" })
            .arg(fault.write_limit.unwrap_or(usize::MAX).to_string())
            .arg(if fault.open_error { "1" } else { "0" })
            .output()
            .unwrap();
        assert!(
            c.status.success(),
            "{self:?} {size} {keyword} {fault:?}: {}",
            String::from_utf8_lossy(&c.stderr)
        );
        let newline = c.stdout.iter().position(|&byte| byte == b'\n').unwrap();
        let (counts, rest) = c.stdout.split_at(newline);
        (
            String::from_utf8(counts.to_vec()).unwrap(),
            rest[1..].to_vec(),
        )
    }
}

impl Drop for COracle {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

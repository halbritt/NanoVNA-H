//! Raw FatFs C ABI layouts and FFI hook/symbol bindings.

use core::ffi::{c_char, c_void};

/// Exact C `FRESULT` / `DRESULT` ABI return width (`arm-none-eabi-gcc` uses 1-byte minimal enums).
#[cfg(target_os = "none")]
pub(crate) type FatRc = u8;
/// Exact C `FRESULT` / `DRESULT` ABI return width (host targets use 4-byte enums).
#[cfg(not(target_os = "none"))]
pub(crate) type FatRc = u32;

#[cfg(any(fatfs_target = "f072", fatfs_target = "host"))]
#[repr(C)]
pub struct FatFs072 {
    fs_type: u8,
    pdrv: u8,
    n_fats: u8,
    wflag: u8,
    fsi_flag: u8,
    reserved: u8,
    id: u16,
    n_rootdir: u16,
    csize: u16,
    last_clst: u32,
    free_clst: u32,
    n_fatent: u32,
    fsize: u32,
    volbase: u32,
    fatbase: u32,
    dirbase: u32,
    database: u32,
    winsect: u32,
    win: [u8; 512],
}

#[cfg(any(fatfs_target = "f303", fatfs_target = "host"))]
#[repr(C)]
pub struct FatFs303 {
    fs_type: u8,
    pdrv: u8,
    n_fats: u8,
    wflag: u8,
    fsi_flag: u8,
    reserved: u8,
    id: u16,
    n_rootdir: u16,
    csize: u16,
    lfnbuf: *mut u16,
    dirbuf: *mut u8,
    last_clst: u32,
    free_clst: u32,
    n_fatent: u32,
    fsize: u32,
    volbase: u32,
    fatbase: u32,
    dirbase: u32,
    database: u32,
    bitbase: u32,
    winsect: u32,
    win: [u8; 512],
}

#[cfg(any(fatfs_target = "f072", fatfs_target = "host"))]
#[repr(C)]
pub struct FfObjId072 {
    fs: *mut FatFs072,
    id: u16,
    attr: u8,
    stat: u8,
    sclust: u32,
    pub(crate) objsize: u32,
}

#[cfg(any(fatfs_target = "f303", fatfs_target = "host"))]
#[repr(C)]
pub struct FfObjId303 {
    fs: *mut FatFs303,
    id: u16,
    attr: u8,
    stat: u8,
    sclust: u32,
    pub(crate) objsize: u64,
    n_cont: u32,
    n_frag: u32,
    c_scl: u32,
    c_size: u32,
    c_ofs: u32,
}

#[cfg(any(fatfs_target = "f072", fatfs_target = "host"))]
#[repr(C)]
pub struct Fil072 {
    pub(crate) obj: FfObjId072,
    flag: u8,
    err: u8,
    reserved: u16,
    pub(crate) fptr: u32,
    clust: u32,
    sect: u32,
    dir_sect: u32,
    dir_ptr: *mut u8,
    buf: [u8; 512],
}

#[cfg(any(fatfs_target = "f303", fatfs_target = "host"))]
#[repr(C)]
pub struct Fil303 {
    pub(crate) obj: FfObjId303,
    flag: u8,
    err: u8,
    reserved: u16,
    pub(crate) fptr: u64,
    clust: u32,
    sect: u32,
    dir_sect: u32,
    dir_ptr: *mut u8,
    buf: [u8; 512],
}

#[cfg(any(fatfs_target = "f072", fatfs_target = "host"))]
#[repr(C)]
pub struct Dir072 {
    obj: FfObjId072,
    dptr: u32,
    clust: u32,
    sect: u32,
    dir: *mut u8,
    fn_: [u8; 12],
    pub(crate) pat: *const c_char,
}

#[cfg(any(fatfs_target = "f303", fatfs_target = "host"))]
#[repr(C)]
pub struct Dir303 {
    obj: FfObjId303,
    dptr: u32,
    clust: u32,
    sect: u32,
    dir: *mut u8,
    fn_: [u8; 12],
    blk_ofs: u32,
    pub(crate) pat: *const c_char,
}

#[cfg(any(fatfs_target = "f072", fatfs_target = "host"))]
#[repr(C)]
pub struct FilInfo072 {
    pub(crate) fsize: u32,
    pub(crate) fdate: u16,
    pub(crate) ftime: u16,
    pub(crate) fattrib: u8,
    pub(crate) fname: [c_char; 13],
}

#[cfg(any(fatfs_target = "f303", fatfs_target = "host"))]
#[repr(C)]
pub struct FilInfo303 {
    pub(crate) fsize: u64,
    pub(crate) fdate: u16,
    pub(crate) ftime: u16,
    pub(crate) fattrib: u8,
    pub(crate) altname: [c_char; 13],
    pub(crate) fname: [c_char; 33],
}

/// Abstracts the C FatFs ABI over F072 (FAT12/16/32) and F303 (exFAT + LFN) symbols.
#[doc(hidden)]
pub trait FatFsVariant: Sized {
    type FatFs;
    type Fil;
    type Dir;
    type FilInfo;
    type FSize: Copy + Into<u64> + TryFrom<u64>;

    fn zeroed_dir() -> Self::Dir;
    fn zeroed_filinfo() -> Self::FilInfo;
    fn set_dir_pat(dir: &mut Self::Dir, pat: *const c_char);
    fn fil_size(fil: &Self::Fil) -> u64;
    fn fil_tell(fil: &Self::Fil) -> u64;
    fn filinfo_size(info: &Self::FilInfo) -> u64;
    fn filinfo_date(info: &Self::FilInfo) -> u16;
    fn filinfo_time(info: &Self::FilInfo) -> u16;
    fn filinfo_attrib(info: &Self::FilInfo) -> u8;
    fn filinfo_name(info: &Self::FilInfo) -> &[u8];
    fn filinfo_altname(info: &Self::FilInfo) -> Option<&[u8]>;

    fn hook_slot() -> &'static crate::hook::HookSlot;
    #[cfg(not(target_os = "none"))]
    fn lib_lock() -> &'static std::sync::Mutex<()>;

    unsafe fn f_mount(fs: *mut Self::FatFs, path: *const c_char, opt: u8) -> FatRc;
    unsafe fn f_open(fil: *mut Self::Fil, path: *const c_char, mode: u8) -> FatRc;
    unsafe fn f_close(fil: *mut Self::Fil) -> FatRc;
    unsafe fn f_read(fil: *mut Self::Fil, buff: *mut c_void, btr: u32, br: *mut u32) -> FatRc;
    unsafe fn f_write(fil: *mut Self::Fil, buff: *const c_void, btw: u32, bw: *mut u32) -> FatRc;
    unsafe fn f_lseek(fil: *mut Self::Fil, ofs: Self::FSize) -> FatRc;
    unsafe fn f_sync(fil: *mut Self::Fil) -> FatRc;
    unsafe fn f_truncate(fil: *mut Self::Fil) -> FatRc;
    unsafe fn f_unlink(path: *const c_char) -> FatRc;
    unsafe fn f_rename(old: *const c_char, new: *const c_char) -> FatRc;
    unsafe fn f_mkdir(path: *const c_char) -> FatRc;
    unsafe fn f_stat(path: *const c_char, fno: *mut Self::FilInfo) -> FatRc;
    unsafe fn f_opendir(dp: *mut Self::Dir, path: *const c_char) -> FatRc;
    unsafe fn f_closedir(dp: *mut Self::Dir) -> FatRc;
    unsafe fn f_readdir(dp: *mut Self::Dir, fno: *mut Self::FilInfo) -> FatRc;
    unsafe fn f_findfirst(
        dp: *mut Self::Dir,
        fno: *mut Self::FilInfo,
        path: *const c_char,
        pat: *const c_char,
    ) -> FatRc;
    unsafe fn f_findnext(dp: *mut Self::Dir, fno: *mut Self::FilInfo) -> FatRc;
    unsafe fn f_getfree(
        path: *const c_char,
        nclst: *mut u32,
        fatfs: *mut *mut Self::FatFs,
    ) -> FatRc;
}

pub(crate) fn c_bytes_until_nul(buf: &[c_char]) -> &[u8] {
    // SAFETY: `c_char` and `u8` have identical size and alignment (1 byte).
    let raw = unsafe { core::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), buf.len()) };
    raw.split(|&b| b == 0).next().unwrap_or(raw)
}

#[cfg(all(test, not(target_os = "none")))]
mod abi_tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;
    use std::string::String;
    use std::vec;
    use std::vec::Vec;

    #[test]
    fn c_abi_struct_layouts_match_ff_h() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let fatfs_dir = manifest_dir.join("../../../FatFs");
        let tmp = PathBuf::from(env!("OUT_DIR")).join("abi_probe");
        fs::create_dir_all(&tmp).unwrap();
        let probe_c = tmp.join("probe_layout_sys.c");
        let probe_bin = tmp.join("probe_layout_sys");
        fs::write(
            &probe_c,
            r#"
#include <stdio.h>
#include <stddef.h>
#include "ff.h"
int main(void) {
  printf("%zu %zu %zu %zu %zu %zu %zu %zu\n",
    sizeof(FATFS), _Alignof(FATFS),
    sizeof(FIL), _Alignof(FIL),
    sizeof(DIR), _Alignof(DIR),
    sizeof(FILINFO), _Alignof(FILINFO));
  printf("%zu %zu %zu %zu\n",
    offsetof(FATFS, win), offsetof(FIL, fptr), offsetof(FIL, buf), offsetof(DIR, pat));
  return 0;
}
"#,
        )
        .unwrap();

        for (tag, extra, rust_sizes, rust_offsets) in [
            (
                "072",
                vec![],
                [
                    core::mem::size_of::<FatFs072>(),
                    core::mem::align_of::<FatFs072>(),
                    core::mem::size_of::<Fil072>(),
                    core::mem::align_of::<Fil072>(),
                    core::mem::size_of::<Dir072>(),
                    core::mem::align_of::<Dir072>(),
                    core::mem::size_of::<FilInfo072>(),
                    core::mem::align_of::<FilInfo072>(),
                ],
                [
                    core::mem::offset_of!(FatFs072, win),
                    core::mem::offset_of!(Fil072, fptr),
                    core::mem::offset_of!(Fil072, buf),
                    core::mem::offset_of!(Dir072, pat),
                ],
            ),
            (
                "303",
                vec!["-DNANOVNA_F303"],
                [
                    core::mem::size_of::<FatFs303>(),
                    core::mem::align_of::<FatFs303>(),
                    core::mem::size_of::<Fil303>(),
                    core::mem::align_of::<Fil303>(),
                    core::mem::size_of::<Dir303>(),
                    core::mem::align_of::<Dir303>(),
                    core::mem::size_of::<FilInfo303>(),
                    core::mem::align_of::<FilInfo303>(),
                ],
                [
                    core::mem::offset_of!(FatFs303, win),
                    core::mem::offset_of!(Fil303, fptr),
                    core::mem::offset_of!(Fil303, buf),
                    core::mem::offset_of!(Dir303, pat),
                ],
            ),
        ] {
            let mut cmd = Command::new("cc");
            cmd.arg("-std=c11").arg("-I").arg(&fatfs_dir).args(&extra);
            cmd.arg(&probe_c).arg("-o").arg(&probe_bin);
            assert!(cmd.status().unwrap().success());
            let out = Command::new(&probe_bin).output().unwrap();
            let text = String::from_utf8(out.stdout).unwrap();
            let mut lines = text.lines();
            let got_sizes: Vec<usize> = lines
                .next()
                .unwrap()
                .split_whitespace()
                .map(|s| s.parse().unwrap())
                .collect();
            let got_offsets: Vec<usize> = lines
                .next()
                .unwrap()
                .split_whitespace()
                .map(|s| s.parse().unwrap())
                .collect();
            assert_eq!(got_sizes, rust_sizes, "size/align mismatch for {tag}");
            assert_eq!(got_offsets, rust_offsets, "offset mismatch for {tag}");
        }
    }
}

//! Raw FatFs C ABI layouts and FFI hook/symbol bindings.

use core::ffi::{c_char, c_void};

/// Exact C `FRESULT` / `DRESULT` ABI return width (`arm-none-eabi-gcc` uses 1-byte minimal enums).
#[cfg(fatfs_short_enums)]
pub(crate) type FatRc = u8;
/// Exact C `FRESULT` / `DRESULT` ABI return width (host targets use 4-byte enums).
#[cfg(not(fatfs_short_enums))]
pub(crate) type FatRc = u32;

const _: () = assert!(core::mem::size_of::<FatRc>() == if cfg!(fatfs_short_enums) { 1 } else { 4 });

#[cfg(any(fatfs_target = "f072", fatfs_target = "host"))]
#[allow(dead_code)]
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
#[allow(dead_code)]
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
    type FSize: Copy + Default + Into<u64>;
    type Info;

    fn zeroed_dir() -> Self::Dir;
    fn zeroed_filinfo() -> Self::FilInfo;
    fn set_dir_pat(dir: &mut Self::Dir, pat: *const c_char);
    fn fil_size(fil: &Self::Fil) -> Self::FSize;
    fn fil_tell(fil: &Self::Fil) -> Self::FSize;
    fn filinfo_has_entry(info: &Self::FilInfo) -> bool;
    fn fill_filinfo(raw: &Self::FilInfo, dst: &mut Self::Info);

    fn hook_slot() -> &'static crate::hook::HookSlot;

    /// # Safety
    /// Unless `fs` is null (unmount), `fs` must point to zeroed/valid aligned `FATFS` storage
    /// outliving the active mount, `path` must be a valid NUL-terminated string, and the matching
    /// [`Self::hook_slot`] must hold an active [`DiskBackend`] when `opt != 0`.
    unsafe fn f_mount(fs: *mut Self::FatFs, path: *const c_char, opt: u8) -> FatRc;
    /// # Safety
    /// `fil` must point to exclusive aligned `FIL` storage, `path` must be NUL-terminated, and
    /// [`Self::hook_slot`] must be entered for the call duration.
    unsafe fn f_open(fil: *mut Self::Fil, path: *const c_char, mode: u8) -> FatRc;
    /// # Safety
    /// `fil` must point to an initialized open `FIL` on a mounted volume, with [`Self::hook_slot`]
    /// entered for flushing buffered data.
    unsafe fn f_close(fil: *mut Self::Fil) -> FatRc;
    /// # Safety
    /// `fil` must point to an open `FIL`, `buff` writable for `btr` bytes, `br` valid and aligned,
    /// and [`Self::hook_slot`] entered.
    unsafe fn f_read(fil: *mut Self::Fil, buff: *mut c_void, btr: u32, br: *mut u32) -> FatRc;
    /// # Safety
    /// `fil` must point to an open `FIL`, `buff` readable for `btw` bytes, `bw` valid and aligned,
    /// and [`Self::hook_slot`] entered.
    unsafe fn f_write(fil: *mut Self::Fil, buff: *const c_void, btw: u32, bw: *mut u32) -> FatRc;
    /// # Safety
    /// `fil` must point to an open `FIL`, and [`Self::hook_slot`] must be entered.
    unsafe fn f_lseek(fil: *mut Self::Fil, ofs: Self::FSize) -> FatRc;
    /// # Safety
    /// `fil` must point to an open `FIL`, and [`Self::hook_slot`] must be entered.
    unsafe fn f_sync(fil: *mut Self::Fil) -> FatRc;
    /// # Safety
    /// `fil` must point to an open `FIL`, and [`Self::hook_slot`] must be entered.
    unsafe fn f_truncate(fil: *mut Self::Fil) -> FatRc;
    /// # Safety
    /// `path` must be a valid NUL-terminated string, and [`Self::hook_slot`] must be entered.
    unsafe fn f_unlink(path: *const c_char) -> FatRc;
    /// # Safety
    /// `old` and `new` must be valid NUL-terminated strings, and [`Self::hook_slot`] entered.
    unsafe fn f_rename(old: *const c_char, new: *const c_char) -> FatRc;
    /// # Safety
    /// `path` must be a valid NUL-terminated string, and [`Self::hook_slot`] must be entered.
    unsafe fn f_mkdir(path: *const c_char) -> FatRc;
    /// # Safety
    /// `path` must be NUL-terminated, `fno` valid/aligned `FILINFO`, and [`Self::hook_slot`] entered.
    unsafe fn f_stat(path: *const c_char, fno: *mut Self::FilInfo) -> FatRc;
    /// # Safety
    /// `dp` must point to aligned `DIR`, `path` NUL-terminated, and [`Self::hook_slot`] entered.
    unsafe fn f_opendir(dp: *mut Self::Dir, path: *const c_char) -> FatRc;
    /// # Safety
    /// `dp` must point to an initialized `DIR`; with `FF_FS_LOCK == 0` no disk I/O occurs.
    unsafe fn f_closedir(dp: *mut Self::Dir) -> FatRc;
    /// # Safety
    /// `dp` and `fno` must point to valid aligned `DIR` and `FILINFO`, with [`Self::hook_slot`] entered.
    unsafe fn f_readdir(dp: *mut Self::Dir, fno: *mut Self::FilInfo) -> FatRc;
    /// # Safety
    /// `dp` and `fno` must be valid/aligned, `path` and `pat` NUL-terminated (`dp.pat` aliases
    /// `pat` until cleared or re-assigned), and [`Self::hook_slot`] entered.
    unsafe fn f_findfirst(
        dp: *mut Self::Dir,
        fno: *mut Self::FilInfo,
        path: *const c_char,
        pat: *const c_char,
    ) -> FatRc;
    /// # Safety
    /// `dp` must be opened by `f_findfirst` with valid `dp.pat`, `fno` valid/aligned, and
    /// [`Self::hook_slot`] entered.
    unsafe fn f_findnext(dp: *mut Self::Dir, fno: *mut Self::FilInfo) -> FatRc;
    /// # Safety
    /// `path` must be NUL-terminated, `nclst` and `fatfs` valid out pointers, and
    /// [`Self::hook_slot`] entered.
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

#[cfg(any(fatfs_target = "f072", fatfs_target = "host"))]
#[allow(dead_code)]
const ARM_LAYOUT_072: [u16; 59] = [
    core::mem::size_of::<FatFs072>() as u16,
    core::mem::align_of::<FatFs072>() as u16,
    core::mem::offset_of!(FatFs072, fs_type) as u16,
    core::mem::offset_of!(FatFs072, pdrv) as u16,
    core::mem::offset_of!(FatFs072, n_fats) as u16,
    core::mem::offset_of!(FatFs072, wflag) as u16,
    core::mem::offset_of!(FatFs072, fsi_flag) as u16,
    core::mem::offset_of!(FatFs072, reserved) as u16,
    core::mem::offset_of!(FatFs072, id) as u16,
    core::mem::offset_of!(FatFs072, n_rootdir) as u16,
    core::mem::offset_of!(FatFs072, csize) as u16,
    core::mem::offset_of!(FatFs072, last_clst) as u16,
    core::mem::offset_of!(FatFs072, free_clst) as u16,
    core::mem::offset_of!(FatFs072, n_fatent) as u16,
    core::mem::offset_of!(FatFs072, fsize) as u16,
    core::mem::offset_of!(FatFs072, volbase) as u16,
    core::mem::offset_of!(FatFs072, fatbase) as u16,
    core::mem::offset_of!(FatFs072, dirbase) as u16,
    core::mem::offset_of!(FatFs072, database) as u16,
    core::mem::offset_of!(FatFs072, winsect) as u16,
    core::mem::offset_of!(FatFs072, win) as u16,
    core::mem::size_of::<FfObjId072>() as u16,
    core::mem::align_of::<FfObjId072>() as u16,
    core::mem::offset_of!(FfObjId072, fs) as u16,
    core::mem::offset_of!(FfObjId072, id) as u16,
    core::mem::offset_of!(FfObjId072, attr) as u16,
    core::mem::offset_of!(FfObjId072, stat) as u16,
    core::mem::offset_of!(FfObjId072, sclust) as u16,
    core::mem::offset_of!(FfObjId072, objsize) as u16,
    core::mem::size_of::<Fil072>() as u16,
    core::mem::align_of::<Fil072>() as u16,
    core::mem::offset_of!(Fil072, obj) as u16,
    core::mem::offset_of!(Fil072, flag) as u16,
    core::mem::offset_of!(Fil072, err) as u16,
    core::mem::offset_of!(Fil072, reserved) as u16,
    core::mem::offset_of!(Fil072, fptr) as u16,
    core::mem::offset_of!(Fil072, clust) as u16,
    core::mem::offset_of!(Fil072, sect) as u16,
    core::mem::offset_of!(Fil072, dir_sect) as u16,
    core::mem::offset_of!(Fil072, dir_ptr) as u16,
    core::mem::offset_of!(Fil072, buf) as u16,
    core::mem::size_of::<Dir072>() as u16,
    core::mem::align_of::<Dir072>() as u16,
    core::mem::offset_of!(Dir072, obj) as u16,
    core::mem::offset_of!(Dir072, dptr) as u16,
    core::mem::offset_of!(Dir072, clust) as u16,
    core::mem::offset_of!(Dir072, sect) as u16,
    core::mem::offset_of!(Dir072, dir) as u16,
    core::mem::offset_of!(Dir072, fn_) as u16,
    core::mem::offset_of!(Dir072, pat) as u16,
    core::mem::size_of::<FilInfo072>() as u16,
    core::mem::align_of::<FilInfo072>() as u16,
    core::mem::offset_of!(FilInfo072, fsize) as u16,
    core::mem::offset_of!(FilInfo072, fdate) as u16,
    core::mem::offset_of!(FilInfo072, ftime) as u16,
    core::mem::offset_of!(FilInfo072, fattrib) as u16,
    core::mem::offset_of!(FilInfo072, fname) as u16,
    core::mem::size_of::<FatRc>() as u16,
    core::mem::size_of::<FatRc>() as u16,
];

#[cfg(any(fatfs_target = "f303", fatfs_target = "host"))]
#[allow(dead_code)]
const ARM_LAYOUT_303: [u16; 69] = [
    core::mem::size_of::<FatFs303>() as u16,
    core::mem::align_of::<FatFs303>() as u16,
    core::mem::offset_of!(FatFs303, fs_type) as u16,
    core::mem::offset_of!(FatFs303, pdrv) as u16,
    core::mem::offset_of!(FatFs303, n_fats) as u16,
    core::mem::offset_of!(FatFs303, wflag) as u16,
    core::mem::offset_of!(FatFs303, fsi_flag) as u16,
    core::mem::offset_of!(FatFs303, reserved) as u16,
    core::mem::offset_of!(FatFs303, id) as u16,
    core::mem::offset_of!(FatFs303, n_rootdir) as u16,
    core::mem::offset_of!(FatFs303, csize) as u16,
    core::mem::offset_of!(FatFs303, lfnbuf) as u16,
    core::mem::offset_of!(FatFs303, dirbuf) as u16,
    core::mem::offset_of!(FatFs303, last_clst) as u16,
    core::mem::offset_of!(FatFs303, free_clst) as u16,
    core::mem::offset_of!(FatFs303, n_fatent) as u16,
    core::mem::offset_of!(FatFs303, fsize) as u16,
    core::mem::offset_of!(FatFs303, volbase) as u16,
    core::mem::offset_of!(FatFs303, fatbase) as u16,
    core::mem::offset_of!(FatFs303, dirbase) as u16,
    core::mem::offset_of!(FatFs303, database) as u16,
    core::mem::offset_of!(FatFs303, bitbase) as u16,
    core::mem::offset_of!(FatFs303, winsect) as u16,
    core::mem::offset_of!(FatFs303, win) as u16,
    core::mem::size_of::<FfObjId303>() as u16,
    core::mem::align_of::<FfObjId303>() as u16,
    core::mem::offset_of!(FfObjId303, fs) as u16,
    core::mem::offset_of!(FfObjId303, id) as u16,
    core::mem::offset_of!(FfObjId303, attr) as u16,
    core::mem::offset_of!(FfObjId303, stat) as u16,
    core::mem::offset_of!(FfObjId303, sclust) as u16,
    core::mem::offset_of!(FfObjId303, objsize) as u16,
    core::mem::offset_of!(FfObjId303, n_cont) as u16,
    core::mem::offset_of!(FfObjId303, n_frag) as u16,
    core::mem::offset_of!(FfObjId303, c_scl) as u16,
    core::mem::offset_of!(FfObjId303, c_size) as u16,
    core::mem::offset_of!(FfObjId303, c_ofs) as u16,
    core::mem::size_of::<Fil303>() as u16,
    core::mem::align_of::<Fil303>() as u16,
    core::mem::offset_of!(Fil303, obj) as u16,
    core::mem::offset_of!(Fil303, flag) as u16,
    core::mem::offset_of!(Fil303, err) as u16,
    core::mem::offset_of!(Fil303, reserved) as u16,
    core::mem::offset_of!(Fil303, fptr) as u16,
    core::mem::offset_of!(Fil303, clust) as u16,
    core::mem::offset_of!(Fil303, sect) as u16,
    core::mem::offset_of!(Fil303, dir_sect) as u16,
    core::mem::offset_of!(Fil303, dir_ptr) as u16,
    core::mem::offset_of!(Fil303, buf) as u16,
    core::mem::size_of::<Dir303>() as u16,
    core::mem::align_of::<Dir303>() as u16,
    core::mem::offset_of!(Dir303, obj) as u16,
    core::mem::offset_of!(Dir303, dptr) as u16,
    core::mem::offset_of!(Dir303, clust) as u16,
    core::mem::offset_of!(Dir303, sect) as u16,
    core::mem::offset_of!(Dir303, dir) as u16,
    core::mem::offset_of!(Dir303, fn_) as u16,
    core::mem::offset_of!(Dir303, blk_ofs) as u16,
    core::mem::offset_of!(Dir303, pat) as u16,
    core::mem::size_of::<FilInfo303>() as u16,
    core::mem::align_of::<FilInfo303>() as u16,
    core::mem::offset_of!(FilInfo303, fsize) as u16,
    core::mem::offset_of!(FilInfo303, fdate) as u16,
    core::mem::offset_of!(FilInfo303, ftime) as u16,
    core::mem::offset_of!(FilInfo303, fattrib) as u16,
    core::mem::offset_of!(FilInfo303, altname) as u16,
    core::mem::offset_of!(FilInfo303, fname) as u16,
    core::mem::size_of::<FatRc>() as u16,
    core::mem::size_of::<FatRc>() as u16,
];

#[cfg(fatfs_target = "f072")]
pub const fn arm_layout_table() -> &'static [u16] {
    &ARM_LAYOUT_072
}

#[cfg(fatfs_target = "f303")]
pub const fn arm_layout_table() -> &'static [u16] {
    &ARM_LAYOUT_303
}

#[cfg(all(test, not(target_os = "none")))]
mod abi_tests {
    use super::*;
    use std::format;
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;
    use std::string::String;
    use std::vec;
    use std::vec::Vec;

    fn arm_tool(name: &str) -> PathBuf {
        if let Some(dir) = std::env::var_os("ARM_GCC_BIN") {
            let p = PathBuf::from(dir).join(name);
            if p.exists() {
                return p;
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            let p = PathBuf::from(home)
                .join(".cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin")
                .join(name);
            if p.exists() {
                return p;
            }
        }
        PathBuf::from(name)
    }

    const PROBE_072_C: &str = r#"
#include <stddef.h>
#include <stdint.h>
#include "ff.h"
#include "diskio.h"
const uint16_t abi_table[] = {
  sizeof(FATFS), _Alignof(FATFS),
  offsetof(FATFS, fs_type), offsetof(FATFS, pdrv), offsetof(FATFS, n_fats),
  offsetof(FATFS, wflag), offsetof(FATFS, fsi_flag), offsetof(FATFS, reserved),
  offsetof(FATFS, id), offsetof(FATFS, n_rootdir), offsetof(FATFS, csize),
  offsetof(FATFS, last_clst), offsetof(FATFS, free_clst), offsetof(FATFS, n_fatent),
  offsetof(FATFS, fsize), offsetof(FATFS, volbase), offsetof(FATFS, fatbase),
  offsetof(FATFS, dirbase), offsetof(FATFS, database), offsetof(FATFS, winsect),
  offsetof(FATFS, win),
  sizeof(FFOBJID), _Alignof(FFOBJID),
  offsetof(FFOBJID, fs), offsetof(FFOBJID, id), offsetof(FFOBJID, attr),
  offsetof(FFOBJID, stat), offsetof(FFOBJID, sclust), offsetof(FFOBJID, objsize),
  sizeof(FIL), _Alignof(FIL),
  offsetof(FIL, obj), offsetof(FIL, flag), offsetof(FIL, err),
  offsetof(FIL, reserved), offsetof(FIL, fptr), offsetof(FIL, clust),
  offsetof(FIL, sect), offsetof(FIL, dir_sect), offsetof(FIL, dir_ptr),
  offsetof(FIL, buf),
  sizeof(DIR), _Alignof(DIR),
  offsetof(DIR, obj), offsetof(DIR, dptr), offsetof(DIR, clust),
  offsetof(DIR, sect), offsetof(DIR, dir), offsetof(DIR, fn),
  offsetof(DIR, pat),
  sizeof(FILINFO), _Alignof(FILINFO),
  offsetof(FILINFO, fsize), offsetof(FILINFO, fdate), offsetof(FILINFO, ftime),
  offsetof(FILINFO, fattrib), offsetof(FILINFO, fname),
  sizeof(FRESULT), sizeof(DRESULT),
};
"#;

    const PROBE_303_C: &str = r#"
#include <stddef.h>
#include <stdint.h>
#include "ff.h"
#include "diskio.h"
const uint16_t abi_table[] = {
  sizeof(FATFS), _Alignof(FATFS),
  offsetof(FATFS, fs_type), offsetof(FATFS, pdrv), offsetof(FATFS, n_fats),
  offsetof(FATFS, wflag), offsetof(FATFS, fsi_flag), offsetof(FATFS, reserved),
  offsetof(FATFS, id), offsetof(FATFS, n_rootdir), offsetof(FATFS, csize),
  offsetof(FATFS, lfnbuf), offsetof(FATFS, dirbuf),
  offsetof(FATFS, last_clst), offsetof(FATFS, free_clst), offsetof(FATFS, n_fatent),
  offsetof(FATFS, fsize), offsetof(FATFS, volbase), offsetof(FATFS, fatbase),
  offsetof(FATFS, dirbase), offsetof(FATFS, database), offsetof(FATFS, bitbase),
  offsetof(FATFS, winsect), offsetof(FATFS, win),
  sizeof(FFOBJID), _Alignof(FFOBJID),
  offsetof(FFOBJID, fs), offsetof(FFOBJID, id), offsetof(FFOBJID, attr),
  offsetof(FFOBJID, stat), offsetof(FFOBJID, sclust), offsetof(FFOBJID, objsize),
  offsetof(FFOBJID, n_cont), offsetof(FFOBJID, n_frag), offsetof(FFOBJID, c_scl),
  offsetof(FFOBJID, c_size), offsetof(FFOBJID, c_ofs),
  sizeof(FIL), _Alignof(FIL),
  offsetof(FIL, obj), offsetof(FIL, flag), offsetof(FIL, err),
  offsetof(FIL, reserved), offsetof(FIL, fptr), offsetof(FIL, clust),
  offsetof(FIL, sect), offsetof(FIL, dir_sect), offsetof(FIL, dir_ptr),
  offsetof(FIL, buf),
  sizeof(DIR), _Alignof(DIR),
  offsetof(DIR, obj), offsetof(DIR, dptr), offsetof(DIR, clust),
  offsetof(DIR, sect), offsetof(DIR, dir), offsetof(DIR, fn),
  offsetof(DIR, blk_ofs), offsetof(DIR, pat),
  sizeof(FILINFO), _Alignof(FILINFO),
  offsetof(FILINFO, fsize), offsetof(FILINFO, fdate), offsetof(FILINFO, ftime),
  offsetof(FILINFO, fattrib), offsetof(FILINFO, altname), offsetof(FILINFO, fname),
  sizeof(FRESULT), sizeof(DRESULT),
};
"#;

    fn fatfs_baseline_dir() -> PathBuf {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let out = Command::new(manifest_dir.join("../../checks/c-baseline"))
            .output()
            .expect("run checks/c-baseline");
        assert!(
            out.status.success(),
            "checks/c-baseline failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        PathBuf::from(String::from_utf8(out.stdout).unwrap().trim()).join("FatFs")
    }

    #[test]
    fn c_abi_struct_layouts_match_ff_h() {
        let fatfs_dir = fatfs_baseline_dir();
        let tmp = PathBuf::from(env!("OUT_DIR")).join("abi_probe");
        fs::create_dir_all(&tmp).unwrap();

        for (tag, extra, body, expected) in [
            ("072", vec![], PROBE_072_C, ARM_LAYOUT_072.as_slice()),
            (
                "303",
                vec!["-DNANOVNA_F303"],
                PROBE_303_C,
                ARM_LAYOUT_303.as_slice(),
            ),
        ] {
            let probe_c = tmp.join(format!("host_probe_{tag}.c"));
            let probe_bin = tmp.join(format!("host_probe_{tag}"));
            let src = format!(
                "#include <stdio.h>\n{body}\nint main(void){{\n  for(size_t i=0;i<sizeof(abi_table)/sizeof(abi_table[0]);i++) printf(\"%u \", abi_table[i]);\n  return 0;\n}}\n"
            );
            fs::write(&probe_c, src).unwrap();
            let mut cmd = Command::new("cc");
            cmd.arg("-std=c11").arg("-I").arg(&fatfs_dir).args(&extra);
            cmd.arg(&probe_c).arg("-o").arg(&probe_bin);
            assert!(cmd.status().unwrap().success());
            let out = Command::new(&probe_bin).output().unwrap();
            let got: Vec<u16> = String::from_utf8(out.stdout)
                .unwrap()
                .split_whitespace()
                .map(|s| s.parse().unwrap())
                .collect();
            assert_eq!(got.as_slice(), expected, "host layout mismatch for {tag}");
        }
    }

    #[test]
    fn arm_abi_struct_layouts_match_arm_gcc_and_rustc() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let workspace_dir = manifest_dir.join("../../");
        let fatfs_dir = fatfs_baseline_dir();
        let tmp = PathBuf::from(env!("OUT_DIR")).join("arm_abi_probe");
        fs::create_dir_all(&tmp).unwrap();

        let arm_gcc = arm_tool("arm-none-eabi-gcc");
        let arm_objcopy = arm_tool("arm-none-eabi-objcopy");

        for (tag, arm_flags, rust_target, body, expected_len) in [
            (
                "f072",
                vec!["-mcpu=cortex-m0", "-mthumb", "-Os"],
                "thumbv6m-none-eabi",
                PROBE_072_C,
                59usize,
            ),
            (
                "f303",
                vec![
                    "-mcpu=cortex-m4",
                    "-mthumb",
                    "-mfloat-abi=hard",
                    "-mfpu=fpv4-sp-d16",
                    "-Os",
                    "-DNANOVNA_F303",
                ],
                "thumbv7em-none-eabihf",
                PROBE_303_C,
                69usize,
            ),
        ] {
            // 1. Compile C struct table with arm-none-eabi-gcc and extract raw .rodata u16 words.
            let c_path = tmp.join(format!("arm_probe_{tag}.c"));
            let c_obj = tmp.join(format!("arm_probe_{tag}.o"));
            let c_bin = tmp.join(format!("arm_probe_{tag}.bin"));
            fs::write(&c_path, body).unwrap();
            assert!(
                Command::new(&arm_gcc)
                    .args(&arm_flags)
                    .arg("-std=c11")
                    .arg("-I")
                    .arg(&fatfs_dir)
                    .arg("-c")
                    .arg(&c_path)
                    .arg("-o")
                    .arg(&c_obj)
                    .status()
                    .unwrap()
                    .success()
            );
            assert!(
                Command::new(&arm_objcopy)
                    .arg("-O")
                    .arg("binary")
                    .arg("-j")
                    .arg(".rodata")
                    .arg(&c_obj)
                    .arg(&c_bin)
                    .status()
                    .unwrap()
                    .success()
            );
            let c_bytes = fs::read(&c_bin).unwrap();
            assert_eq!(c_bytes.len(), expected_len * 2, "C table len for {tag}");
            let c_vals: Vec<u16> = c_bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b))
                .collect();

            // 2. Compile vna-fatfs for the ARM target and extract `arm_layout_table` bytes via rustc.
            let target_dir = std::env::var_os("CARGO_TARGET_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| workspace_dir.join("target"));
            assert!(
                Command::new("cargo")
                    .current_dir(&workspace_dir)
                    .env("CARGO_TARGET_DIR", &target_dir)
                    .args([
                        "build",
                        "--locked",
                        "--release",
                        "--target",
                        rust_target,
                        "-p",
                        "vna-fatfs",
                    ])
                    .status()
                    .unwrap()
                    .success()
            );
            let rlib = target_dir
                .join(rust_target)
                .join("release/libvna_fatfs.rlib");
            let deps = target_dir.join(rust_target).join("release/deps");
            let rs_probe = tmp.join(format!("rust_probe_{tag}.rs"));
            let rs_obj = tmp.join(format!("rust_probe_{tag}.o"));
            let rs_bin = tmp.join(format!("rust_probe_{tag}.bin"));
            fs::write(
                &rs_probe,
                "#![no_std]\n#![crate_type = \"lib\"]\nextern crate vna_fatfs;\n#[unsafe(no_mangle)]\npub static RUST_ABI_LEN: usize = vna_fatfs::abi::arm_layout_table().len();\n#[unsafe(no_mangle)]\npub static RUST_ABI_PTR: &[u16] = vna_fatfs::abi::arm_layout_table();\n",
            )
            .unwrap();
            // Even simpler: copy the table directly by value into a fixed array static in .rodata!
            let rs_probe_flat = format!(
                "#![no_std]\n#![crate_type = \"rlib\"]\nextern crate vna_fatfs;\nconst T: &[u16] = vna_fatfs::abi::arm_layout_table();\n#[unsafe(no_mangle)]\n#[unsafe(link_section = \".abi_probe\")]\npub static RUST_ABI: [u16; {expected_len}] = {{\n  let mut out = [0u16; {expected_len}];\n  let mut i = 0;\n  while i < {expected_len} {{ out[i] = T[i]; i += 1; }}\n  out\n}};\n"
            );
            fs::write(&rs_probe, rs_probe_flat).unwrap();
            assert!(
                Command::new("rustc")
                    .current_dir(&workspace_dir)
                    .args([
                        "--edition",
                        "2024",
                        "--target",
                        rust_target,
                        "-C",
                        "opt-level=z",
                        "--emit=obj",
                        "-L",
                    ])
                    .arg(&deps)
                    .arg("--extern")
                    .arg(format!("vna_fatfs={}", rlib.display()))
                    .arg(&rs_probe)
                    .arg("-o")
                    .arg(&rs_obj)
                    .status()
                    .unwrap()
                    .success()
            );
            assert!(
                Command::new(&arm_objcopy)
                    .arg("-O")
                    .arg("binary")
                    .arg("-j")
                    .arg(".abi_probe")
                    .arg(&rs_obj)
                    .arg(&rs_bin)
                    .status()
                    .unwrap()
                    .success()
            );
            let rs_bytes = fs::read(&rs_bin).unwrap();
            assert_eq!(rs_bytes.len(), expected_len * 2, "Rust table len for {tag}");
            let rs_vals: Vec<u16> = rs_bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b))
                .collect();

            assert_eq!(
                rs_vals, c_vals,
                "ARM ABI mismatch between rustc ({rust_target}) and arm-none-eabi-gcc for {tag}"
            );
        }
    }
}

//! FFI symbol bindings and `disk_*` exports for F072 and F303 FatFs configurations.

#[cfg(any(fatfs_target = "f072", fatfs_target = "host"))]
pub(crate) mod v072 {
    use crate::hook::HookSlot;
    use crate::sys::{
        Dir072, FatFs072, FatFsVariant, FatRc, Fil072, FilInfo072, c_bytes_until_nul,
    };
    use core::ffi::{c_char, c_void};

    #[doc(hidden)]
    pub struct Variant072;

    #[cfg(not(target_os = "none"))]
    std::thread_local! {
        static SLOT_072: core::cell::Cell<Option<core::ptr::NonNull<dyn crate::hook::DiskBackend + 'static>>> = const { core::cell::Cell::new(None) };
        static MOUNTED_072: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    }

    #[cfg(not(target_os = "none"))]
    static LOCK_072: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[cfg(not(target_os = "none"))]
    static HOOK_072: HookSlot = HookSlot::new(&SLOT_072, &MOUNTED_072, &LOCK_072);

    #[cfg(target_os = "none")]
    static HOOK_072: HookSlot = HookSlot::new();

    #[cfg(target_os = "none")]
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn strchr(s: *const c_char, c: core::ffi::c_int) -> *mut c_char {
        let mut cur = s.cast::<u8>();
        let target = c as u8;
        // SAFETY: C `strchr` reads a NUL-terminated string provided by `FatFs/ff.c`.
        unsafe {
            loop {
                let ch = *cur;
                if ch == target {
                    return cur.cast_mut().cast();
                }
                if ch == 0 {
                    return core::ptr::null_mut();
                }
                cur = cur.add(1);
            }
        }
    }

    #[cfg_attr(target_os = "none", unsafe(export_name = "disk_initialize"))]
    #[cfg_attr(not(target_os = "none"), unsafe(export_name = "f072_disk_initialize"))]
    pub extern "C" fn disk_initialize(pdrv: u8) -> u8 {
        HOOK_072.on_disk_initialize(pdrv)
    }

    #[cfg_attr(target_os = "none", unsafe(export_name = "disk_status"))]
    #[cfg_attr(not(target_os = "none"), unsafe(export_name = "f072_disk_status"))]
    pub extern "C" fn disk_status(pdrv: u8) -> u8 {
        HOOK_072.on_disk_status(pdrv)
    }

    /// # Safety
    /// `buff` must be valid for `count * 512` writable bytes when `count > 0` and `pdrv == 0`.
    #[cfg_attr(target_os = "none", unsafe(export_name = "disk_read"))]
    #[cfg_attr(not(target_os = "none"), unsafe(export_name = "f072_disk_read"))]
    pub unsafe extern "C" fn disk_read(pdrv: u8, buff: *mut u8, sector: u32, count: u32) -> FatRc {
        // SAFETY: Caller satisfies `disk_read` buffer preconditions.
        unsafe { HOOK_072.on_disk_read(pdrv, buff, sector, count) }
    }

    /// # Safety
    /// `buff` must be valid for `count * 512` readable bytes when `count > 0` and `pdrv == 0`.
    #[cfg_attr(target_os = "none", unsafe(export_name = "disk_write"))]
    #[cfg_attr(not(target_os = "none"), unsafe(export_name = "f072_disk_write"))]
    pub unsafe extern "C" fn disk_write(
        pdrv: u8,
        buff: *const u8,
        sector: u32,
        count: u32,
    ) -> FatRc {
        // SAFETY: Caller satisfies `disk_write` buffer preconditions.
        unsafe { HOOK_072.on_disk_write(pdrv, buff, sector, count) }
    }

    /// # Safety
    /// Non-null `buff` must satisfy FatFs `disk_ioctl` size requirements for `cmd`.
    #[cfg_attr(target_os = "none", unsafe(export_name = "disk_ioctl"))]
    #[cfg_attr(not(target_os = "none"), unsafe(export_name = "f072_disk_ioctl"))]
    pub unsafe extern "C" fn disk_ioctl(pdrv: u8, cmd: u8, buff: *mut c_void) -> FatRc {
        // SAFETY: Caller satisfies `disk_ioctl` buffer preconditions.
        unsafe { HOOK_072.on_disk_ioctl(pdrv, cmd, buff) }
    }

    #[cfg_attr(target_os = "none", unsafe(export_name = "get_fattime"))]
    #[cfg_attr(not(target_os = "none"), unsafe(export_name = "f072_get_fattime"))]
    pub extern "C" fn get_fattime() -> u32 {
        HOOK_072.on_get_fattime()
    }

    #[cfg(target_os = "none")]
    unsafe extern "C" {
        fn f_mount(fs: *mut FatFs072, path: *const c_char, opt: u8) -> FatRc;
        fn f_open(fil: *mut Fil072, path: *const c_char, mode: u8) -> FatRc;
        fn f_close(fil: *mut Fil072) -> FatRc;
        fn f_read(fil: *mut Fil072, buff: *mut c_void, btr: u32, br: *mut u32) -> FatRc;
        fn f_write(fil: *mut Fil072, buff: *const c_void, btw: u32, bw: *mut u32) -> FatRc;
        fn f_lseek(fil: *mut Fil072, ofs: u32) -> FatRc;
        fn f_sync(fil: *mut Fil072) -> FatRc;
        fn f_truncate(fil: *mut Fil072) -> FatRc;
        fn f_unlink(path: *const c_char) -> FatRc;
        fn f_rename(old: *const c_char, new: *const c_char) -> FatRc;
        fn f_mkdir(path: *const c_char) -> FatRc;
        fn f_stat(path: *const c_char, fno: *mut FilInfo072) -> FatRc;
        fn f_opendir(dp: *mut Dir072, path: *const c_char) -> FatRc;
        fn f_closedir(dp: *mut Dir072) -> FatRc;
        fn f_readdir(dp: *mut Dir072, fno: *mut FilInfo072) -> FatRc;
        fn f_findfirst(
            dp: *mut Dir072,
            fno: *mut FilInfo072,
            path: *const c_char,
            pat: *const c_char,
        ) -> FatRc;
        fn f_findnext(dp: *mut Dir072, fno: *mut FilInfo072) -> FatRc;
        fn f_getfree(path: *const c_char, nclst: *mut u32, fatfs: *mut *mut FatFs072) -> FatRc;
    }

    #[cfg(not(target_os = "none"))]
    unsafe extern "C" {
        #[link_name = "f072_f_mount"]
        fn f_mount(fs: *mut FatFs072, path: *const c_char, opt: u8) -> FatRc;
        #[link_name = "f072_f_open"]
        fn f_open(fil: *mut Fil072, path: *const c_char, mode: u8) -> FatRc;
        #[link_name = "f072_f_close"]
        fn f_close(fil: *mut Fil072) -> FatRc;
        #[link_name = "f072_f_read"]
        fn f_read(fil: *mut Fil072, buff: *mut c_void, btr: u32, br: *mut u32) -> FatRc;
        #[link_name = "f072_f_write"]
        fn f_write(fil: *mut Fil072, buff: *const c_void, btw: u32, bw: *mut u32) -> FatRc;
        #[link_name = "f072_f_lseek"]
        fn f_lseek(fil: *mut Fil072, ofs: u32) -> FatRc;
        #[link_name = "f072_f_sync"]
        fn f_sync(fil: *mut Fil072) -> FatRc;
        #[link_name = "f072_f_truncate"]
        fn f_truncate(fil: *mut Fil072) -> FatRc;
        #[link_name = "f072_f_unlink"]
        fn f_unlink(path: *const c_char) -> FatRc;
        #[link_name = "f072_f_rename"]
        fn f_rename(old: *const c_char, new: *const c_char) -> FatRc;
        #[link_name = "f072_f_mkdir"]
        fn f_mkdir(path: *const c_char) -> FatRc;
        #[link_name = "f072_f_stat"]
        fn f_stat(path: *const c_char, fno: *mut FilInfo072) -> FatRc;
        #[link_name = "f072_f_opendir"]
        fn f_opendir(dp: *mut Dir072, path: *const c_char) -> FatRc;
        #[link_name = "f072_f_closedir"]
        fn f_closedir(dp: *mut Dir072) -> FatRc;
        #[link_name = "f072_f_readdir"]
        fn f_readdir(dp: *mut Dir072, fno: *mut FilInfo072) -> FatRc;
        #[link_name = "f072_f_findfirst"]
        fn f_findfirst(
            dp: *mut Dir072,
            fno: *mut FilInfo072,
            path: *const c_char,
            pat: *const c_char,
        ) -> FatRc;
        #[link_name = "f072_f_findnext"]
        fn f_findnext(dp: *mut Dir072, fno: *mut FilInfo072) -> FatRc;
        #[link_name = "f072_f_getfree"]
        fn f_getfree(path: *const c_char, nclst: *mut u32, fatfs: *mut *mut FatFs072) -> FatRc;
    }

    impl FatFsVariant for Variant072 {
        type FatFs = FatFs072;
        type Fil = Fil072;
        type Dir = Dir072;
        type FilInfo = FilInfo072;
        type FSize = u32;
        type Info = crate::fs::FileInfo<13, 0, u32>;

        fn zeroed_dir() -> Self::Dir {
            // SAFETY: `Dir072` is a C POD struct whose zero representation is valid.
            unsafe { core::mem::zeroed() }
        }
        fn zeroed_filinfo() -> Self::FilInfo {
            // SAFETY: `FilInfo072` is a C POD struct whose zero representation is valid.
            unsafe { core::mem::zeroed() }
        }
        fn set_dir_pat(dir: &mut Self::Dir, pat: *const c_char) {
            dir.pat = pat;
        }
        fn fil_size(fil: &Self::Fil) -> Self::FSize {
            fil.obj.objsize
        }
        fn fil_tell(fil: &Self::Fil) -> Self::FSize {
            fil.fptr
        }
        fn filinfo_has_entry(info: &Self::FilInfo) -> bool {
            info.fname[0] != 0
        }
        fn fill_filinfo(raw: &Self::FilInfo, dst: &mut Self::Info) {
            dst.fill_from(
                raw.fsize,
                raw.fdate,
                raw.ftime,
                raw.fattrib,
                c_bytes_until_nul(&raw.fname),
                &[],
            );
        }
        fn hook_slot() -> &'static HookSlot {
            let _ = disk_initialize as extern "C" fn(u8) -> u8;
            let _ = disk_status as extern "C" fn(u8) -> u8;
            let _ = disk_read as unsafe extern "C" fn(u8, *mut u8, u32, u32) -> FatRc;
            let _ = disk_write as unsafe extern "C" fn(u8, *const u8, u32, u32) -> FatRc;
            let _ = disk_ioctl as unsafe extern "C" fn(u8, u8, *mut c_void) -> FatRc;
            let _ = get_fattime as extern "C" fn() -> u32;
            &HOOK_072
        }

        unsafe fn f_mount(fs: *mut Self::FatFs, path: *const c_char, opt: u8) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_mount(fs, path, opt) }
        }
        unsafe fn f_open(fil: *mut Self::Fil, path: *const c_char, mode: u8) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_open(fil, path, mode) }
        }
        unsafe fn f_close(fil: *mut Self::Fil) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_close(fil) }
        }
        unsafe fn f_read(fil: *mut Self::Fil, buff: *mut c_void, btr: u32, br: *mut u32) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_read(fil, buff, btr, br) }
        }
        unsafe fn f_write(
            fil: *mut Self::Fil,
            buff: *const c_void,
            btw: u32,
            bw: *mut u32,
        ) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_write(fil, buff, btw, bw) }
        }
        unsafe fn f_lseek(fil: *mut Self::Fil, ofs: Self::FSize) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_lseek(fil, ofs) }
        }
        unsafe fn f_sync(fil: *mut Self::Fil) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_sync(fil) }
        }
        unsafe fn f_truncate(fil: *mut Self::Fil) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_truncate(fil) }
        }
        unsafe fn f_unlink(path: *const c_char) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_unlink(path) }
        }
        unsafe fn f_rename(old: *const c_char, new: *const c_char) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_rename(old, new) }
        }
        unsafe fn f_mkdir(path: *const c_char) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_mkdir(path) }
        }
        unsafe fn f_stat(path: *const c_char, fno: *mut Self::FilInfo) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_stat(path, fno) }
        }
        unsafe fn f_opendir(dp: *mut Self::Dir, path: *const c_char) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_opendir(dp, path) }
        }
        unsafe fn f_closedir(dp: *mut Self::Dir) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_closedir(dp) }
        }
        unsafe fn f_readdir(dp: *mut Self::Dir, fno: *mut Self::FilInfo) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_readdir(dp, fno) }
        }
        unsafe fn f_findfirst(
            dp: *mut Self::Dir,
            fno: *mut Self::FilInfo,
            path: *const c_char,
            pat: *const c_char,
        ) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_findfirst(dp, fno, path, pat) }
        }
        unsafe fn f_findnext(dp: *mut Self::Dir, fno: *mut Self::FilInfo) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_findnext(dp, fno) }
        }
        unsafe fn f_getfree(
            path: *const c_char,
            nclst: *mut u32,
            fatfs: *mut *mut Self::FatFs,
        ) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_getfree(path, nclst, fatfs) }
        }
    }
}

#[cfg(any(fatfs_target = "f303", fatfs_target = "host"))]
pub(crate) mod v303 {
    use crate::hook::HookSlot;
    use crate::sys::{
        Dir303, FatFs303, FatFsVariant, FatRc, Fil303, FilInfo303, c_bytes_until_nul,
    };
    use core::ffi::{c_char, c_void};

    #[doc(hidden)]
    pub struct Variant303;

    #[cfg(not(target_os = "none"))]
    std::thread_local! {
        static SLOT_303: core::cell::Cell<Option<core::ptr::NonNull<dyn crate::hook::DiskBackend + 'static>>> = const { core::cell::Cell::new(None) };
        static MOUNTED_303: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    }

    #[cfg(not(target_os = "none"))]
    static LOCK_303: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[cfg(not(target_os = "none"))]
    static HOOK_303: HookSlot = HookSlot::new(&SLOT_303, &MOUNTED_303, &LOCK_303);

    #[cfg(target_os = "none")]
    static HOOK_303: HookSlot = HookSlot::new();

    #[cfg_attr(target_os = "none", unsafe(export_name = "disk_initialize"))]
    #[cfg_attr(not(target_os = "none"), unsafe(export_name = "f303_disk_initialize"))]
    pub extern "C" fn disk_initialize(pdrv: u8) -> u8 {
        HOOK_303.on_disk_initialize(pdrv)
    }

    #[cfg_attr(target_os = "none", unsafe(export_name = "disk_status"))]
    #[cfg_attr(not(target_os = "none"), unsafe(export_name = "f303_disk_status"))]
    pub extern "C" fn disk_status(pdrv: u8) -> u8 {
        HOOK_303.on_disk_status(pdrv)
    }

    /// # Safety
    /// `buff` must be valid for `count * 512` writable bytes when `count > 0` and `pdrv == 0`.
    #[cfg_attr(target_os = "none", unsafe(export_name = "disk_read"))]
    #[cfg_attr(not(target_os = "none"), unsafe(export_name = "f303_disk_read"))]
    pub unsafe extern "C" fn disk_read(pdrv: u8, buff: *mut u8, sector: u32, count: u32) -> FatRc {
        // SAFETY: Caller satisfies `disk_read` buffer preconditions.
        unsafe { HOOK_303.on_disk_read(pdrv, buff, sector, count) }
    }

    /// # Safety
    /// `buff` must be valid for `count * 512` readable bytes when `count > 0` and `pdrv == 0`.
    #[cfg_attr(target_os = "none", unsafe(export_name = "disk_write"))]
    #[cfg_attr(not(target_os = "none"), unsafe(export_name = "f303_disk_write"))]
    pub unsafe extern "C" fn disk_write(
        pdrv: u8,
        buff: *const u8,
        sector: u32,
        count: u32,
    ) -> FatRc {
        // SAFETY: Caller satisfies `disk_write` buffer preconditions.
        unsafe { HOOK_303.on_disk_write(pdrv, buff, sector, count) }
    }

    /// # Safety
    /// Non-null `buff` must satisfy FatFs `disk_ioctl` size requirements for `cmd`.
    #[cfg_attr(target_os = "none", unsafe(export_name = "disk_ioctl"))]
    #[cfg_attr(not(target_os = "none"), unsafe(export_name = "f303_disk_ioctl"))]
    pub unsafe extern "C" fn disk_ioctl(pdrv: u8, cmd: u8, buff: *mut c_void) -> FatRc {
        // SAFETY: Caller satisfies `disk_ioctl` buffer preconditions.
        unsafe { HOOK_303.on_disk_ioctl(pdrv, cmd, buff) }
    }

    #[cfg_attr(target_os = "none", unsafe(export_name = "get_fattime"))]
    #[cfg_attr(not(target_os = "none"), unsafe(export_name = "f303_get_fattime"))]
    pub extern "C" fn get_fattime() -> u32 {
        HOOK_303.on_get_fattime()
    }

    #[cfg(target_os = "none")]
    unsafe extern "C" {
        fn f_mount(fs: *mut FatFs303, path: *const c_char, opt: u8) -> FatRc;
        fn f_open(fil: *mut Fil303, path: *const c_char, mode: u8) -> FatRc;
        fn f_close(fil: *mut Fil303) -> FatRc;
        fn f_read(fil: *mut Fil303, buff: *mut c_void, btr: u32, br: *mut u32) -> FatRc;
        fn f_write(fil: *mut Fil303, buff: *const c_void, btw: u32, bw: *mut u32) -> FatRc;
        fn f_lseek(fil: *mut Fil303, ofs: u64) -> FatRc;
        fn f_sync(fil: *mut Fil303) -> FatRc;
        fn f_truncate(fil: *mut Fil303) -> FatRc;
        fn f_unlink(path: *const c_char) -> FatRc;
        fn f_rename(old: *const c_char, new: *const c_char) -> FatRc;
        fn f_mkdir(path: *const c_char) -> FatRc;
        fn f_stat(path: *const c_char, fno: *mut FilInfo303) -> FatRc;
        fn f_opendir(dp: *mut Dir303, path: *const c_char) -> FatRc;
        fn f_closedir(dp: *mut Dir303) -> FatRc;
        fn f_readdir(dp: *mut Dir303, fno: *mut FilInfo303) -> FatRc;
        fn f_findfirst(
            dp: *mut Dir303,
            fno: *mut FilInfo303,
            path: *const c_char,
            pat: *const c_char,
        ) -> FatRc;
        fn f_findnext(dp: *mut Dir303, fno: *mut FilInfo303) -> FatRc;
        fn f_getfree(path: *const c_char, nclst: *mut u32, fatfs: *mut *mut FatFs303) -> FatRc;
    }

    #[cfg(not(target_os = "none"))]
    unsafe extern "C" {
        #[link_name = "f303_f_mount"]
        fn f_mount(fs: *mut FatFs303, path: *const c_char, opt: u8) -> FatRc;
        #[link_name = "f303_f_open"]
        fn f_open(fil: *mut Fil303, path: *const c_char, mode: u8) -> FatRc;
        #[link_name = "f303_f_close"]
        fn f_close(fil: *mut Fil303) -> FatRc;
        #[link_name = "f303_f_read"]
        fn f_read(fil: *mut Fil303, buff: *mut c_void, btr: u32, br: *mut u32) -> FatRc;
        #[link_name = "f303_f_write"]
        fn f_write(fil: *mut Fil303, buff: *const c_void, btw: u32, bw: *mut u32) -> FatRc;
        #[link_name = "f303_f_lseek"]
        fn f_lseek(fil: *mut Fil303, ofs: u64) -> FatRc;
        #[link_name = "f303_f_sync"]
        fn f_sync(fil: *mut Fil303) -> FatRc;
        #[link_name = "f303_f_truncate"]
        fn f_truncate(fil: *mut Fil303) -> FatRc;
        #[link_name = "f303_f_unlink"]
        fn f_unlink(path: *const c_char) -> FatRc;
        #[link_name = "f303_f_rename"]
        fn f_rename(old: *const c_char, new: *const c_char) -> FatRc;
        #[link_name = "f303_f_mkdir"]
        fn f_mkdir(path: *const c_char) -> FatRc;
        #[link_name = "f303_f_stat"]
        fn f_stat(path: *const c_char, fno: *mut FilInfo303) -> FatRc;
        #[link_name = "f303_f_opendir"]
        fn f_opendir(dp: *mut Dir303, path: *const c_char) -> FatRc;
        #[link_name = "f303_f_closedir"]
        fn f_closedir(dp: *mut Dir303) -> FatRc;
        #[link_name = "f303_f_readdir"]
        fn f_readdir(dp: *mut Dir303, fno: *mut FilInfo303) -> FatRc;
        #[link_name = "f303_f_findfirst"]
        fn f_findfirst(
            dp: *mut Dir303,
            fno: *mut FilInfo303,
            path: *const c_char,
            pat: *const c_char,
        ) -> FatRc;
        #[link_name = "f303_f_findnext"]
        fn f_findnext(dp: *mut Dir303, fno: *mut FilInfo303) -> FatRc;
        #[link_name = "f303_f_getfree"]
        fn f_getfree(path: *const c_char, nclst: *mut u32, fatfs: *mut *mut FatFs303) -> FatRc;
    }

    impl FatFsVariant for Variant303 {
        type FatFs = FatFs303;
        type Fil = Fil303;
        type Dir = Dir303;
        type FilInfo = FilInfo303;
        type FSize = u64;
        type Info = crate::fs::FileInfo<33, 13, u64>;

        fn zeroed_dir() -> Self::Dir {
            // SAFETY: `Dir303` is a C POD struct whose zero representation is valid.
            unsafe { core::mem::zeroed() }
        }
        fn zeroed_filinfo() -> Self::FilInfo {
            // SAFETY: `FilInfo303` is a C POD struct whose zero representation is valid.
            unsafe { core::mem::zeroed() }
        }
        fn set_dir_pat(dir: &mut Self::Dir, pat: *const c_char) {
            dir.pat = pat;
        }
        fn fil_size(fil: &Self::Fil) -> Self::FSize {
            fil.obj.objsize
        }
        fn fil_tell(fil: &Self::Fil) -> Self::FSize {
            fil.fptr
        }
        fn filinfo_has_entry(info: &Self::FilInfo) -> bool {
            info.fname[0] != 0
        }
        fn fill_filinfo(raw: &Self::FilInfo, dst: &mut Self::Info) {
            dst.fill_from(
                raw.fsize,
                raw.fdate,
                raw.ftime,
                raw.fattrib,
                c_bytes_until_nul(&raw.fname),
                c_bytes_until_nul(&raw.altname),
            );
        }
        fn hook_slot() -> &'static HookSlot {
            let _ = disk_initialize as extern "C" fn(u8) -> u8;
            let _ = disk_status as extern "C" fn(u8) -> u8;
            let _ = disk_read as unsafe extern "C" fn(u8, *mut u8, u32, u32) -> FatRc;
            let _ = disk_write as unsafe extern "C" fn(u8, *const u8, u32, u32) -> FatRc;
            let _ = disk_ioctl as unsafe extern "C" fn(u8, u8, *mut c_void) -> FatRc;
            let _ = get_fattime as extern "C" fn() -> u32;
            &HOOK_303
        }

        unsafe fn f_mount(fs: *mut Self::FatFs, path: *const c_char, opt: u8) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_mount(fs, path, opt) }
        }
        unsafe fn f_open(fil: *mut Self::Fil, path: *const c_char, mode: u8) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_open(fil, path, mode) }
        }
        unsafe fn f_close(fil: *mut Self::Fil) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_close(fil) }
        }
        unsafe fn f_read(fil: *mut Self::Fil, buff: *mut c_void, btr: u32, br: *mut u32) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_read(fil, buff, btr, br) }
        }
        unsafe fn f_write(
            fil: *mut Self::Fil,
            buff: *const c_void,
            btw: u32,
            bw: *mut u32,
        ) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_write(fil, buff, btw, bw) }
        }
        unsafe fn f_lseek(fil: *mut Self::Fil, ofs: Self::FSize) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_lseek(fil, ofs) }
        }
        unsafe fn f_sync(fil: *mut Self::Fil) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_sync(fil) }
        }
        unsafe fn f_truncate(fil: *mut Self::Fil) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_truncate(fil) }
        }
        unsafe fn f_unlink(path: *const c_char) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_unlink(path) }
        }
        unsafe fn f_rename(old: *const c_char, new: *const c_char) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_rename(old, new) }
        }
        unsafe fn f_mkdir(path: *const c_char) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_mkdir(path) }
        }
        unsafe fn f_stat(path: *const c_char, fno: *mut Self::FilInfo) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_stat(path, fno) }
        }
        unsafe fn f_opendir(dp: *mut Self::Dir, path: *const c_char) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_opendir(dp, path) }
        }
        unsafe fn f_closedir(dp: *mut Self::Dir) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_closedir(dp) }
        }
        unsafe fn f_readdir(dp: *mut Self::Dir, fno: *mut Self::FilInfo) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_readdir(dp, fno) }
        }
        unsafe fn f_findfirst(
            dp: *mut Self::Dir,
            fno: *mut Self::FilInfo,
            path: *const c_char,
            pat: *const c_char,
        ) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_findfirst(dp, fno, path, pat) }
        }
        unsafe fn f_findnext(dp: *mut Self::Dir, fno: *mut Self::FilInfo) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_findnext(dp, fno) }
        }
        unsafe fn f_getfree(
            path: *const c_char,
            nclst: *mut u32,
            fatfs: *mut *mut Self::FatFs,
        ) -> FatRc {
            // SAFETY: Forwarded to `FatFs/ff.c` C ABI symbol under caller contract.
            unsafe { f_getfree(path, nclst, fatfs) }
        }
    }
}

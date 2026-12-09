//! Safe RAII FatFs volume, file, and directory wrapper over [`StorageWorkspace`].

use core::ffi::c_char;
use core::marker::PhantomData;
use core::ptr::null_mut;
use vna_hal::workspace::StorageWorkspace;

use crate::error::{FatError, OpenMode};
use crate::hook::{DiskBackend, MountGuard};
use crate::sys::FatFsVariant;

const PATH_CAP: usize = 96;

/// Space for the NUL-terminated pattern during a scoped directory scan.
pub type DirectoryPattern = [u8; PATH_CAP];

const fn align_slack_worst<T>(base_align: usize) -> usize {
    core::mem::align_of::<T>().saturating_sub(base_align)
}

pub(crate) const fn worst_case_workspace_bytes<V: FatFsVariant>() -> usize {
    align_slack_worst::<V::FatFs>(1)
        + core::mem::size_of::<V::FatFs>()
        + align_slack_worst::<V::Fil>(1)
        + core::mem::size_of::<V::Fil>()
}

fn encode_c_path(bytes: &[u8], buf: &mut [c_char]) -> Result<(), FatError> {
    let Some(nul) = buf.get_mut(bytes.len()) else {
        return Err(FatError::InvalidName);
    };
    if bytes.contains(&0) {
        return Err(FatError::InvalidName);
    }
    *nul = 0;
    for (dst, &src) in buf.iter_mut().zip(bytes.iter()) {
        *dst = src as c_char;
    }
    Ok(())
}

fn copy_capped<const N: usize>(dst: &mut [u8; N], src: &[u8]) -> u8 {
    let mut len = 0u8;
    for (out, &byte) in dst.iter_mut().zip(src.iter()) {
        *out = byte;
        len += 1;
    }
    len
}

/// Metadata written by directory scans (`find_first`, `read_next`, `find_next`) and `stat`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileInfo<const NAME_CAP: usize, const ALT_CAP: usize, S> {
    pub size: S,
    pub date: u16,
    pub time: u16,
    pub attrib: u8,
    name_len: u8,
    name: [u8; NAME_CAP],
    alt_len: u8,
    altname: [u8; ALT_CAP],
}

impl<const NAME_CAP: usize, const ALT_CAP: usize, S: Default> Default
    for FileInfo<NAME_CAP, ALT_CAP, S>
{
    fn default() -> Self {
        Self {
            size: S::default(),
            date: 0,
            time: 0,
            attrib: 0,
            name_len: 0,
            name: [0; NAME_CAP],
            alt_len: 0,
            altname: [0; ALT_CAP],
        }
    }
}

impl<const NAME_CAP: usize, const ALT_CAP: usize> FileInfo<NAME_CAP, ALT_CAP, u32> {
    pub const fn empty() -> Self {
        Self {
            size: 0,
            date: 0,
            time: 0,
            attrib: 0,
            name_len: 0,
            name: [0; NAME_CAP],
            alt_len: 0,
            altname: [0; ALT_CAP],
        }
    }
}

impl<const NAME_CAP: usize, const ALT_CAP: usize> FileInfo<NAME_CAP, ALT_CAP, u64> {
    pub const fn empty() -> Self {
        Self {
            size: 0,
            date: 0,
            time: 0,
            attrib: 0,
            name_len: 0,
            name: [0; NAME_CAP],
            alt_len: 0,
            altname: [0; ALT_CAP],
        }
    }
}

impl<const NAME_CAP: usize, const ALT_CAP: usize, S> FileInfo<NAME_CAP, ALT_CAP, S> {
    pub(crate) fn fill_from(
        &mut self,
        size: S,
        date: u16,
        time: u16,
        attrib: u8,
        name: &[u8],
        altname: &[u8],
    ) {
        self.size = size;
        self.date = date;
        self.time = time;
        self.attrib = attrib;
        self.name_len = copy_capped(&mut self.name, name);
        self.alt_len = copy_capped(&mut self.altname, altname);
    }

    pub fn name_bytes(&self) -> &[u8] {
        self.name
            .get(..usize::from(self.name_len))
            .unwrap_or(&self.name)
    }

    pub fn name_str(&self) -> Option<&str> {
        core::str::from_utf8(self.name_bytes()).ok()
    }

    pub fn altname_bytes(&self) -> &[u8] {
        self.altname
            .get(..usize::from(self.alt_len))
            .unwrap_or(&self.altname)
    }
}

/// Active FAT/exFAT filesystem slots inside the second half of [`StorageWorkspace`].
///
/// # Single-Mount Invariant
/// FatFs keeps one global volume pointer `FatFs[0]` per compiled variant (`ff.c:465,3727`),
/// and `f_open`/`f_opendir` copy that pointer into `fp->obj.fs` (`ff.c:3442-3447,3886`)
/// where later I/O dereferences it (`validate()` at `ff.c:3658`). At most one `Volume` per
/// [`FatFsVariant`] may exist at a time, enforced by `MountGuard` acquired via
/// `V::hook_slot().try_acquire_mount()` before `f_mount` and released only after
/// `f_mount(NULL, "", 0)` clears `FatFs[0]`.
pub struct Volume<'m, V: FatFsVariant> {
    fs_ptr: *mut V::FatFs,
    fil_ptr: *mut V::Fil,
    mount_guard: Option<MountGuard>,
    _lifetime: PhantomData<&'m mut ()>,
}

/// Mounted FatFs volume leasing [`StorageWorkspace`].
///
/// Matches C firmware's per-operation mount lifecycle (`main.c:3059`, `ui.c:2159`): callers
/// mount for each file operation and unmount on drop so `SdCard::disk_status()` keeps its
/// initialized flag during a single operation and re-initializes on the next mount if a
/// card is removed or replaced.
///
/// The first workspace half remains directly accessible as [`Self::scratch`] while mounted.
/// Dropping this handle always unmounts the volume (`f_mount(NULL, "", 0)`).
pub struct MountedVolume<'m, const HALF: usize, V: FatFsVariant> {
    volume: Volume<'m, V>,
    pub scratch: &'m mut [u8; HALF],
}

impl<'m, const HALF: usize, V: FatFsVariant> MountedVolume<'m, HALF, V> {
    /// Place `FATFS` and `FIL` into the second half of `storage` and mount drive `""`
    /// (`f_mount(..., 1)`), re-running `disk_initialize` for this operation.
    pub fn mount(
        storage: &'m mut StorageWorkspace<'_, HALF>,
        disk: &mut dyn DiskBackend,
    ) -> Result<Self, FatError> {
        let (scratch, objects) = storage.parts();
        let volume = Volume::mount_objects(objects, disk)?;
        Ok(Self { volume, scratch })
    }

    /// Borrow the volume engine and first-half scratch buffer separately so a file can
    /// stay open while using [`Self::scratch`].
    pub fn split(&mut self) -> (&mut Volume<'m, V>, &mut [u8; HALF]) {
        (&mut self.volume, self.scratch)
    }

    /// Open `path` with `mode`, invoke `op` once with the live [`File`], and always close it
    /// afterwards (detaching the volume if `f_close` fails).
    pub fn with_file(
        &mut self,
        disk: &mut dyn DiskBackend,
        path: &[u8],
        mode: OpenMode,
        op: &mut dyn FnMut(&mut File<'_, '_, V>),
    ) -> Result<Result<(), FatError>, FatError> {
        self.volume.with_file(disk, path, mode, op)
    }

    pub fn unlink(&mut self, disk: &mut dyn DiskBackend, path: &[u8]) -> Result<(), FatError> {
        self.volume.unlink(disk, path)
    }

    pub fn rename(
        &mut self,
        disk: &mut dyn DiskBackend,
        old_path: &[u8],
        new_path: &[u8],
    ) -> Result<(), FatError> {
        self.volume.rename(disk, old_path, new_path)
    }

    pub fn mkdir(&mut self, disk: &mut dyn DiskBackend, path: &[u8]) -> Result<(), FatError> {
        self.volume.mkdir(disk, path)
    }

    pub fn stat(
        &mut self,
        disk: &mut dyn DiskBackend,
        path: &[u8],
        out: &mut V::Info,
    ) -> Result<(), FatError> {
        self.volume.stat(disk, path, out)
    }

    pub fn opendir<'v>(
        &'v mut self,
        disk: &mut dyn DiskBackend,
        path: &[u8],
    ) -> Result<Dir<'v, 'm, V>, FatError> {
        self.volume.opendir(disk, path)
    }

    pub fn find_first<'v>(
        &'v mut self,
        disk: &mut dyn DiskBackend,
        path: &[u8],
        pattern: &[u8],
        out: &mut V::Info,
    ) -> Result<(Dir<'v, 'm, V>, bool), FatError> {
        self.volume.find_first(disk, path, pattern, out)
    }

    pub fn free_clusters(&mut self, disk: &mut dyn DiskBackend) -> Result<u32, FatError> {
        self.volume.free_clusters(disk)
    }

    pub fn unmount(self) {}
}

impl<'m, V: FatFsVariant> Volume<'m, V> {
    /// Mount using the object half from [`StorageWorkspace::parts`]. The caller
    /// can borrow the scratch half before calling this method.
    pub fn mount_objects<const HALF: usize>(
        objects: &'m mut [u8; HALF],
        disk: &mut dyn DiskBackend,
    ) -> Result<Self, FatError> {
        Self::try_mount_objects(objects, disk).map_err(|(error, _)| error)
    }

    /// Return the unmounted workspace to the caller on failure. No FatFs
    /// object points into it once this method returns an error.
    pub fn try_mount_objects<const HALF: usize>(
        objects: &'m mut [u8; HALF],
        disk: &mut dyn DiskBackend,
    ) -> Result<Self, (FatError, &'m mut [u8; HALF])> {
        const {
            assert!(worst_case_workspace_bytes::<V>() <= HALF);
        }

        let mount_guard = match V::hook_slot().try_acquire_mount() {
            Ok(guard) => guard,
            Err(error) => return Err((error, objects)),
        };
        let base = objects.as_mut_ptr();
        let fs_off = base.align_offset(core::mem::align_of::<V::FatFs>());
        // SAFETY: The compile-time bound guarantees `fs_ptr` is aligned and inside `objects`.
        let fs_ptr = unsafe { base.add(fs_off).cast::<V::FatFs>() };
        // SAFETY: `fs_off + size_of::<FatFs>()` stays within `objects`.
        let after_fs = unsafe { base.add(fs_off + core::mem::size_of::<V::FatFs>()) };
        let fil_off = after_fs.align_offset(core::mem::align_of::<V::Fil>());
        // SAFETY: `fil_ptr` is aligned and stays within `objects` by the compile-time bound.
        let fil_ptr = unsafe { after_fs.add(fil_off).cast::<V::Fil>() };
        debug_assert!(
            fs_off + core::mem::size_of::<V::FatFs>() + fil_off + core::mem::size_of::<V::Fil>()
                <= HALF
        );

        // SAFETY: `fs_ptr` and `fil_ptr` are valid, aligned, non-overlapping slots within `objects`.
        unsafe {
            fs_ptr.write_bytes(0, 1);
            fil_ptr.write_bytes(0, 1);
        }

        let volume = Self {
            fs_ptr,
            fil_ptr,
            mount_guard: Some(mount_guard),
            _lifetime: PhantomData,
        };
        let root = [0 as c_char];
        let rc = {
            let _hook = V::hook_slot().enter(disk);
            // SAFETY: `fs_ptr` points to zeroed aligned `FATFS` owned for the lifetime `'m`.
            unsafe { V::f_mount(volume.fs_ptr, root.as_ptr(), 1) }
        };
        if let Err(error) = FatError::from_fresult(rc) {
            drop(volume);
            return Err((error, objects));
        }
        Ok(volume)
    }

    fn ensure_mounted(&self) -> Result<(), FatError> {
        if self.mount_guard.is_some() {
            Ok(())
        } else {
            Err(FatError::MountInvalidated)
        }
    }

    // The path is needed only during f_open. Return its 96 bytes to the thread
    // stack before the file callback reads a script, runs a sweep, or draws.
    #[inline(never)]
    fn open_file(
        &mut self,
        disk: &mut dyn DiskBackend,
        path: &[u8],
        mode: OpenMode,
    ) -> Result<(), FatError> {
        self.ensure_mounted()?;
        let mut c_path = [0 as c_char; PATH_CAP];
        encode_c_path(path, &mut c_path)?;
        let rc = {
            let _hook = V::hook_slot().enter(disk);
            // SAFETY: `fil_ptr` is aligned and exclusively borrowed; `c_path` is NUL-terminated.
            unsafe { V::f_open(self.fil_ptr, c_path.as_ptr(), mode.0) }
        };
        FatError::from_fresult(rc)
    }

    /// Open `path` with `mode`, invoke `op` once with the live [`File`], and always close it
    /// afterwards (even if `op` returns early or unwinds on host), detaching the volume on
    /// `f_close` error per `COMPAT` (`sd_close_file`).
    pub fn with_file(
        &mut self,
        disk: &mut dyn DiskBackend,
        path: &[u8],
        mode: OpenMode,
        op: &mut dyn FnMut(&mut File<'_, '_, V>),
    ) -> Result<Result<(), FatError>, FatError> {
        struct CloseGuard<'v, 'm, 'd, V: FatFsVariant> {
            volume: &'v mut Volume<'m, V>,
            disk: &'d mut dyn DiskBackend,
            open: bool,
        }
        impl<V: FatFsVariant> CloseGuard<'_, '_, '_, V> {
            fn close_inner(&mut self) -> crate::sys::FatRc {
                self.open = false;
                let rc = {
                    let _hook = V::hook_slot().enter(self.disk);
                    // SAFETY: `fil_ptr` holds an open `FIL`.
                    unsafe { V::f_close(self.volume.fil_ptr) }
                };
                if rc != 0 {
                    self.volume.detach_now();
                }
                rc
            }
        }
        impl<V: FatFsVariant> Drop for CloseGuard<'_, '_, '_, V> {
            fn drop(&mut self) {
                if self.open {
                    let _ = self.close_inner();
                }
            }
        }

        self.open_file(disk, path, mode)?;
        let fil_ptr = self.fil_ptr;
        let mut guard = CloseGuard {
            volume: self,
            disk,
            open: true,
        };
        let mut file = File {
            fil_ptr,
            disk: guard.disk,
            _vol: PhantomData,
        };
        op(&mut file);
        let rc = guard.close_inner();
        Ok(FatError::from_fresult(rc))
    }

    pub fn unlink(&mut self, disk: &mut dyn DiskBackend, path: &[u8]) -> Result<(), FatError> {
        self.ensure_mounted()?;
        let mut c_path = [0 as c_char; PATH_CAP];
        encode_c_path(path, &mut c_path)?;
        let rc = {
            let _hook = V::hook_slot().enter(disk);
            // SAFETY: `c_path` is NUL-terminated and disk hook is active.
            unsafe { V::f_unlink(c_path.as_ptr()) }
        };
        FatError::from_fresult(rc)
    }

    pub fn rename(
        &mut self,
        disk: &mut dyn DiskBackend,
        old_path: &[u8],
        new_path: &[u8],
    ) -> Result<(), FatError> {
        self.ensure_mounted()?;
        let mut c_old = [0 as c_char; PATH_CAP];
        encode_c_path(old_path, &mut c_old)?;
        let mut c_new = [0 as c_char; PATH_CAP];
        encode_c_path(new_path, &mut c_new)?;
        let rc = {
            let _hook = V::hook_slot().enter(disk);
            // SAFETY: Both paths are NUL-terminated C strings.
            unsafe { V::f_rename(c_old.as_ptr(), c_new.as_ptr()) }
        };
        FatError::from_fresult(rc)
    }

    pub fn mkdir(&mut self, disk: &mut dyn DiskBackend, path: &[u8]) -> Result<(), FatError> {
        self.ensure_mounted()?;
        let mut c_path = [0 as c_char; PATH_CAP];
        encode_c_path(path, &mut c_path)?;
        let rc = {
            let _hook = V::hook_slot().enter(disk);
            // SAFETY: `c_path` is NUL-terminated.
            unsafe { V::f_mkdir(c_path.as_ptr()) }
        };
        FatError::from_fresult(rc)
    }

    pub fn stat(
        &mut self,
        disk: &mut dyn DiskBackend,
        path: &[u8],
        out: &mut V::Info,
    ) -> Result<(), FatError> {
        self.ensure_mounted()?;
        let mut c_path = [0 as c_char; PATH_CAP];
        encode_c_path(path, &mut c_path)?;
        let mut fno = V::zeroed_filinfo();
        let rc = {
            let _hook = V::hook_slot().enter(disk);
            // SAFETY: `c_path` is NUL-terminated and `fno` is a valid aligned `FILINFO`.
            unsafe { V::f_stat(c_path.as_ptr(), &mut fno) }
        };
        FatError::from_fresult(rc)?;
        V::fill_filinfo(&fno, out);
        Ok(())
    }

    pub fn opendir<'v>(
        &'v mut self,
        disk: &mut dyn DiskBackend,
        path: &[u8],
    ) -> Result<Dir<'v, 'm, V>, FatError> {
        self.opendir_matching(disk, path, None)
    }

    pub fn opendir_matching<'v>(
        &'v mut self,
        disk: &mut dyn DiskBackend,
        path: &[u8],
        pattern: Option<&[u8]>,
    ) -> Result<Dir<'v, 'm, V>, FatError> {
        self.ensure_mounted()?;
        let mut c_path = [0 as c_char; PATH_CAP];
        encode_c_path(path, &mut c_path)?;
        let mut pat_buf = [0 as c_char; PATH_CAP];
        if let Some(pattern) = pattern {
            encode_c_path(pattern, &mut pat_buf)?;
        }
        let mut raw = V::zeroed_dir();
        let rc = {
            let _hook = V::hook_slot().enter(disk);
            // SAFETY: `raw` is a valid `DIR` and `c_path` is NUL-terminated.
            unsafe { V::f_opendir(&mut raw, c_path.as_ptr()) }
        };
        FatError::from_fresult(rc)?;
        Ok(Dir {
            raw,
            pat_buf,
            open: true,
            _vol: PhantomData,
        })
    }

    pub fn find_first<'v>(
        &'v mut self,
        disk: &mut dyn DiskBackend,
        path: &[u8],
        pattern: &[u8],
        out: &mut V::Info,
    ) -> Result<(Dir<'v, 'm, V>, bool), FatError> {
        self.ensure_mounted()?;
        let mut c_path = [0 as c_char; PATH_CAP];
        encode_c_path(path, &mut c_path)?;
        let mut c_pat = [0 as c_char; PATH_CAP];
        encode_c_path(pattern, &mut c_pat)?;
        let mut raw = V::zeroed_dir();
        let mut fno = V::zeroed_filinfo();
        let rc = {
            let _hook = V::hook_slot().enter(disk);
            // SAFETY: `raw`, `fno`, `c_path`, and `c_pat` live for this entire call;
            // `pat` is cleared immediately afterward so `raw` never stores a dangling pointer.
            unsafe { V::f_findfirst(&mut raw, &mut fno, c_path.as_ptr(), c_pat.as_ptr()) }
        };
        V::set_dir_pat(&mut raw, core::ptr::null());
        FatError::from_fresult(rc)?;
        let found = V::filinfo_has_entry(&fno);
        if found {
            V::fill_filinfo(&fno, out);
        }
        Ok((
            Dir {
                raw,
                pat_buf: c_pat,
                open: true,
                _vol: PhantomData,
            },
            found,
        ))
    }

    pub fn free_clusters(&mut self, disk: &mut dyn DiskBackend) -> Result<u32, FatError> {
        self.ensure_mounted()?;
        let root = [0 as c_char];
        let mut nclst = 0u32;
        let mut out_fs: *mut V::FatFs = null_mut();
        let rc = {
            let _hook = V::hook_slot().enter(disk);
            // SAFETY: `root` is NUL-terminated and out pointers are valid stack locals.
            unsafe { V::f_getfree(root.as_ptr(), &mut nclst, &mut out_fs) }
        };
        FatError::from_fresult(rc)?;
        Ok(nclst)
    }

    /// Stream root entries in FatFs order, using the caller's pattern buffer
    /// until the directory closes. A false visit ends the scan.
    pub fn walk_root(
        &mut self,
        disk: &mut dyn DiskBackend,
        pattern: Option<&[u8]>,
        buffer: &mut DirectoryPattern,
        info: &mut V::Info,
        visit: &mut dyn FnMut(&V::Info) -> bool,
    ) -> Result<(), FatError> {
        self.scan_root(disk, pattern, buffer, info, visit)?
    }

    /// Open errors are separate from errors reading or closing an open directory.
    /// The embedded browser keeps the entries already read on the latter errors.
    pub fn scan_root(
        &mut self,
        disk: &mut dyn DiskBackend,
        pattern: Option<&[u8]>,
        buffer: &mut DirectoryPattern,
        info: &mut V::Info,
        visit: &mut dyn FnMut(&V::Info) -> bool,
    ) -> Result<Result<(), FatError>, FatError> {
        self.ensure_mounted()?;
        // SAFETY: c_char and u8 are one-byte, alignment-one types with all
        // bit patterns valid. The scan borrows the buffer exclusively.
        let pat_buf = unsafe { &mut *core::ptr::from_mut(buffer).cast::<[c_char; PATH_CAP]>() };
        if let Some(pattern) = pattern {
            encode_c_path(pattern, pat_buf)?;
        }
        let mut dir = Dir::<V, _> {
            raw: V::zeroed_dir(),
            pat_buf,
            open: false,
            _vol: PhantomData,
        };
        {
            let _hook = V::hook_slot().enter(disk);
            // SAFETY: the directory is aligned and writable and the root path is NUL-terminated.
            FatError::from_fresult(unsafe { V::f_opendir(&mut dir.raw, c"".as_ptr()) })?;
        }
        dir.open = true;
        let scan = loop {
            match dir.next_entry(disk, info, pattern.is_some()) {
                Ok(true) if visit(info) => continue,
                end => break end.map(|_| ()),
            }
        };
        Ok(scan.and(dir.close_inner(disk)))
    }

    fn detach_now(&mut self) {
        if self.mount_guard.is_some() {
            let root = [0 as c_char];
            // SAFETY: `f_mount(NULL, "", 0)` clears `FatFs[0]` without performing disk I/O.
            let _ = unsafe { V::f_mount(null_mut(), root.as_ptr(), 0) };
            // Clear `FatFs[0]` before releasing the slot guard so a subsequent mount cannot race.
            self.mount_guard = None;
        }
    }
}

impl<V: FatFsVariant> Drop for Volume<'_, V> {
    fn drop(&mut self) {
        self.detach_now();
    }
}

/// Borrowed open file occupying the `FIL` slot inside [`Volume::with_file`].
pub struct File<'v, 'd, V: FatFsVariant> {
    fil_ptr: *mut V::Fil,
    disk: &'d mut dyn DiskBackend,
    _vol: PhantomData<&'v mut ()>,
}

impl<V: FatFsVariant> File<'_, '_, V> {
    pub fn read(&mut self, dst: &mut [u8]) -> Result<usize, FatError> {
        let Ok(btr) = u32::try_from(dst.len()) else {
            return Err(FatError::InvalidParameter);
        };
        let mut br = 0u32;
        let rc = {
            let _hook = V::hook_slot().enter(self.disk);
            // SAFETY: `fil_ptr` is initialized by `f_open` and `dst` is writable for `btr` bytes.
            unsafe { V::f_read(self.fil_ptr, dst.as_mut_ptr().cast(), btr, &mut br) }
        };
        FatError::from_fresult(rc)?;
        Ok(br as usize)
    }

    pub fn write(&mut self, src: &[u8]) -> Result<usize, FatError> {
        let Ok(btw) = u32::try_from(src.len()) else {
            return Err(FatError::InvalidParameter);
        };
        let mut bw = 0u32;
        let rc = {
            let _hook = V::hook_slot().enter(self.disk);
            // SAFETY: `fil_ptr` is initialized by `f_open` and `src` is readable for `btw` bytes.
            unsafe { V::f_write(self.fil_ptr, src.as_ptr().cast(), btw, &mut bw) }
        };
        FatError::from_fresult(rc)?;
        Ok(bw as usize)
    }

    pub fn seek(&mut self, offset: V::FSize) -> Result<(), FatError> {
        let rc = {
            let _hook = V::hook_slot().enter(self.disk);
            // SAFETY: `fil_ptr` holds an open `FIL`.
            unsafe { V::f_lseek(self.fil_ptr, offset) }
        };
        FatError::from_fresult(rc)
    }

    pub fn sync(&mut self) -> Result<(), FatError> {
        let rc = {
            let _hook = V::hook_slot().enter(self.disk);
            // SAFETY: `fil_ptr` holds an open `FIL`.
            unsafe { V::f_sync(self.fil_ptr) }
        };
        FatError::from_fresult(rc)
    }

    pub fn truncate(&mut self) -> Result<(), FatError> {
        let rc = {
            let _hook = V::hook_slot().enter(self.disk);
            // SAFETY: `fil_ptr` holds an open `FIL`.
            unsafe { V::f_truncate(self.fil_ptr) }
        };
        FatError::from_fresult(rc)
    }

    pub fn size(&self) -> V::FSize {
        // SAFETY: `fil_ptr` points to the live `FIL` owned exclusively by `self`.
        V::fil_size(unsafe { &*self.fil_ptr })
    }

    pub fn tell(&self) -> V::FSize {
        // SAFETY: `fil_ptr` points to the live `FIL` owned exclusively by `self`.
        V::fil_tell(unsafe { &*self.fil_ptr })
    }
}

/// Open directory stream bound to a mounted volume.
pub struct Dir<'v, 'm, V: FatFsVariant, P = [c_char; PATH_CAP]> {
    raw: V::Dir,
    pat_buf: P,
    open: bool,
    _vol: PhantomData<&'v mut Volume<'m, V>>,
}

impl<V: FatFsVariant, P: AsRef<[c_char]>> Dir<'_, '_, V, P> {
    pub fn read_next(
        &mut self,
        disk: &mut dyn DiskBackend,
        out: &mut V::Info,
    ) -> Result<bool, FatError> {
        self.next_entry(disk, out, false)
    }

    pub fn find_next(
        &mut self,
        disk: &mut dyn DiskBackend,
        out: &mut V::Info,
    ) -> Result<bool, FatError> {
        self.next_entry(disk, out, true)
    }

    #[inline(never)]
    pub fn next_entry(
        &mut self,
        disk: &mut dyn DiskBackend,
        out: &mut V::Info,
        matching: bool,
    ) -> Result<bool, FatError> {
        let mut fno = V::zeroed_filinfo();
        let next = if matching {
            V::set_dir_pat(&mut self.raw, self.pat_buf.as_ref().as_ptr());
            V::f_findnext
        } else {
            V::f_readdir
        };
        let rc = {
            let _hook = V::hook_slot().enter(disk);
            // SAFETY: `self.raw` is open, and a matching scan's pattern stays
            // valid in `self.pat_buf` for the duration of this call.
            unsafe { next(&mut self.raw, &mut fno) }
        };
        V::set_dir_pat(&mut self.raw, core::ptr::null());
        FatError::from_fresult(rc)?;
        let found = V::filinfo_has_entry(&fno);
        if found {
            V::fill_filinfo(&fno, out);
        }
        Ok(found)
    }

    pub fn close(mut self, disk: &mut dyn DiskBackend) -> Result<(), FatError> {
        self.close_inner(disk)
    }

    fn close_inner(&mut self, disk: &mut dyn DiskBackend) -> Result<(), FatError> {
        self.open = false;
        let rc = {
            let _hook = V::hook_slot().enter(disk);
            // SAFETY: `self.raw` holds an open `DIR`.
            unsafe { V::f_closedir(&mut self.raw) }
        };
        FatError::from_fresult(rc)
    }
}

impl<V: FatFsVariant, P> Drop for Dir<'_, '_, V, P> {
    fn drop(&mut self) {
        if self.open {
            self.open = false;
            // SAFETY: Best-effort invalidate without active disk I/O; safe with `FF_FS_LOCK == 0`.
            let _ = unsafe { V::f_closedir(&mut self.raw) };
        }
    }
}

#[cfg(test)]
mod boundary_tests {
    use super::*;

    #[test]
    fn n3_encode_c_path_and_copy_capped_exact_boundaries() {
        let mut cbuf = [0 as c_char; PATH_CAP];
        let p95 = [b'X'; PATH_CAP - 1];
        assert_eq!(encode_c_path(&p95, &mut cbuf), Ok(()));
        assert_eq!(cbuf[94], b'X' as c_char);
        assert_eq!(cbuf[95], 0);

        let p96 = [b'Y'; PATH_CAP];
        assert_eq!(encode_c_path(&p96, &mut cbuf), Err(FatError::InvalidName));

        let mut lfn33 = [0u8; 33];
        let src32 = *b"012345678901234567890123456789AB";
        assert_eq!(copy_capped(&mut lfn33, &src32), 32);
        assert_eq!(&lfn33[..32], &src32);
        assert_eq!(lfn33[31], b'B');

        let mut lfn32 = [0u8; 32];
        assert_eq!(copy_capped(&mut lfn32, &src32), 32);
        assert_eq!(lfn32[31], b'B');
        let src33 = *b"012345678901234567890123456789ABC";
        assert_eq!(copy_capped(&mut lfn32, &src33), 32);
        assert_eq!(lfn32[31], b'B');

        let mut sfn13 = [0u8; 13];
        let src12 = *b"ABCDEFGH.XYZ";
        assert_eq!(copy_capped(&mut sfn13, &src12), 12);
        assert_eq!(sfn13[11], b'Z');
        let mut sfn12 = [0u8; 12];
        let src13 = *b"ABCDEFGH.XYZW";
        assert_eq!(copy_capped(&mut sfn12, &src13), 12);
        assert_eq!(sfn12[11], b'Z');
    }
}

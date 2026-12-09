//! Rust ownership boundary for the retained C FatFs implementation.

#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(not(target_os = "none"))]
extern crate std;

mod bindings;
mod error;
mod fs;
mod hook;
mod sys;

pub use error::{FatError, OpenMode, attr, pack_fattime};
pub use fs::DirectoryPattern;
pub use hook::{DiskBackend, SdDisk};

#[cfg(target_os = "none")]
#[doc(hidden)]
pub mod abi {
    pub use crate::sys::arm_layout_table;
}

#[cfg(any(fatfs_target = "f072", fatfs_target = "host"))]
pub mod f072 {
    //! FatFs configured for NanoVNA-H (`ffconf_072.h`: FAT12/16/32, 8.3 names).

    pub use crate::error::{FatError, OpenMode, attr, pack_fattime};
    pub use crate::hook::{DiskBackend, SdDisk};

    use crate::bindings::v072::Variant072;

    pub type Volume<'m> = crate::fs::Volume<'m, Variant072>;
    pub type MountedVolume<'m, const HALF: usize> = crate::fs::MountedVolume<'m, HALF, Variant072>;
    pub type File<'v, 'd> = crate::fs::File<'v, 'd, Variant072>;
    pub type Dir<'v, 'm> = crate::fs::Dir<'v, 'm, Variant072>;
    pub type FileInfo = crate::fs::FileInfo<13, 0, u32>;
    pub type RawFatFs = crate::sys::FatFs072;
    pub type RawFil = crate::sys::Fil072;
    pub type RawDir = crate::sys::Dir072;
    pub type RawFilInfo = crate::sys::FilInfo072;

    pub const WORKSPACE_REQUIRED_BYTES: usize =
        crate::fs::worst_case_workspace_bytes::<Variant072>();

    const _: () = {
        assert!(WORKSPACE_REQUIRED_BYTES <= vna_hal::board::H.workspace_bytes / 2);
    };

    #[cfg(not(target_os = "none"))]
    pub mod unmounted_hooks {
        //! Direct hook entry points for testing not-ready behavior when no context is active.
        pub use crate::bindings::v072::{
            disk_initialize, disk_ioctl, disk_read, disk_status, disk_write, get_fattime,
        };
    }
}

#[cfg(any(fatfs_target = "f303", fatfs_target = "host"))]
pub mod f303 {
    //! FatFs configured for NanoVNA-H4 (`ffconf_303.h`: FAT12/16/32/exFAT + static LFN).

    pub use crate::error::{FatError, OpenMode, attr, pack_fattime};
    pub use crate::hook::{DiskBackend, SdDisk};

    use crate::bindings::v303::Variant303;

    pub type Volume<'m> = crate::fs::Volume<'m, Variant303>;
    pub type MountedVolume<'m, const HALF: usize> = crate::fs::MountedVolume<'m, HALF, Variant303>;
    pub type File<'v, 'd> = crate::fs::File<'v, 'd, Variant303>;
    pub type Dir<'v, 'm> = crate::fs::Dir<'v, 'm, Variant303>;
    pub type FileInfo = crate::fs::FileInfo<33, 13, u64>;
    pub type RawFatFs = crate::sys::FatFs303;
    pub type RawFil = crate::sys::Fil303;
    pub type RawDir = crate::sys::Dir303;
    pub type RawFilInfo = crate::sys::FilInfo303;

    pub const WORKSPACE_REQUIRED_BYTES: usize =
        crate::fs::worst_case_workspace_bytes::<Variant303>();

    const _: () = {
        assert!(WORKSPACE_REQUIRED_BYTES <= vna_hal::board::H4.workspace_bytes / 2);
    };

    #[cfg(not(target_os = "none"))]
    pub mod unmounted_hooks {
        //! Direct hook entry points for testing not-ready behavior when no context is active.
        pub use crate::bindings::v303::{
            disk_initialize, disk_ioctl, disk_read, disk_status, disk_write, get_fattime,
        };
    }
}

#[cfg(any(fatfs_target = "f072", fatfs_target = "host"))]
pub use f072::{Dir, File, FileInfo, MountedVolume, Volume};

#[cfg(fatfs_target = "f303")]
pub use f303::{Dir, File, FileInfo, MountedVolume, Volume};

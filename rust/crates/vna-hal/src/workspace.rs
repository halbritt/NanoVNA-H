//! The two 2 KiB halves occupy the same 4 KiB that C calls spi_buffer.
use crate::board::{H, H4};

pub type HWorkspace = Workspace<{ H.workspace_bytes / 2 }>;
pub type H4Workspace = Workspace<{ H4.workspace_bytes / 2 }>;

#[repr(align(4))]
pub struct Workspace<const HALF: usize>([[u8; HALF]; 2]);

impl<const HALF: usize> Workspace<HALF> {
    pub const fn new() -> Self {
        const {
            assert!(HALF > 0 && HALF.is_multiple_of(4));
        }
        Self([[0; HALF]; 2])
    }

    /// A display transfer borrows the cells for its entire lifetime.
    pub fn display(&mut self) -> &mut [u8] {
        self.0.as_flattened_mut()
    }

    /// The display can keep one cell in flight while rendering the other.
    pub fn cells(&mut self) -> (&mut [u8; HALF], &mut [u8; HALF]) {
        let [first, second] = &mut self.0;
        (first, second)
    }

    /// A mounted FatFs wrapper holds this lease through file operations and modal waits.
    ///
    /// ```compile_fail
    /// use vna_hal::workspace::HWorkspace;
    /// let mut workspace = HWorkspace::new();
    /// let mut file = workspace.storage();
    /// let _cells = workspace.display();
    /// file.parts().0.fill(0);
    /// ```
    ///
    /// ```
    /// use vna_hal::workspace::HWorkspace;
    /// let mut workspace = HWorkspace::new();
    /// let mut file = workspace.storage();
    /// file.parts().0.fill(0);
    /// let _cells = file.release().display();
    /// ```
    pub fn storage(&mut self) -> StorageWorkspace<'_, HALF> {
        StorageWorkspace(self)
    }
}

impl<const HALF: usize> Default for Workspace<HALF> {
    fn default() -> Self {
        Self::new()
    }
}

/// Only the first half is available to file I/O or modal drawing while mounted.
/// The second half holds the aligned FATFS and FIL. Both halves are word aligned.
pub struct StorageWorkspace<'a, const HALF: usize>(&'a mut Workspace<HALF>);

impl<'a, const HALF: usize> StorageWorkspace<'a, HALF> {
    pub fn parts(&mut self) -> (&mut [u8; HALF], &mut [u8; HALF]) {
        let [scratch, objects] = &mut self.0.0;
        (scratch, objects)
    }

    pub fn release(self) -> &'a mut Workspace<HALF> {
        self.0
    }
}

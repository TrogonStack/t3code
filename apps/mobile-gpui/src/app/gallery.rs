use gpui::Window;
use std::path::Path;

#[derive(Clone)]
pub(super) struct Gallery {
    #[cfg(target_os = "ios")]
    id: u64,
}

#[cfg(target_os = "ios")]
unsafe extern "C" {
    fn t3_gallery_open(
        host: *mut std::ffi::c_void,
        names: *const u8,
        len: usize,
        index: usize,
    ) -> u64;
    fn t3_gallery_active(id: u64) -> bool;
    fn t3_gallery_provide(id: u64, index: usize, path: *const std::ffi::c_char);
}

pub(super) fn open(window: &Window, names: &[String], index: usize) -> Option<Gallery> {
    if index >= names.len() {
        return None;
    }
    #[cfg(target_os = "ios")]
    {
        let host = super::glass::native::host(window)?;
        let names = serde_json::to_vec(names).ok()?;
        let id = unsafe { t3_gallery_open(host, names.as_ptr(), names.len(), index) };
        (id != 0).then_some(Gallery { id })
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = window;
        None
    }
}

impl Gallery {
    pub(super) fn active(&self) -> bool {
        #[cfg(target_os = "ios")]
        return unsafe { t3_gallery_active(self.id) };
        #[cfg(not(target_os = "ios"))]
        false
    }

    pub(super) fn provide(&self, index: usize, path: Option<&Path>) {
        #[cfg(target_os = "ios")]
        {
            use std::{ffi::CString, os::unix::ffi::OsStrExt};
            let path = path.and_then(|p| CString::new(p.as_os_str().as_bytes()).ok());
            let ptr = path.as_ref().map_or(std::ptr::null(), |p| p.as_ptr());
            // UIKit takes its own hard link before the download's temporary owner drops.
            unsafe { t3_gallery_provide(self.id, index, ptr) };
        }
        #[cfg(not(target_os = "ios"))]
        let _ = (index, path);
    }
}

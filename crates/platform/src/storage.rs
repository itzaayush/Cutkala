//! Free space of the disk a file goes to.

use std::path::Path;

/// Bytes this user can still write to the disk that holds the folder `folder`, if the system says.
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
pub fn free_space(folder: &Path) -> Option<u64> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::core::HSTRING;
    let mut free = 0u64;
    // SAFETY: the string is NUL-terminated and outlives the call, and `free` is a live u64.
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(folder.as_os_str()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// Bytes this user can still write to the disk that holds the folder `folder`, if the system says.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub fn free_space(folder: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `path` is NUL-terminated, and `info` has room for the one struct the call fills in.
    let status = unsafe { libc::statfs(path.as_ptr(), info.as_mut_ptr()) };
    if status != 0 {
        return None;
    }
    // SAFETY: every field of `statfs` is plain data, zeroed above and filled in by the call.
    let info = unsafe { info.assume_init() };
    Some(info.f_bavail.saturating_mul(u64::from(info.f_bsize)))
}

/// Bytes this user can still write to the disk that holds the folder `folder`, if the system says.
#[cfg(target_os = "android")]
#[allow(unsafe_code)]
pub fn free_space(folder: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: `path` is NUL-terminated, and `info` has room for the one struct the call fills in.
    if unsafe { libc::statvfs(path.as_ptr(), info.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: every field of `statvfs` is plain data, zeroed above and filled in by the call.
    let info = unsafe { info.assume_init() };
    Some((info.f_bavail as u64).saturating_mul(info.f_frsize as u64))
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "android")))]
pub fn free_space(_: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn the_system_reports_the_free_space_of_a_folder_only() {
        let free = super::free_space(&std::env::temp_dir()).expect("the free space");
        assert!((1..1 << 50).contains(&free), "{free} bytes");
        assert_eq!(super::free_space(std::path::Path::new("/no/such/folder/here")), None);
    }
}

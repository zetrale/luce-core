use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};

pub fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

pub fn matches_field(path: &Path, field: &str, expected: &str) -> bool {
    let file = wide(path);
    // Windows reads the version resource without starting the downloaded EXE.
    let size = unsafe { GetFileVersionInfoSizeW(file.as_ptr(), std::ptr::null_mut()) };
    if size == 0 || size > 1024 * 1024 {
        return false;
    }
    let mut data = vec![0u32; (size as usize).div_ceil(4)];
    let block = data.as_mut_ptr().cast();
    if unsafe { GetFileVersionInfoW(file.as_ptr(), 0, size, block) } == 0 {
        return false;
    }
    let key = wide(Path::new(field));
    let mut value = std::ptr::null_mut();
    let mut len = 0;
    if unsafe { VerQueryValueW(block, key.as_ptr(), &mut value, &mut len) } == 0
        || value.is_null()
        || len == 0
        || len > 100
    {
        return false;
    }
    // VerQueryValueW returns a UTF-16 string inside the live version block.
    let text = unsafe { std::slice::from_raw_parts(value.cast::<u16>(), len as usize) };
    String::from_utf16_lossy(text).trim_end_matches('\0') == expected
}

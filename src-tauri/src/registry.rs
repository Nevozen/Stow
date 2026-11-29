//! Minimal current-user registry access shared by Windows integrations.

use std::os::windows::ffi::OsStrExt;

use windows_sys::Win32::System::Registry::{
    HKEY, KEY_SET_VALUE, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};

pub type RegistryResult<T> = std::result::Result<T, u32>;

pub fn wide(text: &str) -> Vec<u16> {
    std::ffi::OsStr::new(text)
        .encode_wide()
        .chain(Some(0))
        .collect()
}

pub fn read_value(root: HKEY, key: &str, name: Option<&str>, view: u32) -> Option<String> {
    let key = wide(key);
    let name = name.map(wide);
    let name = name.as_ref().map_or(std::ptr::null(), |name| name.as_ptr());
    let mut buffer = vec![0u16; 1024];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: all strings are NUL-terminated and `buffer` holds `size` bytes.
    let status = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            name,
            RRF_RT_REG_SZ | view,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }
    let length = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(
        &buffer[..length.min(buffer.len())],
    ))
}

pub fn read_default(root: HKEY, key: &str, view: u32) -> Option<String> {
    read_value(root, key, None, view)
}

pub fn write_value(root: HKEY, key: &str, name: Option<&str>, value: &str) -> RegistryResult<()> {
    let key = wide(key);
    let name = name.map(wide);
    let name = name.as_ref().map_or(std::ptr::null(), |name| name.as_ptr());
    let value = wide(value);
    let mut handle: HKEY = std::ptr::null_mut();
    // SAFETY: all strings are NUL-terminated and outlive the calls; the key
    // handle is closed before returning.
    unsafe {
        let status = RegCreateKeyExW(
            root,
            key.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            std::ptr::null(),
            &mut handle,
            std::ptr::null_mut(),
        );
        if status != 0 {
            return Err(status);
        }
        let status = RegSetValueExW(
            handle,
            name,
            0,
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        );
        RegCloseKey(handle);
        if status != 0 {
            return Err(status);
        }
    }
    Ok(())
}

pub fn write_default(root: HKEY, key: &str, value: &str) -> RegistryResult<()> {
    write_value(root, key, None, value)
}

pub fn delete_value(root: HKEY, key: &str, name: &str) -> RegistryResult<()> {
    let key = wide(key);
    let name = wide(name);
    let mut handle: HKEY = std::ptr::null_mut();
    // SAFETY: all strings are NUL-terminated and outlive the calls; the key
    // handle is closed before returning.
    unsafe {
        let status = RegOpenKeyExW(root, key.as_ptr(), 0, KEY_SET_VALUE, &mut handle);
        if status != 0 {
            // A missing key is already in the requested state.
            return Ok(());
        }
        let status = RegDeleteValueW(handle, name.as_ptr());
        RegCloseKey(handle);
        // ERROR_FILE_NOT_FOUND: deleting an absent value is not a failure here.
        if status != 0 && status != 2 {
            return Err(status);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) struct Subtree(pub String);

#[cfg(test)]
impl Drop for Subtree {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Registry::{
            HKEY_CURRENT_USER, RegDeleteKeyW, RegDeleteTreeW,
        };
        let key = wide(self.0.trim_end_matches('\\'));
        let parent = wide(r"Software\StowTests");
        // SAFETY: deletes only this test's own throwaway subtree, then the
        // shared parent if no other test still uses it.
        unsafe {
            RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr());
            RegDeleteKeyW(HKEY_CURRENT_USER, parent.as_ptr());
        }
    }
}

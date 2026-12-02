//! Secrets on disk (Roblox sign-ins, API keys, the GitHub token), sealed
//! with Windows' DPAPI for the signed-in Windows user: another user, or the
//! file copied to another computer, can't read them.

use std::path::Path;

#[cfg(windows)]
mod dpapi {
    use std::ffi::c_void;

    #[repr(C)]
    struct Blob {
        len: u32,
        data: *mut u8,
    }

    const UI_FORBIDDEN: u32 = 0x1;

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            data_in: *const Blob,
            description: *const u16,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            data_out: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            data_in: *const Blob,
            description: *mut *mut u16,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            data_out: *mut Blob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }

    const ENTROPY: &[u8] = b"RobloxExplorer accounts";

    fn run(data: &[u8], seal: bool) -> Option<Vec<u8>> {
        let input = Blob {
            len: data.len() as u32,
            data: data.as_ptr() as *mut u8,
        };
        let entropy = Blob {
            len: ENTROPY.len() as u32,
            data: ENTROPY.as_ptr() as *mut u8,
        };
        let mut output = Blob {
            len: 0,
            data: std::ptr::null_mut(),
        };
        // SAFETY: the blobs point at live buffers for the call; the output
        // buffer is LocalAlloc'd by Windows and freed below.
        unsafe {
            let ok = if seal {
                CryptProtectData(
                    &input,
                    std::ptr::null(),
                    &entropy,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    UI_FORBIDDEN,
                    &mut output,
                )
            } else {
                CryptUnprotectData(
                    &input,
                    std::ptr::null_mut(),
                    &entropy,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    UI_FORBIDDEN,
                    &mut output,
                )
            };
            if ok == 0 || output.data.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(output.data, output.len as usize).to_vec();
            LocalFree(output.data as *mut c_void);
            Some(bytes)
        }
    }

    pub fn seal(data: &[u8]) -> Option<Vec<u8>> {
        run(data, true)
    }

    pub fn open(data: &[u8]) -> Option<Vec<u8>> {
        run(data, false)
    }
}

#[cfg(not(windows))]
mod dpapi {
    // A development build elsewhere: no DPAPI, a marked plain copy.
    pub fn seal(data: &[u8]) -> Option<Vec<u8>> {
        let mut out = b"PLAIN:".to_vec();
        out.extend_from_slice(data);
        Some(out)
    }

    pub fn open(data: &[u8]) -> Option<Vec<u8>> {
        data.strip_prefix(b"PLAIN:").map(<[u8]>::to_vec)
    }
}

pub fn load(path: &Path) -> Option<String> {
    let sealed = std::fs::read(path).ok()?;
    String::from_utf8(dpapi::open(&sealed)?).ok()
}

pub fn save(path: &Path, text: &str) -> bool {
    let Some(sealed) = dpapi::seal(text.as_bytes()) else {
        return false;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, sealed).is_ok() && std::fs::rename(&temp, path).is_ok()
}

pub fn clear(path: &Path) {
    let _ = std::fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    #[test]
    fn round_trips() {
        let dir = std::env::temp_dir().join(format!("vault-test-{}", std::process::id()));
        let file = dir.join("secret.bin");
        assert!(super::save(&file, "сек рет"));
        assert_eq!(super::load(&file).as_deref(), Some("сек рет"));
        super::clear(&file);
        assert_eq!(super::load(&file), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}

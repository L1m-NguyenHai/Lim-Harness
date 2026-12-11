//! Plugin secrets. On Windows they live in Credential Manager under
//! `OpenHarness/Plugins/<id>/<key>`; tests use the in-memory store.
//! The Credential Manager code is moved from the old `connectors.rs`.

use std::{collections::HashMap, sync::Mutex};

pub trait SecretStore: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<String>, String>;
    fn set(&self, name: &str, value: &str) -> Result<(), String>;
    fn delete(&self, name: &str) -> Result<(), String>;
    /// Names that start with `prefix`.
    fn list(&self, prefix: &str) -> Result<Vec<String>, String>;
}

pub fn name(plugin: &str, key: &str) -> String {
    format!("OpenHarness/Plugins/{plugin}/{key}")
}

pub fn prefix(plugin: &str) -> String {
    format!("OpenHarness/Plugins/{plugin}/")
}

#[derive(Default)]
pub struct MemorySecrets(Mutex<HashMap<String, String>>);

impl SecretStore for MemorySecrets {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(name).cloned())
    }
    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(name.into(), value.into());
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
    fn list(&self, prefix: &str) -> Result<Vec<String>, String> {
        Ok(self.0.lock().unwrap().keys().filter(|k| k.starts_with(prefix)).cloned().collect())
    }
}

pub struct SystemSecrets;

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::{Foundation::ERROR_NOT_FOUND, Security::Credentials::*};

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn error(e: std::io::Error) -> String {
        format!("Windows Credential Manager: {e}")
    }

    fn not_found(e: &std::io::Error) -> bool {
        e.raw_os_error() == Some(ERROR_NOT_FOUND as i32)
    }

    impl super::SecretStore for super::SystemSecrets {
        fn get(&self, name: &str) -> Result<Option<String>, String> {
            let target = wide(name);
            let mut value = std::ptr::null_mut();
            if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut value) } == 0 {
                let last = std::io::Error::last_os_error();
                return if not_found(&last) { Ok(None) } else { Err(error(last)) };
            }
            unsafe {
                let entry = &*value;
                let payload =
                    std::slice::from_raw_parts(entry.CredentialBlob, entry.CredentialBlobSize as usize);
                let text = String::from_utf8(payload.to_vec())
                    .map_err(|_| "Bí mật đã lưu không hợp lệ. Hãy nhập lại.".to_string());
                CredFree(value.cast());
                text.map(Some)
            }
        }

        fn set(&self, name: &str, value: &str) -> Result<(), String> {
            let mut target = wide(name);
            let mut blob = value.as_bytes().to_vec();
            if blob.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
                return Err("Bí mật vượt kích thước cho phép của Windows.".into());
            }
            let credential = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: target.as_mut_ptr(),
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                ..Default::default()
            };
            let ok = unsafe { CredWriteW(&credential, 0) };
            let last = std::io::Error::last_os_error();
            blob.fill(0);
            if ok == 0 {
                return Err(error(last));
            }
            Ok(())
        }

        fn delete(&self, name: &str) -> Result<(), String> {
            let target = wide(name);
            if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
                let last = std::io::Error::last_os_error();
                if !not_found(&last) {
                    return Err(error(last));
                }
            }
            Ok(())
        }

        fn list(&self, prefix: &str) -> Result<Vec<String>, String> {
            let filter = wide(&format!("{prefix}*"));
            let mut count = 0u32;
            let mut items: *mut *mut CREDENTIALW = std::ptr::null_mut();
            if unsafe { CredEnumerateW(filter.as_ptr(), 0, &mut count, &mut items) } == 0 {
                let last = std::io::Error::last_os_error();
                return if not_found(&last) { Ok(Vec::new()) } else { Err(error(last)) };
            }
            let mut names = Vec::new();
            unsafe {
                for index in 0..count as usize {
                    let entry = &**items.add(index);
                    let mut len = 0;
                    while *entry.TargetName.add(len) != 0 {
                        len += 1;
                    }
                    let name = String::from_utf16_lossy(std::slice::from_raw_parts(entry.TargetName, len));
                    if name.starts_with(prefix) {
                        names.push(name);
                    }
                }
                CredFree(items.cast());
            }
            Ok(names)
        }
    }
}

#[cfg(not(windows))]
impl SecretStore for SystemSecrets {
    fn get(&self, _: &str) -> Result<Option<String>, String> {
        Err("Bí mật của plugin hiện dùng Windows Credential Manager.".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Err("Bí mật của plugin hiện dùng Windows Credential Manager.".into())
    }
    fn delete(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn list(&self, _: &str) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
}

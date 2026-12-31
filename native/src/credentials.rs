use windows::{
    core::{w, PCWSTR, PWSTR},
    Win32::{
        Foundation::{ERROR_NOT_FOUND, HGLOBAL},
        Security::Credentials::*,
        System::{DataExchange::*, Memory::*},
    },
};

const TARGET: PCWSTR = w!("Luma Launcher/SteamGridDB");
pub fn valid(token: &str) -> bool {
    (16..=128).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn read(target: PCWSTR) -> Result<Option<String>, &'static str> {
    unsafe {
        let mut ptr = std::ptr::null_mut();
        if let Err(e) = CredReadW(target, CRED_TYPE_GENERIC, None, &mut ptr) {
            return if e.code() == ERROR_NOT_FOUND.to_hresult() {
                Ok(None)
            } else {
                Err("Cannot read Windows Credential Manager.")
            };
        }
        let c = &*ptr;
        let value = if !c.CredentialBlob.is_null() && c.CredentialBlobSize <= 128 {
            std::str::from_utf8(std::slice::from_raw_parts(
                c.CredentialBlob,
                c.CredentialBlobSize as usize,
            ))
            .ok()
            .filter(|s| valid(s))
            .map(str::to_owned)
        } else {
            None
        };
        CredFree(ptr.cast());
        value
            .map(Some)
            .ok_or("Invalid saved key. Replace it in Settings.")
    }
}
fn store(target: PCWSTR, value: Option<&str>) -> Result<(), &'static str> {
    unsafe {
        if let Some(token) = value {
            if !valid(token) {
                return Err("Check the API key and try again.");
            }
            let mut name = target.as_wide().to_vec();
            name.push(0);
            let mut blob = token.as_bytes().to_vec();
            let c = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: PWSTR(name.as_mut_ptr()),
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                ..Default::default()
            };
            CredWriteW(&c, 0).map_err(|_| "Could not save the key in Windows Credential Manager.")
        } else {
            CredDeleteW(target, CRED_TYPE_GENERIC, None).or_else(|e| {
                if e.code() == ERROR_NOT_FOUND.to_hresult() {
                    Ok(())
                } else {
                    Err("Could not remove the saved key.")
                }
            })
        }
    }
}
pub fn save(value: Option<&str>) -> Result<(), &'static str> {
    store(TARGET, value)
}
fn environment() -> Option<String> {
    std::env::var("STEAMGRIDDB_API_KEY")
        .ok()
        .filter(|s| valid(s))
}
pub fn token() -> Option<String> {
    read(TARGET).ok().flatten().or_else(environment)
}
pub fn status() -> Result<&'static str, &'static str> {
    Ok(if read(TARGET)?.is_some() {
        "Key saved in Windows Credential Manager."
    } else if environment().is_some() {
        "Using STEAMGRIDDB_API_KEY from the environment."
    } else {
        "Optional. Free artwork sources work without a key."
    })
}

// Only read Unicode text in response to Ctrl+V. Bound the read even for malformed data.
pub fn paste() -> Option<String> {
    unsafe {
        OpenClipboard(None).ok()?;
        let text = GetClipboardData(13).ok().and_then(|h| {
            let mem = HGLOBAL(h.0);
            let len = (GlobalSize(mem) / 2).min(258);
            let ptr = GlobalLock(mem).cast::<u16>();
            if ptr.is_null() {
                return None;
            }
            let units = std::slice::from_raw_parts(ptr, len);
            let text = units
                .iter()
                .position(|&n| n == 0)
                .and_then(|n| String::from_utf16(&units[..n]).ok());
            let _ = GlobalUnlock(mem);
            text
        });
        let _ = CloseClipboard();
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolated_credential_round_trip() {
        let target = windows::core::HSTRING::from(format!(
            "Luma-test/{}",
            crate::profile::new_id().unwrap()
        ));
        let name = PCWSTR(target.as_ptr());
        assert!(read(name).unwrap().is_none());
        assert!(store(name, Some("bad\r\nheader")).is_err());
        let dummy = "fixture-only-key-123456789";
        store(name, Some(dummy)).unwrap();
        let result = read(name);
        store(name, None).unwrap();
        assert_eq!(result.unwrap().as_deref(), Some(dummy));
        assert!(read(name).unwrap().is_none());
    }
}

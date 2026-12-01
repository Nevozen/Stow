//! Saved browser-takeover sessions: DPAPI-protected request headers that let
//! an item download again without reopening the browser. Values are never
//! logged and never reach the renderer. Non-Windows: unavailable (no-op).

use reqwest::header::HeaderValue;
use serde::{Deserialize, Serialize};

/// Plain-text session fields as sent by the browser companion.
pub struct SessionValues {
    pub cookie: Option<String>,
    pub user_agent: Option<String>,
    pub referer: Option<String>,
}

/// A decoded saved session: the confirmed final URL plus request headers.
pub struct StoredSession {
    pub url: String,
    pub cookie: Option<HeaderValue>,
    pub user_agent: Option<HeaderValue>,
    pub referer: Option<HeaderValue>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Stored<'a> {
    final_url: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    cookie: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_agent: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    referer: Option<&'a str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Loaded {
    final_url: String,
    cookie: Option<String>,
    user_agent: Option<String>,
    referer: Option<String>,
}

/// Encrypt a session for storage. Returns None where DPAPI is unavailable or
/// the values cannot be serialized — the caller simply does not save.
pub fn protect(url: &str, session: &SessionValues) -> Option<Vec<u8>> {
    let plain = serde_json::to_vec(&Stored {
        final_url: url,
        cookie: session.cookie.as_deref(),
        user_agent: session.user_agent.as_deref(),
        referer: session.referer.as_deref(),
    })
    .ok()?;
    protect_bytes(&plain)
}

/// Decrypt a stored session. Corrupted or foreign blobs are dropped.
pub fn unprotect(secret: &[u8]) -> Option<StoredSession> {
    let plain = unprotect_bytes(secret)?;
    let loaded: Loaded = serde_json::from_slice(&plain).ok()?;
    Some(StoredSession {
        url: loaded.final_url,
        cookie: loaded
            .cookie
            .and_then(|value| HeaderValue::from_str(&value).ok())
            .map(|mut value| {
                value.set_sensitive(true);
                value
            }),
        user_agent: loaded
            .user_agent
            .and_then(|value| HeaderValue::from_str(&value).ok()),
        referer: loaded
            .referer
            .and_then(|value| HeaderValue::from_str(&value).ok()),
    })
}

/// Encrypt other private data for this Windows account, such as resume
/// checkpoints that hold a download's confirmed address.
pub fn seal(plain: &[u8]) -> Option<Vec<u8>> {
    protect_bytes(plain)
}

pub fn unseal(secret: &[u8]) -> Option<Vec<u8>> {
    unprotect_bytes(secret)
}

#[cfg(windows)]
fn protect_bytes(plain: &[u8]) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };

    const ENTROPY: &[u8] = b"com.nevozen.stow/session/v1";
    let input = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: ENTROPY.len() as u32,
        pbData: ENTROPY.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let protected = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            &entropy,
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if protected == 0 || output.pbData.is_null() {
        return None;
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe { LocalFree(output.pbData.cast()) };
    Some(bytes)
}

#[cfg(windows)]
fn unprotect_bytes(secret: &[u8]) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    const ENTROPY: &[u8] = b"com.nevozen.stow/session/v1";
    let input = CRYPT_INTEGER_BLOB {
        cbData: secret.len() as u32,
        pbData: secret.as_ptr() as *mut u8,
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: ENTROPY.len() as u32,
        pbData: ENTROPY.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let unprotected = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            &entropy,
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if unprotected == 0 || output.pbData.is_null() {
        return None;
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe { LocalFree(output.pbData.cast()) };
    Some(bytes)
}

#[cfg(not(windows))]
fn protect_bytes(_plain: &[u8]) -> Option<Vec<u8>> {
    None
}

#[cfg(not(windows))]
fn unprotect_bytes(_secret: &[u8]) -> Option<Vec<u8>> {
    None
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn protected_sessions_round_trip_through_dpapi() {
        let session = SessionValues {
            cookie: Some("session=abc; theme=dark".to_owned()),
            user_agent: Some("StowTest/1.0".to_owned()),
            referer: Some("https://example.com/page".to_owned()),
        };
        let secret = protect("https://files.example.com/dl?token=1", &session)
            .expect("DPAPI must be available on Windows");
        assert!(secret.len() > 16);
        let restored = unprotect(&secret).expect("the blob should decrypt");
        assert_eq!(restored.url, "https://files.example.com/dl?token=1");
        assert_eq!(
            restored.cookie.unwrap().to_str().unwrap(),
            "session=abc; theme=dark"
        );
        assert_eq!(
            restored.user_agent.unwrap().to_str().unwrap(),
            "StowTest/1.0"
        );
        assert_eq!(
            restored.referer.unwrap().to_str().unwrap(),
            "https://example.com/page"
        );
        assert!(unprotect(b"not encrypted").is_none());
    }
}

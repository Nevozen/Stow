//! One-click setup for browser handoff: register Stow's native messaging host
//! for every supported browser on this machine (per user, no admin), and tell
//! the setup dialog what is left for the user to do in the browser itself.
//! Browsers only let people load an off-store extension by hand, so Stow
//! cannot install the companion; it does everything around it.

use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
    RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY, RegCloseKey, RegCreateKeyExW,
    RegGetValueW, RegSetValueExW,
};

use super::transport::ORIGINS;
use crate::fault::{Fault, Result};

pub const HOST: &str = "com.nevozen.stow";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Chrome,
    Edge,
    Brave,
}

struct Spec {
    kind: Kind,
    name: &'static str,
    exe: &'static str,
    hosts: &'static str,
    extensions: &'static str,
}

const BROWSERS: [Spec; 3] = [
    Spec {
        kind: Kind::Chrome,
        name: "Google Chrome",
        exe: "chrome.exe",
        hosts: r"Software\Google\Chrome\NativeMessagingHosts",
        extensions: "chrome://extensions",
    },
    Spec {
        kind: Kind::Edge,
        name: "Microsoft Edge",
        exe: "msedge.exe",
        hosts: r"Software\Microsoft\Edge\NativeMessagingHosts",
        extensions: "edge://extensions",
    },
    // Brave on Windows looks up native hosts under Chromium's key.
    Spec {
        kind: Kind::Brave,
        name: "Brave",
        exe: "brave.exe",
        hosts: r"Software\Chromium\NativeMessagingHosts",
        extensions: "brave://extensions",
    },
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserInfo {
    kind: Kind,
    name: &'static str,
    installed: bool,
    connected: bool,
    extensions_url: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    browsers: Vec<BrowserInfo>,
    /// The bundled companion folder to choose in "Load unpacked".
    extension_folder: Option<String>,
    /// The companion has talked to this Stow session.
    extension_seen: bool,
}

/// Where setup reads and writes. Desktop tests point it at a temporary
/// library, a throwaway registry subtree, and a fixed list of browsers.
pub struct Setup {
    manifest: PathBuf,
    extension: Option<PathBuf>,
    exe: PathBuf,
    registry_prefix: String,
    test_browsers: Option<Vec<Kind>>,
}

impl Setup {
    pub fn new(data_directory: &Path, extension: Option<PathBuf>, exe: PathBuf) -> Self {
        Self {
            manifest: data_directory.join("browser-host.json"),
            extension: extension.filter(|folder| folder.join("manifest.json").is_file()),
            exe,
            registry_prefix: String::new(),
            test_browsers: None,
        }
    }

    /// Isolate registry writes under `prefix` and pretend `browsers` are
    /// installed (and never launch them).
    pub fn isolated(mut self, prefix: String, browsers: Vec<Kind>) -> Self {
        self.registry_prefix = prefix;
        self.test_browsers = Some(browsers);
        self
    }

    fn host_key(&self, spec: &Spec) -> String {
        format!(r"{}{}\{HOST}", self.registry_prefix, spec.hosts)
    }

    fn browser_exe(&self, spec: &Spec) -> Option<PathBuf> {
        if let Some(browsers) = &self.test_browsers {
            return browsers.contains(&spec.kind).then(PathBuf::new);
        }
        let key = format!(
            r"Software\Microsoft\Windows\CurrentVersion\App Paths\{}",
            spec.exe
        );
        [
            (HKEY_CURRENT_USER, 0),
            (HKEY_LOCAL_MACHINE, RRF_SUBKEY_WOW6464KEY),
            (HKEY_LOCAL_MACHINE, RRF_SUBKEY_WOW6432KEY),
        ]
        .into_iter()
        .filter_map(|(root, view)| read_default(root, &key, view))
        .map(|path| PathBuf::from(path.trim_matches('"')))
        .find(|path| path.is_file())
    }

    /// This browser's host key points at our manifest, and the manifest
    /// launches this copy of Stow.
    fn connected(&self, spec: &Spec) -> bool {
        read_default(HKEY_CURRENT_USER, &self.host_key(spec), 0)
            .is_some_and(|value| Path::new(&value) == self.manifest)
            && self.manifest_is_current()
    }

    fn manifest_is_current(&self) -> bool {
        std::fs::read(&self.manifest)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|manifest| {
                manifest["path"].as_str().map(Path::new) == Some(self.exe.as_path())
            })
    }

    pub fn status(&self, extension_seen: bool) -> Status {
        Status {
            browsers: BROWSERS
                .iter()
                .map(|spec| BrowserInfo {
                    kind: spec.kind,
                    name: spec.name,
                    installed: self.browser_exe(spec).is_some(),
                    connected: self.connected(spec),
                    extensions_url: spec.extensions,
                })
                .collect(),
            extension_folder: self
                .extension
                .as_ref()
                .map(|folder| folder.to_string_lossy().into_owned()),
            extension_seen,
        }
    }

    /// Register Stow with every supported browser that is installed.
    pub fn connect(&self) -> Result<()> {
        let installed: Vec<&Spec> = BROWSERS
            .iter()
            .filter(|spec| self.browser_exe(spec).is_some())
            .collect();
        if installed.is_empty() {
            return Err(Fault::NO_BROWSER);
        }
        self.write_manifest()?;
        let manifest = self.manifest.to_string_lossy();
        for spec in installed {
            write_default(HKEY_CURRENT_USER, &self.host_key(spec), &manifest)?;
        }
        Ok(())
    }

    /// After an upgrade or a move, point an existing registration at this
    /// copy of Stow. Never registers a browser the user hasn't set up.
    pub fn refresh(&self) {
        let ours = BROWSERS.iter().any(|spec| {
            read_default(HKEY_CURRENT_USER, &self.host_key(spec), 0)
                .is_some_and(|value| Path::new(&value) == self.manifest)
        });
        if ours && !self.manifest_is_current() {
            let _ = self.write_manifest();
        }
    }

    fn write_manifest(&self) -> Result<()> {
        let manifest = serde_json::json!({
            "name": HOST,
            "description": "Stow Browser Handoff",
            "path": self.exe,
            "type": "stdio",
            "allowed_origins": ORIGINS,
        });
        if let Some(directory) = self.manifest.parent() {
            std::fs::create_dir_all(directory).map_err(|_| Fault::BROWSER_SETUP)?;
        }
        let body = serde_json::to_vec_pretty(&manifest).map_err(|_| Fault::BROWSER_SETUP)?;
        std::fs::write(&self.manifest, body).map_err(|_| Fault::BROWSER_SETUP)
    }

    /// Start the browser so the user can open its extensions page. Browsers
    /// ignore internal pages such as edge://extensions on the command line,
    /// so the dialog offers that address to copy.
    pub fn open(&self, kind: Kind) -> Result<()> {
        let spec = BROWSERS
            .iter()
            .find(|spec| spec.kind == kind)
            .ok_or(Fault::NO_BROWSER)?;
        let exe = self.browser_exe(spec).ok_or(Fault::NO_BROWSER)?;
        if self.test_browsers.is_some() {
            return Ok(());
        }
        Command::new(exe)
            .spawn()
            .map(drop)
            .map_err(|_| Fault::OPEN_BROWSER)
    }

    pub fn extension_folder(&self) -> Option<&Path> {
        self.extension.as_deref()
    }
}

fn wide(text: &str) -> Vec<u16> {
    std::ffi::OsStr::new(text)
        .encode_wide()
        .chain(Some(0))
        .collect()
}

fn read_default(root: HKEY, key: &str, view: u32) -> Option<String> {
    let key = wide(key);
    let mut buffer = vec![0u16; 1024];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: `key` is NUL-terminated and `buffer` holds `size` bytes.
    let status = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            std::ptr::null(),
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

fn write_default(root: HKEY, key: &str, value: &str) -> Result<()> {
    let key = wide(key);
    let value = wide(value);
    let mut handle: HKEY = std::ptr::null_mut();
    // SAFETY: all strings are NUL-terminated and outlive the calls; the key
    // handle is closed before returning.
    unsafe {
        if RegCreateKeyExW(
            root,
            key.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            std::ptr::null(),
            &mut handle,
            std::ptr::null_mut(),
        ) != 0
        {
            return Err(Fault::BROWSER_SETUP);
        }
        let status = RegSetValueExW(
            handle,
            std::ptr::null(),
            0,
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        );
        RegCloseKey(handle);
        if status != 0 {
            return Err(Fault::BROWSER_SETUP);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::Registry::{RegDeleteKeyW, RegDeleteTreeW};

    use super::*;

    struct Subtree(String);

    impl Drop for Subtree {
        fn drop(&mut self) {
            let key = wide(self.0.trim_end_matches('\\'));
            let parent = wide(r"Software\StowTests");
            // SAFETY: deletes only this test's own throwaway subtree, then
            // the shared parent if no other test still uses it.
            unsafe {
                RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr());
                RegDeleteKeyW(HKEY_CURRENT_USER, parent.as_ptr());
            }
        }
    }

    #[test]
    fn connect_registers_installed_browsers_and_refresh_follows_the_exe() {
        let directory = tempfile::tempdir().unwrap();
        let subtree = Subtree(format!(r"Software\StowTests\{}\", uuid::Uuid::new_v4()));
        let exe = directory.path().join("stow.exe");
        let setup = Setup::new(directory.path(), None, exe.clone())
            .isolated(subtree.0.clone(), vec![Kind::Edge, Kind::Brave]);

        let before = setup.status(false);
        assert!(before.browsers.iter().all(|browser| !browser.connected));
        assert_eq!(
            before
                .browsers
                .iter()
                .filter(|browser| browser.installed)
                .count(),
            2
        );

        setup.connect().unwrap();
        let status = setup.status(false);
        let connected: Vec<Kind> = status
            .browsers
            .iter()
            .filter(|browser| browser.connected)
            .map(|browser| browser.kind)
            .collect();
        assert_eq!(connected, vec![Kind::Edge, Kind::Brave]);
        let manifest: serde_json::Value = serde_json::from_slice(
            &std::fs::read(directory.path().join("browser-host.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["name"], HOST);
        assert_eq!(manifest["path"], exe.to_string_lossy().as_ref());
        assert_eq!(manifest["allowed_origins"][0], ORIGINS[0]);

        // A reinstall elsewhere: refresh repoints the existing registration.
        let moved = directory.path().join("moved").join("stow.exe");
        let reinstalled = Setup::new(directory.path(), None, moved.clone())
            .isolated(subtree.0.clone(), vec![Kind::Edge, Kind::Brave]);
        assert!(
            reinstalled
                .status(false)
                .browsers
                .iter()
                .all(|browser| !browser.connected)
        );
        reinstalled.refresh();
        assert!(reinstalled.status(false).browsers[1].connected);
    }

    #[test]
    fn refresh_never_registers_a_browser_that_was_not_set_up() {
        let directory = tempfile::tempdir().unwrap();
        let subtree = Subtree(format!(r"Software\StowTests\{}\", uuid::Uuid::new_v4()));
        let setup = Setup::new(directory.path(), None, directory.path().join("stow.exe"))
            .isolated(subtree.0.clone(), vec![Kind::Chrome]);
        setup.refresh();
        assert!(!directory.path().join("browser-host.json").exists());
        assert!(!setup.status(false).browsers[0].connected);
    }

    #[test]
    fn connect_without_a_browser_explains_what_is_missing() {
        let directory = tempfile::tempdir().unwrap();
        let subtree = Subtree(format!(r"Software\StowTests\{}\", uuid::Uuid::new_v4()));
        let setup = Setup::new(directory.path(), None, directory.path().join("stow.exe"))
            .isolated(subtree.0.clone(), Vec::new());
        assert_eq!(setup.connect(), Err(Fault::NO_BROWSER));
    }
}

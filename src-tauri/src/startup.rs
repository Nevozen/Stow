//! Windows sign-in startup registration.

use std::path::PathBuf;

use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;

use crate::{
    fault::{Fault, Result},
    registry,
};

#[cfg(not(debug_assertions))]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Stow";

pub struct StartupState(pub Option<Startup>);

pub struct Startup {
    key: String,
    exe: PathBuf,
}

impl Startup {
    #[cfg(not(debug_assertions))]
    pub fn new(exe: PathBuf) -> Self {
        Self {
            key: RUN_KEY.to_string(),
            exe,
        }
    }

    /// Use a throwaway key inside the isolated desktop-test registry subtree.
    #[cfg(any(debug_assertions, test))]
    pub fn isolated(prefix: String, exe: PathBuf) -> Self {
        Self {
            key: format!(r"{prefix}Run"),
            exe,
        }
    }

    fn command(&self) -> String {
        format!(
            "\"{}\" --background",
            dunce::simplified(&self.exe).display()
        )
    }

    /// Write the current executable path when enabled, or remove the entry.
    pub fn sync(&self, enabled: bool) -> Result<()> {
        if enabled {
            registry::write_value(HKEY_CURRENT_USER, &self.key, Some(VALUE), &self.command())
        } else {
            registry::delete_value(HKEY_CURRENT_USER, &self.key, VALUE)
        }
        .map_err(|_| Fault::STARTUP)
    }

    #[cfg(test)]
    fn value(&self) -> Option<String> {
        registry::read_value(HKEY_CURRENT_USER, &self.key, Some(VALUE), 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Subtree;

    #[test]
    fn sync_writes_refreshes_and_removes_the_startup_command() {
        let directory = tempfile::tempdir().unwrap();
        let subtree = Subtree(format!(r"Software\StowTests\{}\", uuid::Uuid::new_v4()));
        let exe = directory.path().join("a folder").join("stow.exe");
        let startup = Startup::isolated(subtree.0.clone(), exe.clone());

        startup.sync(true).unwrap();
        assert_eq!(
            startup.value(),
            Some(format!(
                "\"{}\" --background",
                dunce::simplified(&exe).display()
            ))
        );

        startup.sync(false).unwrap();
        assert_eq!(startup.value(), None);
    }
}

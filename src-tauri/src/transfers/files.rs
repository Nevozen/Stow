use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

use tempfile::NamedTempFile;

use crate::{
    fault::{Fault, Result},
    link::safe_character,
};

pub struct Output {
    partial: NamedTempFile,
    root: PathBuf,
    filename: String,
    #[cfg(windows)]
    _directory: File,
}

pub struct Published {
    pub path: PathBuf,
    pub bytes: u64,
}

pub fn directory(path: &Path) -> Result<PathBuf> {
    let root = dunce::canonicalize(path).map_err(storage)?;
    if !root.is_dir() {
        return Err(Fault::STORAGE);
    }
    Ok(root)
}

pub fn verify_directory(root: &Path) -> Result<()> {
    if directory(root)? == root {
        Ok(())
    } else {
        Err(Fault::DIRECTORY_CHANGED)
    }
}

impl Output {
    pub fn create(root: &Path, suggested: &str) -> Result<Self> {
        #[cfg(windows)]
        let lease = lock_directory(root)?;
        verify_directory(root)?;
        let partial = tempfile::Builder::new()
            .prefix(".stow-")
            .suffix(".part")
            .tempfile_in(root)
            .map_err(storage)?;
        Ok(Self {
            partial,
            root: root.to_owned(),
            filename: safe_filename(suggested),
            #[cfg(windows)]
            _directory: lease,
        })
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.partial.write_all(bytes).map_err(storage)
    }

    pub fn publish(self, bytes: u64) -> Result<Published> {
        if self.partial.as_file().metadata().map_err(storage)?.len() != bytes {
            return Err(Fault::STORAGE);
        }
        self.partial.as_file().sync_all().map_err(storage)?;
        verify_directory(&self.root)?;
        let mut partial = self.partial;
        for index in 0..10_000 {
            let path = self.root.join(numbered(&self.filename, index));
            match partial.persist_noclobber(&path) {
                Ok(file) => {
                    if file.metadata().map_err(storage)?.len() == bytes
                        && is_managed_file(&self.root, &path)
                    {
                        return Ok(Published { path, bytes });
                    }
                    return Err(Fault::STORAGE);
                }
                Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                    partial = error.file
                }
                Err(error) => return Err(storage(error.error)),
            }
        }
        Err(Fault::STORAGE)
    }
}

pub fn is_managed_file(root: &Path, path: &Path) -> bool {
    path.parent() == Some(root)
        && verify_directory(root).is_ok()
        && fs::symlink_metadata(path).is_ok_and(|metadata| {
            if !metadata.is_file() {
                return false;
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    return false;
                }
            }
            true
        })
}

#[cfg(windows)]
fn lock_directory(path: &Path) -> Result<File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    // Do not allow the chosen directory to be replaced while a partial is open.
    let lease = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(storage)?;
    let metadata = lease.metadata().map_err(storage)?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(Fault::STORAGE);
    }
    Ok(lease)
}

fn storage(error: io::Error) -> Fault {
    if error.kind() == io::ErrorKind::PermissionDenied {
        Fault::DIRECTORY_PERMISSION
    } else {
        Fault::STORAGE
    }
}

fn safe_filename(input: &str) -> String {
    let clean: String = input
        .chars()
        .map(|c| {
            if !safe_character(c) || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = clean.trim_matches(['.', ' ']);
    let (stem, extension) = split_extension(clean);
    let stem: String = stem.chars().take(110).collect();
    let stem = stem.trim_end_matches(['.', ' ']);
    if stem.is_empty() {
        return format!("download{extension}");
    }
    let device = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        device.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || device
        .strip_prefix("COM")
        .or_else(|| device.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "0" | "1"
                    | "2"
                    | "3"
                    | "4"
                    | "5"
                    | "6"
                    | "7"
                    | "8"
                    | "9"
                    | "\u{00b9}"
                    | "\u{00b2}"
                    | "\u{00b3}"
            )
        });
    let prefix = if reserved { "_" } else { "" };
    format!("{prefix}{stem}{extension}")
}

fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(index) if index > 0 && name.len() - index <= 17 => name.split_at(index),
        _ => (name, ""),
    }
}

fn numbered(name: &str, number: u32) -> String {
    if number == 0 {
        return name.to_owned();
    }
    let (stem, extension) = split_extension(name);
    format!("{stem} ({number}){extension}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_paths_and_device_names_as_filenames() {
        assert_eq!(safe_filename("../../outside.zip"), "_.._outside.zip");
        assert_eq!(safe_filename("NUL.tar.gz"), "_NUL.tar.gz");
        assert_eq!(safe_filename("COM\u{00b9}.txt "), "_COM\u{00b9}.txt");
        assert_eq!(safe_filename("  ...  "), "download");
        assert_eq!(
            safe_filename(&format!("{}.zip", "a".repeat(200))).len(),
            114
        );
    }

    #[test]
    fn publishing_never_overwrites_an_existing_file_and_removes_partial() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("archive.zip"), b"keep me").unwrap();
        let mut output = Output::create(&directory(root.path()).unwrap(), "archive.zip").unwrap();
        output.write(b"payload").unwrap();
        let path = output.publish(7).unwrap().path;
        assert_eq!(path.file_name().unwrap(), "archive (1).zip");
        assert_eq!(fs::read(path).unwrap(), b"payload");
        assert_eq!(
            fs::read(root.path().join("archive.zip")).unwrap(),
            b"keep me"
        );
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    }

    #[test]
    fn rejects_paths_that_no_longer_resolve_to_the_stored_root() {
        let root = tempfile::tempdir().unwrap();
        let root = directory(root.path()).unwrap();
        let nested = root.join("nested");
        fs::create_dir(&nested).unwrap();
        let alias = nested.join("..");
        assert_eq!(verify_directory(&alias), Err(Fault::DIRECTORY_CHANGED));
        assert!(Output::create(&alias, "archive.zip").is_err());
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }
}

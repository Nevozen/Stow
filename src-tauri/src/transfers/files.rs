use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

use tempfile::{NamedTempFile, TempPath};

use crate::{
    fault::{Fault, Result},
    link::safe_character,
};

/// A download's partial file next to its destination. It is removed when
/// the Output drops unless `retain` was called, so a failed or interrupted
/// transfer can keep its bytes for a later resume.
pub struct Output {
    partial: Option<NamedTempFile>,
    root: PathBuf,
    filename: String,
    sparse: bool,
    keep: bool,
    #[cfg(windows)]
    _directory: File,
}

impl Drop for Output {
    fn drop(&mut self) {
        if self.keep
            && let Some(partial) = self.partial.take()
        {
            let _ = partial.keep();
        }
    }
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
            .prefix(PART_PREFIX)
            .suffix(PART_SUFFIX)
            .tempfile_in(root)
            .map_err(storage)?;
        Ok(Self {
            partial: Some(partial),
            root: root.to_owned(),
            filename: safe_filename(suggested),
            sparse: false,
            keep: false,
            #[cfg(windows)]
            _directory: lease,
        })
    }

    /// Reopen a partial file kept by an earlier attempt. Only Stow's own
    /// `.stow-*.part` files directly inside the download folder qualify.
    pub fn reopen(root: &Path, part: &Path, filename: &str, sparse: bool) -> Result<Self> {
        #[cfg(windows)]
        let lease = lock_directory(root)?;
        verify_directory(root)?;
        if !is_part_file(root, part) {
            return Err(Fault::PARTIAL_MISSING);
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(part)
            .map_err(|_| Fault::PARTIAL_MISSING)?;
        let path = TempPath::try_from_path(part).map_err(|_| Fault::PARTIAL_MISSING)?;
        Ok(Self {
            partial: Some(NamedTempFile::from_parts(file, path)),
            root: root.to_owned(),
            filename: safe_filename(filename),
            sparse,
            keep: false,
            #[cfg(windows)]
            _directory: lease,
        })
    }

    fn file(&self) -> &File {
        self.partial
            .as_ref()
            .expect("the partial file stays open until publish")
            .as_file()
    }

    /// Keep the partial file on disk when this Output drops.
    pub fn retain(&mut self) {
        self.keep = true;
    }

    pub fn part_path(&self) -> &Path {
        self.partial
            .as_ref()
            .expect("the partial file stays open until publish")
            .path()
    }

    pub fn filename(&self) -> &str {
        &self.filename
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn sparse(&self) -> bool {
        self.sparse
    }

    pub fn len(&self) -> Result<u64> {
        Ok(self.file().metadata().map_err(storage)?.len())
    }

    /// Drop anything past `len`, such as bytes written after the last
    /// checkpoint that a crash may not have flushed.
    pub fn truncate(&self, len: u64) -> Result<()> {
        self.file().set_len(len).map_err(storage)
    }

    /// Grow the partial file to the declared total up front so segmented
    /// connections can write disjoint ranges positionally. On Windows the
    /// file is made sparse first: NTFS otherwise zero-fills everything up to
    /// a far-offset write inside that write call, which stalls a connection
    /// (and the disk) for many seconds on large files. Returns false without
    /// growing the file when the volume can't do sparse files (FAT32/exFAT),
    /// so the caller downloads over a single sequential connection instead.
    pub fn preallocate(&mut self, len: u64) -> Result<bool> {
        #[cfg(windows)]
        {
            if set_sparse(self.file(), true).is_err() {
                return Ok(false);
            }
            self.sparse = true;
        }
        self.file().set_len(len).map_err(storage)?;
        Ok(true)
    }

    /// Positional write used by segmented connections. Writes the whole
    /// buffer starting at `offset` without moving the file cursor.
    pub fn write_at(&self, offset: u64, bytes: &[u8]) -> Result<()> {
        positional_write(self.file(), offset, bytes)
    }

    /// A second handle into the partial file for concurrent writers. Callers
    /// must drop all clones before the Output itself is dropped.
    pub fn handle(&self) -> Result<File> {
        self.file().try_clone().map_err(storage)
    }

    /// Replace the publish-time file name with a sanitized user request.
    pub fn set_name(&mut self, name: &str) {
        self.filename = safe_filename(name);
    }

    pub fn publish(mut self, bytes: u64) -> Result<Published> {
        if self.len()? != bytes {
            return Err(Fault::STORAGE);
        }
        // Every range is written by now, so clearing the flag fills no holes.
        #[cfg(windows)]
        if self.sparse {
            let _ = set_sparse(self.file(), false);
        }
        self.file().sync_all().map_err(storage)?;
        verify_directory(&self.root)?;
        // A finished file never stays behind as a partial.
        self.keep = false;
        let mut partial = self.partial.take().ok_or(Fault::STORAGE)?;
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

const PART_PREFIX: &str = ".stow-";
const PART_SUFFIX: &str = ".part";

/// One of Stow's partial files directly inside `root`.
pub fn is_part_file(root: &Path, path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(PART_PREFIX) && name.ends_with(PART_SUFFIX))
        && is_managed_file(root, path)
}

/// Delete a kept partial file. Anything that isn't one of Stow's own
/// partial files is left alone.
pub fn discard_part(root: &Path, path: &Path) {
    if is_part_file(root, path) {
        let _ = fs::remove_file(path);
    }
}

pub fn is_managed_file(root: &Path, path: &Path) -> bool {
    path.parent() == Some(root) && verify_directory(root).is_ok() && is_plain_file(path)
}

/// A regular file that is not a symlink or other reparse point. Callers that
/// check many files in one directory verify the directory once themselves.
pub fn is_plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| {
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

/// Move a managed file into another managed directory without overwriting.
/// Same-volume renames are atomic; across volumes it copies, verifies the
/// size, flushes, then removes the source. Returns the final path.
pub fn relocate(source: &Path, target_root: &Path, name: &str) -> Result<PathBuf> {
    let root = directory(target_root)?;
    let size = fs::metadata(source).map_err(storage)?.len();
    for index in 0..10_000 {
        let path = root.join(numbered(name, index));
        // fs::rename/fs::copy replace existing files on both platforms, so
        // the collision check must happen up front.
        match path.try_exists() {
            Ok(true) => continue,
            Ok(false) => {}
            Err(error) => return Err(storage(error)),
        }
        match fs::rename(source, &path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error)
                if error.raw_os_error() == Some(17)
                    || error.kind() == io::ErrorKind::CrossesDevices =>
            {
                fs::copy(source, &path).map_err(storage)?;
                let copied = fs::metadata(&path).map_err(storage)?.len();
                if copied != size {
                    let _ = fs::remove_file(&path);
                    return Err(Fault::STORAGE);
                }
                fs::File::open(&path)
                    .and_then(|file| file.sync_all())
                    .map_err(storage)?;
                fs::remove_file(source).map_err(storage)?;
                return Ok(path);
            }
            Err(error) => return Err(storage(error)),
        }
    }
    Err(Fault::STORAGE)
}

/// Send a managed file to the Recycle Bin. Never falls back to permanent
/// deletion: callers must keep the library row when this fails.
#[cfg(windows)]
pub fn recycle(path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW,
        SHFileOperationW,
    };
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    wide.push(0);
    let mut operation = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: wide.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    let result = unsafe { SHFileOperationW(&mut operation) };
    if result != 0 || operation.fAnyOperationsAborted != 0 {
        return Err(Fault::new(
            "recycle_failed",
            "Windows could not send this file to the Recycle Bin.",
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn recycle(_path: &Path) -> Result<()> {
    Err(Fault::STORAGE)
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

/// Write the whole buffer at `offset` on `file` without moving the cursor.
pub(crate) fn positional_write(file: &File, offset: u64, bytes: &[u8]) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut written = 0;
        while written < bytes.len() {
            written += file
                .seek_write(&bytes[written..], offset + written as u64)
                .map_err(storage)?;
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        let mut written = 0;
        while written < bytes.len() {
            written += file
                .write_at(&bytes[written..], offset + written as u64)
                .map_err(storage)?;
        }
        Ok(())
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (file, offset, bytes);
        Err(Fault::STORAGE)
    }
}

#[cfg(windows)]
fn set_sparse(file: &File, sparse: bool) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::{
        IO::DeviceIoControl,
        Ioctl::{FILE_SET_SPARSE_BUFFER, FSCTL_SET_SPARSE},
    };
    let buffer = FILE_SET_SPARSE_BUFFER { SetSparse: sparse };
    let mut returned = 0u32;
    // SAFETY: the handle is a live file handle owned by `file`; the input
    // buffer outlives this synchronous call and no output buffer is used.
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_SPARSE,
            (&raw const buffer).cast(),
            size_of::<FILE_SET_SPARSE_BUFFER>() as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// True when Windows reports the file as sparse; used by tests.
#[cfg(all(windows, test))]
pub(crate) fn is_sparse(file: &File) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_SPARSE_FILE;
    file.metadata()
        .is_ok_and(|metadata| metadata.file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE != 0)
}

pub(crate) fn storage(error: io::Error) -> Fault {
    if error.kind() == io::ErrorKind::PermissionDenied {
        Fault::DIRECTORY_PERMISSION
    } else {
        Fault::STORAGE
    }
}

pub(crate) fn safe_filename(input: &str) -> String {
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

pub(crate) fn numbered(name: &str, number: u32) -> String {
    if number == 0 {
        return name.to_owned();
    }
    let (stem, extension) = split_extension(name);
    format!("{stem} ({number}){extension}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn preallocated_partials_are_sparse_until_publish() {
        let root = tempfile::tempdir().unwrap();
        let root = directory(root.path()).unwrap();
        let mut output = Output::create(&root, "big.bin").unwrap();
        let total = 512 * 1024 * 1024;
        assert!(output.preallocate(total).unwrap());
        assert!(is_sparse(output.file()));
        // A far-offset write into a sparse file must not zero-fill the gap.
        let started = std::time::Instant::now();
        output.write_at(total - 4096, &[7; 4096]).unwrap();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "far-offset write stalled: {:?}",
            started.elapsed()
        );
        drop(output);

        let mut output = Output::create(&root, "small.bin").unwrap();
        let total = 4 * 1024 * 1024u64;
        assert!(output.preallocate(total).unwrap());
        for offset in (0..total).step_by(1024 * 1024) {
            output.write_at(offset, &vec![3; 1024 * 1024]).unwrap();
        }
        let published = output.publish(total).unwrap();
        let file = File::open(&published.path).unwrap();
        assert!(!is_sparse(&file), "published files drop the sparse flag");
        assert_eq!(file.metadata().unwrap().len(), total);
    }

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
        let output = Output::create(&directory(root.path()).unwrap(), "archive.zip").unwrap();
        output.write_at(0, b"payload").unwrap();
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

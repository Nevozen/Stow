use std::path::{Path, PathBuf};

use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::{
    bulk::{BulkSaved, ReviewLine},
    commands::LibraryState,
    fault::{Fault, Result},
    library::{Library, Settings},
    transfer_commands::TransferState,
    transfers::{JobState, files},
};

#[tauri::command]
pub fn preview_paste(
    state: State<'_, LibraryState>,
    batch_id: String,
    input: String,
) -> Result<Vec<ReviewLine>> {
    state.get()?.preview_paste(&batch_id, &input)
}

#[tauri::command]
pub fn save_paste(
    state: State<'_, LibraryState>,
    batch_id: String,
    urls: Vec<String>,
) -> Result<BulkSaved> {
    state.get()?.save_paste(&batch_id, &urls)
}

#[tauri::command]
pub async fn choose_download_folder(
    window: WebviewWindow,
    state: State<'_, LibraryState>,
    transfers: State<'_, TransferState>,
    use_default: bool,
) -> Result<Settings> {
    let library = state.get()?;
    if use_default {
        return apply_directory(library, None);
    }
    let current = library.settings()?.download_directory;
    let mut picker = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Choose download folder");
    if let Some(directory) = current.as_deref().map(Path::new).or_else(|| {
        transfers
            .get()
            .ok()
            .and_then(|transfers| transfers.default_directory())
    }) {
        picker = picker.set_directory(directory);
    }
    let (send, receive) = tokio::sync::oneshot::channel();
    picker.pick_folder(move |folder| {
        let _ = send.send(folder);
    });
    let selected = receive.await.map_err(|_| Fault::STORAGE)?;
    if let Some(folder) = selected {
        let path = folder.into_path().map_err(|_| Fault::STORAGE)?;
        apply_directory(library, Some(&path))
    } else {
        library.settings()
    }
}

fn apply_directory(library: &Library, path: Option<&Path>) -> Result<Settings> {
    let directory = path.map(files::directory).transpose()?;
    let path = directory
        .as_ref()
        .map(|path| path.to_str().ok_or(Fault::STORAGE))
        .transpose()?;
    library.write(|tx| {
        tx.execute(
            "UPDATE settings SET download_directory = ?1 WHERE singleton = 1",
            [path],
        )?;
        Ok(())
    })?;
    library.settings()
}

#[tauri::command]
pub fn update_concurrency(transfers: State<'_, TransferState>, value: u8) -> Result<Settings> {
    transfers.get()?.update_concurrency(value)
}

#[tauri::command]
pub fn update_speed_limit(
    transfers: State<'_, TransferState>,
    value: Option<u64>,
) -> Result<Settings> {
    transfers.get()?.update_speed_limit(value)
}

#[tauri::command]
pub fn open_download_folder(
    state: State<'_, LibraryState>,
    transfers: State<'_, TransferState>,
) -> Result<()> {
    let directory = state
        .get()?
        .settings()?
        .download_directory
        .map(PathBuf::from)
        .or_else(|| {
            transfers
                .get()
                .ok()
                .and_then(|transfers| transfers.default_directory().map(Path::to_owned))
        })
        .ok_or(Fault::STORAGE)?;
    tauri_plugin_opener::open_path(directory.to_str().ok_or(Fault::STORAGE)?, None::<&str>)
        .map_err(|_| Fault::new("open_folder", "Windows could not open the download folder."))
}

fn managed_file(library: &Library, id: &str) -> Result<PathBuf> {
    let job = library.job(id)?;
    let path = job.path().ok_or(Fault::NOT_FOUND)?;
    if job.state != JobState::Completed || !files::is_managed_file(&job.directory, &path) {
        return Err(Fault::new(
            "file_missing",
            "This file is no longer in the original download folder.",
        ));
    }
    Ok(path)
}

#[tauri::command]
pub fn open_downloaded_file(state: State<'_, LibraryState>, id: String) -> Result<()> {
    let file = managed_file(state.get()?, &id)?;
    tauri_plugin_opener::open_path(file.to_str().ok_or(Fault::STORAGE)?, None::<&str>).map_err(
        |_| {
            Fault::new(
                "open_file",
                "Windows could not open this file. You can reveal it instead.",
            )
        },
    )
}

#[tauri::command]
pub fn reveal_downloaded_file(state: State<'_, LibraryState>, id: String) -> Result<()> {
    let file = managed_file(state.get()?, &id)?;
    tauri_plugin_opener::reveal_item_in_dir(file)
        .map_err(|_| Fault::new("reveal_file", "Windows could not reveal this file."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chosen_directory_is_validated_and_persists_until_reset() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("library.sqlite3");
        let directory = temp.path().join("Chosen folder");
        std::fs::create_dir(&directory).unwrap();
        let library = Library::open(&database).unwrap();
        assert!(apply_directory(&library, Some(&database)).is_err());
        assert!(library.settings().unwrap().download_directory.is_none());
        let stored = apply_directory(&library, Some(&directory))
            .unwrap()
            .download_directory;
        assert_eq!(
            stored.as_deref().map(Path::new),
            Some(files::directory(&directory).unwrap().as_path())
        );
        drop(library);
        let library = Library::open(&database).unwrap();
        assert_eq!(library.settings().unwrap().download_directory, stored);
        assert!(
            apply_directory(&library, None)
                .unwrap()
                .download_directory
                .is_none()
        );
    }
}

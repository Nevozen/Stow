use std::{fs, sync::Arc};

use tauri::{State, WebviewWindow};

use crate::{
    fault::{Fault, Result},
    library::{Batch, BatchDetail, Direction, Item, Layout, Library, Settings, Theme},
    link::Link,
};

pub struct LibraryState(pub Result<Arc<Library>>);

impl LibraryState {
    pub fn get(&self) -> Result<&Library> {
        self.0.as_deref().map_err(|error| *error)
    }
}

pub fn open_library(app: &tauri::App) -> Result<Arc<Library>> {
    let directory = library_directory(app)?;
    fs::create_dir_all(&directory).map_err(|_| Fault::LIBRARY)?;
    Library::open_exclusive(&directory.join("stow.sqlite3")).map(Arc::new)
}

pub fn library_directory<R: tauri::Runtime, M: tauri::Manager<R>>(
    app: &M,
) -> Result<std::path::PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("STOW_TEST_DATA_DIR") {
        return Ok(path.into());
    }
    app.path().app_local_data_dir().map_err(|_| Fault::LIBRARY)
}

pub fn apply_chrome_theme(window: &WebviewWindow, theme: Theme) {
    let native_theme = match theme {
        Theme::System => None,
        Theme::Light => Some(tauri::Theme::Light),
        Theme::Dark => Some(tauri::Theme::Dark),
    };
    // Some platforms cannot override native chrome independently of the system theme.
    let _ = window.set_theme(native_theme);
}

#[tauri::command(async)]
pub fn list_batches(state: State<'_, LibraryState>) -> Result<Vec<Batch>> {
    state.get()?.batches()
}

#[tauri::command(async)]
pub fn create_batch(state: State<'_, LibraryState>) -> Result<Batch> {
    state.get()?.create_batch()
}

#[tauri::command(async)]
pub fn rename_batch(state: State<'_, LibraryState>, id: String, name: String) -> Result<Batch> {
    state.get()?.rename_batch(&id, &name)
}

#[tauri::command(async)]
pub fn delete_batch(state: State<'_, LibraryState>, id: String, confirmed: bool) -> Result<()> {
    state.get()?.delete_batch(&id, confirmed)
}

#[tauri::command(async)]
pub fn batch_detail(state: State<'_, LibraryState>, id: String) -> Result<BatchDetail> {
    state.get()?.detail(&id)
}

#[tauri::command(async)]
pub fn add_link(
    state: State<'_, LibraryState>,
    batch_id: String,
    url: String,
    label: String,
    allow_duplicate: bool,
) -> Result<Item> {
    state
        .get()?
        .add_item(&batch_id, &url, &label, allow_duplicate)
}

#[tauri::command(async)]
pub fn rename_link(state: State<'_, LibraryState>, id: String, label: String) -> Result<Item> {
    state.get()?.rename_item(&id, &label)
}

#[tauri::command(async)]
pub fn remove_link(state: State<'_, LibraryState>, id: String) -> Result<()> {
    state.get()?.remove_item(&id)
}

#[tauri::command(async)]
pub fn move_link(state: State<'_, LibraryState>, id: String, direction: Direction) -> Result<()> {
    state.get()?.move_item(&id, direction)
}

#[tauri::command(async)]
pub fn original_url(state: State<'_, LibraryState>, id: String) -> Result<String> {
    state.get()?.item_url(&id)
}

#[tauri::command]
pub fn open_link(state: State<'_, LibraryState>, id: String) -> Result<()> {
    let url = state.get()?.item_url(&id)?;
    let link = Link::parse(&url)?;
    tauri_plugin_opener::open_url(link.original, None::<&str>).map_err(|_| Fault::OPEN_BROWSER)
}

#[tauri::command(async)]
pub fn get_settings(state: State<'_, LibraryState>) -> Result<Settings> {
    state.get()?.settings()
}

#[tauri::command]
pub fn update_preferences(
    state: State<'_, LibraryState>,
    window: WebviewWindow,
    theme: Option<Theme>,
    layout: Option<Layout>,
    overview_layout: Option<Layout>,
) -> Result<Settings> {
    let settings = state
        .get()?
        .update_preferences(theme, layout, overview_layout)?;
    if theme.is_some() {
        apply_chrome_theme(&window, settings.theme);
    }
    Ok(settings)
}

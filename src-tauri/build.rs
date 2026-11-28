fn main() {
    let commands = tauri_build::AppManifest::new().commands(&[
        "list_batches",
        "create_batch",
        "rename_batch",
        "delete_batch",
        "batch_detail",
        "add_link",
        "rename_link",
        "remove_link",
        "move_link",
        "original_url",
        "open_link",
        "get_settings",
        "update_preferences",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(commands))
        .expect("could not prepare Stow's desktop resources");
}

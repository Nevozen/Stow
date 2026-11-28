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
        "list_jobs",
        "start_item",
        "preview_batch",
        "start_batch",
        "pause_job",
        "resume_job",
        "cancel_job",
        "stop_and_exit",
        "preview_paste",
        "save_paste",
        "choose_download_folder",
        "update_concurrency",
        "open_downloaded_file",
        "reveal_downloaded_file",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(commands))
        .expect("could not prepare Stow's desktop resources");
}

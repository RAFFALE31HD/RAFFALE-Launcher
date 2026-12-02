fn main() {
    // Every app command is listed here so Tauri generates an `allow-<command>` permission
    // that capabilities/main.json grants explicitly (research R12).
    let commands: &[&str] = &[
        "app_ready",
        "app_info",
        "social_links_list",
        "social_link_open",
        "settings_get",
        "settings_set_max_memory",
        "data_dir_pick",
        "data_dir_move",
        "data_dir_adopt",
        "logs_open_folder",
        "accounts_list",
        "accounts_add",
        "accounts_attempt",
        "accounts_use_device_code",
        "accounts_cancel",
        "accounts_avatar",
        "accounts_select",
        "accounts_remove",
        "accounts_retry",
        "catalog_get",
        "catalog_refresh",
        "catalog_cover",
        "catalog_pack_options",
        "catalog_set_optional",
        "game_install_get",
        "game_install_start",
        "game_install_resume",
        "game_install_repair",
        "game_install_cancel",
    ];
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(commands)),
    )
    .expect("tauri-build failed");
}

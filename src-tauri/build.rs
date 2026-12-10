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
        "restricted_catalog_get",
        "restricted_catalog_refresh",
        "restricted_catalog_cover",
        "restricted_install",
        "restricted_play",
        "restricted_worlds",
        "restricted_game_get",
        "restricted_game_console",
        "restricted_game_report",
        "restricted_instance_options",
        "restricted_set_optional",
        "catalog_pack_options",
        "catalog_set_optional",
        "game_install_get",
        "game_install_start",
        "game_install_resume",
        "game_install_repair",
        "game_install_cancel",
        "modpack_instances_get",
        "modpack_install",
        "modpack_update",
        "modpack_confirm_overwrite",
        "modpack_resume",
        "modpack_repair",
        "modpack_cancel",
        "modpack_instance_options",
        "modpack_set_optional",
        "modpack_open_folder",
        "modpack_delete",
        "game_launch_get",
        "game_launch_start",
        "game_launch_set_instance_memory",
        "settings_set_game_window_behavior",
        "game_launch_console",
        "game_launch_report",
    ];
    let attributes = tauri_build::Attributes::new()
        .app_manifest(tauri_build::AppManifest::new().commands(commands));
    tauri_build::try_build(with_windows_manifest(attributes)).expect("tauri-build failed");
}

fn with_windows_manifest(attributes: tauri_build::Attributes) -> tauri_build::Attributes {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return attributes;
    }

    // tauri-build 2.7 only embeds the manifest in application binaries.
    // Apply the same dependency to every executable, including library unit tests.
    // https://github.com/tauri-apps/tauri/pull/16320
    println!("cargo::rustc-link-arg=/MANIFEST:EMBED");
    println!(
        "cargo::rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' \
         name='Microsoft.Windows.Common-Controls' version='6.0.0.0' \
         processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
    );
    attributes.windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest())
}

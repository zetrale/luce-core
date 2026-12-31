use super::{can_replace, exists, lock};
use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use tempfile::NamedTempFile;

// Never carry over executable commands, session data, shell hooks or credentials.
const PREFERENCES: &str = "
language theme accent_color animations font layout_direction app_icon
default_view default_row_size default_grid_size default_sort default_sort_desc
show_hidden show_extensions hide_shortcut_extensions show_checkboxes show_thumbnails
calculate_folder_sizes folder_sizes_button decimal_sizes size_column_unit grid_lines
preview_open preview_width preview_position preview_folder_size_on_request
sidebar_open sidebar_width sidebar_hidden sidebar_folded sidebar_devices_split
sidebar_rail sidebar_rail_opens_on_hover sidebar_full_height sidebar_text_percent
sidebar_icon_px sidebar_compact sidebar_medium sidebar_extra_compact
home_hidden home_split_drives home_drives_list toolbar_hidden toolbar_order
toolbar_right_order toolbar_icon_size toolbar_windows_icons sidebar_windows_icons
toolbar_accent_icons menu_windows_icons accent_active_tab accent_address_bar
focus_new_tab reuse_existing_tab new_tabs_beside reuse_new_tab last_tab_close
tab_close_buttons tab_title_centered double_click_closes_tab close_unused_tabs_hours
tabs_reach_top tab_wheel_switch new_tab_address ctrl_number_tabs ctrl_9_last_tab
single_click open_folders_in_new_tab bookmarks_in_new_tab sidebar_in_new_tab
tabs_fit_names vertical_tabs vertical_tabs_width vertical_tabs_collapsed
tab_shows_path double_click_up middle_click_up run_in_background hide_tray_icon
tips_off quick_setup_closed background_offered adaptive_offered flight_offered
";

const PROFILE: &str = "Luce Profile";
const SETTINGS: &str = "settings.toml";

fn read_limited(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    if !exists(path)? || !path.is_file() {
        return Err(io::ErrorKind::NotFound.into());
    }
    let mut data = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(io::Error::other("Файл профиля слишком большой."));
    }
    Ok(data)
}

fn write_new(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut tmp = NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path)?;
    Ok(())
}

fn icon(src: &Path, dst: &Path, value: &str) -> io::Result<Option<String>> {
    let Some(name @ ("Luce-Red.ico" | "Luce-Black.ico" | "Luce-Blue.ico" | "Luce-Yellow.ico")) =
        Path::new(value).file_name().and_then(|s| s.to_str())
    else {
        return Ok(None);
    };
    let icons = src.join("Icons");
    if !exists(&icons)? || !exists(&icons.join(name))? {
        return Ok(None);
    }
    let bytes = read_limited(&icons.join(name), 2 * 1024 * 1024)?;
    if !bytes.starts_with(&[0, 0, 1, 0]) {
        return Ok(None);
    }
    let folder = dst.join("Icons");
    if !exists(&folder)? {
        fs::create_dir(&folder)?;
    }
    let target = folder.join(name);
    if !exists(&target)? {
        write_new(&target, &bytes)?;
    } else if read_limited(&target, 2 * 1024 * 1024)? != bytes {
        return Ok(None);
    }
    Ok(Some(target.to_string_lossy().into_owned()))
}

fn import(exe: &Path, src: &Path) -> io::Result<()> {
    let dir = exe.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let _guard = lock(dir)?;
    can_replace(exe)?;
    let dst = dir.join(PROFILE);
    if exists(&dst)? && exists(&dst.join(SETTINGS))? {
        return Err(io::Error::other(
            "Настройки встроенного Explorer уже существуют.",
        ));
    }
    exists(src)?;
    let data = read_limited(&src.join(SETTINGS), 4 * 1024 * 1024)?;
    let mut prefs: toml::Table = toml::from_slice(&data)
        .map_err(|_| io::Error::other("Не удалось прочитать settings.toml."))?;
    prefs.retain(|k, _| PREFERENCES.split_whitespace().any(|name| name == k));
    if !exists(&dst)? {
        fs::create_dir(&dst)?;
    }
    if let Some(toml::Value::String(path)) = prefs.remove("app_icon") {
        if let Some(new) = icon(src, &dst, &path)? {
            prefs.insert("app_icon".into(), new.into());
        }
    }
    // Core supplies the embedded binary. A standalone updater must not replace it.
    prefs.insert("auto_update".into(), false.into());
    let text = toml::to_string(&prefs).map_err(io::Error::other)?;
    write_new(&dst.join(SETTINGS), text.as_bytes())
}

pub(in crate::ui::explorer) fn offer_import(exe: &Path) -> io::Result<()> {
    let dir = exe.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let dst = dir.join(PROFILE);
    let skip = dir.join("profile-skipped");
    if (exists(&dst)? && exists(&dst.join(SETTINGS))?) || exists(&skip)? {
        return Ok(());
    }
    let Some(desktop) = dirs::desktop_dir() else {
        return Ok(());
    };
    let active = super::super::bindings::read(exe)
        .ok()
        .and_then(|state| super::migration::detect(exe, state))
        .and_then(|m| m.source_folder());
    let found = active.or_else(|| {
        ["Luce Explorer Compact", "Luce Explorer"]
            .into_iter()
            .map(|name| desktop.join(name))
            .find(|folder| {
                folder.join(super::super::EXE).is_file()
                    && folder.join(PROFILE).join(SETTINGS).is_file()
            })
    });
    let Some(folder) = found else { return Ok(()) };
    let src = folder.join(PROFILE);
    if !src.join(SETTINGS).is_file() {
        return Ok(());
    }
    let choice=MessageDialog::new().set_title("Перенести настройки Luce Explorer?")
        .set_description(format!("Найдена отдельная версия в папке\n{}\n\nСкопировать оформление, стандартную цветную иконку, параметры файлов, вкладок и трея? История, перехват окон и привязки Windows не переносятся.\n\n«Нет» — начать с чистого профиля. «Отмена» — решить позже.",folder.display()))
        .set_buttons(MessageButtons::YesNoCancel).show();
    match choice {
        MessageDialogResult::Yes => {
            if !exists(&folder)? {
                return Err(io::ErrorKind::NotFound.into());
            }
            import(exe, &src)
        }
        MessageDialogResult::No => write_new(&skip, b""),
        _ => Err(io::Error::other(
            "Действие отменено. Настройки не изменены.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_preserves_preferences_without_copying_hooks_or_history() {
        let root = tempfile::tempdir().unwrap();
        let src = root.path().join("Standalone/Luce Profile");
        let dir = root.path().join("Modules/Luce Explorer");
        let exe = dir.join("Luce Explorer.exe");
        fs::create_dir_all(src.join("Icons")).unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::write(&exe, b"fixture").unwrap();
        let original = r#"
            theme = "dark"
            sidebar_hidden = ["test"]
            calculate_folder_sizes = true
            run_in_background = false
            app_icon = 'C:\Standalone\Luce Profile\Icons\Luce-Red.ico'
            catch_explorer_windows = true
            auto_update = true
            session_tabs = ["private"]
            toolbar_commands = ["untrusted"]
        "#;
        fs::write(src.join(SETTINGS), original).unwrap();
        fs::write(src.join("Icons/Luce-Red.ico"), [0, 0, 1, 0, 1, 0]).unwrap();
        fs::write(src.join("folder_history.json"), "private").unwrap();
        import(&exe, &src).unwrap();
        let dst = dir.join(PROFILE);
        let data = fs::read_to_string(dst.join(SETTINGS)).unwrap();
        let prefs: toml::Table = toml::from_str(&data).unwrap();
        assert_eq!(prefs["theme"].as_str(), Some("dark"));
        assert_eq!(prefs["calculate_folder_sizes"].as_bool(), Some(true));
        assert_eq!(prefs["run_in_background"].as_bool(), Some(false));
        assert_eq!(prefs["auto_update"].as_bool(), Some(false));
        for key in ["session_tabs", "catch_explorer_windows", "toolbar_commands"] {
            assert!(!prefs.contains_key(key));
        }
        let icon = dst.join("Icons/Luce-Red.ico");
        assert!(icon.is_file());
        assert_eq!(Path::new(prefs["app_icon"].as_str().unwrap()), icon);
        assert!(!dst.join("folder_history.json").exists());
        assert_eq!(fs::read_to_string(src.join(SETTINGS)).unwrap(), original);
        fs::write(dst.join(SETTINGS), "theme = 'light'").unwrap();
        assert!(import(&exe, &src).is_err());
        assert_eq!(
            fs::read_to_string(dst.join(SETTINGS)).unwrap(),
            "theme = 'light'"
        );
    }

    #[test]
    fn bad_settings_do_not_create_a_profile() {
        let root = tempfile::tempdir().unwrap();
        let exe = root.path().join("Luce Explorer.exe");
        let src = root.path().join("source");
        fs::create_dir(&src).unwrap();
        fs::write(&exe, b"fixture").unwrap();
        fs::write(src.join(SETTINGS), "broken = [").unwrap();
        assert!(import(&exe, &src).is_err());
        assert!(!root.path().join(PROFILE).exists());
    }
}

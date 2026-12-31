//! Settings > Appearance > "App icon": the user's icon on rustyfiles' own shortcuts (the work is `rf_win::app_icon`).

use gpui::*;

use crate::t;

/// The Choose… button: a file dialog for an icon, then [`set`].
pub fn pick(window: &mut Window, cx: &mut App) {
    let _ = window;
    let (send, receive) = futures::channel::oneshot::channel();
    let (title, files) = (t!("Simge seçin"), t!("Simge dosyaları"));
    rf_win::sta::run(move |owner| {
        let _ = send.send(rf_win::dialogs::pick(owner, title, rf_win::dialogs::Pick::File { filters: &[(files, "*.ico;*.exe;*.dll")] }));
    });
    cx.spawn(async move |cx| {
        if let Ok(Some(path)) = receive.await {
            let _ = cx.update(|cx| set(Some(path.to_string_lossy().into_owned()), cx));
        }
    })
    .detach();
}

/// Keeps `icon` (`None`: the program's own) and writes it into the shortcuts.
pub fn set(icon: Option<String>, cx: &mut App) {
    FAILED.store(false, Ordering::Relaxed);
    crate::settings::update(cx, move |s| s.app_icon = icon);
}

/// At start: the chosen icon goes back on shortcuts that an update wrote again (nothing when none is chosen).
pub fn reapply(icon: Option<String>) {
    if icon.is_some() {
        write(icon);
    }
}

/// A file manager's window has opened: the chosen icon goes on it, and with it on the window class, once in the process. The look at
/// start waits only ten seconds for a window; started with Windows in the background, none came in time, the class kept the
/// program's icon and every window opened later showed it on its taskbar button until the icon was picked again (issue 1721).
pub fn on_window_opened(cx: &App) {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let Some(icon) = cx.global::<crate::settings::Settings>().app_icon.clone() else { return };
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(move || {
        let w = rf_win::app_icon::apply_to_windows(Some(&icon));
        log::info!("app icon: {w} window(s) got it as one opened");
    });
}

pub(crate) fn write(icon: Option<String>) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let version = NEXT.fetch_add(1, Ordering::Relaxed) + 1;
    std::thread::spawn(move || {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if NEXT.load(Ordering::Relaxed) != version { return; }
        rf_win::shell::ensure_com();
        let n = rf_win::app_icon::apply(icon.as_deref());
        if n > 0 {
            log::info!("app icon: {n} shortcut(s) changed");
        }
        // the running windows too (#2386: a taskbar button that is not combined shows the window's own icon)
        let w = rf_win::app_icon::apply_to_windows(icon.as_deref());
        log::info!("app icon: {w} window(s) got it");
    });
}

use crate::folder_icons::FOLDERS;
use std::sync::{Arc, LazyLock, atomic::{AtomicBool, Ordering}};

static FAILED: AtomicBool = AtomicBool::new(false);

fn file(index: usize) -> Option<std::path::PathBuf> {
    Some(crate::settings::app_dir()?.join("Icons").join(FOLDERS[index].file))
}

fn install(index: usize) -> anyhow::Result<String> {
    use std::io::Write;
    let path = file(index).ok_or_else(|| anyhow::anyhow!("Missing profile"))?;
    let bytes = FOLDERS[index].ico().map_err(anyhow::Error::msg)?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    // A user may have placed an unrelated file here. Never overwrite it.
    match std::fs::File::create_new(&path) {
        Ok(mut f) => f.write_all(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            anyhow::ensure!(std::fs::read(&path)? == bytes, "Icon name in use");
        }
        Err(e) => return Err(e.into()),
    }
    Ok(path.to_string_lossy().into_owned())
}

pub(crate) fn palette(p: &crate::theme::Palette, current: Option<&str>) -> AnyElement {
    use crate::settings_cards::{Card, cards};
    use crate::settings_view::{button, card_body, note_choices_above, shell};
    use rf_ui::{IconName as L, h_flex};
    static PREVIEWS: LazyLock<Vec<Option<Arc<RenderImage>>>> = LazyLock::new(|| {
        FOLDERS.iter().map(|folder| crate::brand::render_svg_image(&folder.svg(), 128)).collect()
    });
    let mut controls = h_flex().gap_2()
        .child(button("app-icon-pick", p, "Свой файл…", pick));
    if current.is_some() {
        controls = controls.child(button("app-icon-default", p, "Сбросить", |_, cx| set(None, cx)));
    }
    let desc = if FAILED.load(Ordering::Relaxed) {
        "Не удалось сохранить значок. Проверьте папку Luce Profile\\Icons."
    } else {
        "Для окна, панели задач и значка в трее"
    };
    let header = card_body(p, L::Image, t!("rustyfiles'ın kendi simgesi").into(), Some(desc.into()), Some(controls.into_any_element()));
    note_choices_above(FOLDERS.iter().map(|folder| folder.name));
    let options = FOLDERS.iter().enumerate().map(|(i, folder)| {
        let selected = file(i).is_some_and(|path| Some(path.as_path()) == current.map(std::path::Path::new));
        Card {
            label: folder.name.into(),
            tip: None,
            preview: Box::new(move |_| {
                let mut frame = div().size_full().flex().items_center().justify_center();
                if let Some(image) = &PREVIEWS[i] {
                    frame = frame.child(gpui::img(image.clone()).size(px(52.)));
                }
                frame.into_any_element()
            }),
            selected,
            pick: Some(std::rc::Rc::new(move |_, cx| match install(i) {
                Ok(path) => set(Some(path), cx),
                Err(e) => {
                    FAILED.store(true, Ordering::Relaxed);
                    log::warn!("app icon: {e}");
                    cx.refresh_windows();
                }
            })),
        }
    }).collect();
    shell(p).child(header).child(cards("luce-icon-palette", p, options, true)).into_any_element()
}

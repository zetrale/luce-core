use std::fs;
use std::path::{Path, PathBuf};

const LOGO: &[u8] = include_bytes!("../../../assets/luce.png");
const TRAY: &[u8] = include_bytes!("../../../assets/tray.png");

pub fn window_icon() -> eframe::egui::IconData {
    eframe::icon_data::from_png_bytes(LOGO).expect("embedded Luce Core logo")
}

pub fn tray_icon() -> tray_icon::Icon {
    let icon = eframe::icon_data::from_png_bytes(TRAY).expect("embedded Luce Core tray icon");
    tray_icon::Icon::from_rgba(icon.rgba, icon.width, icon.height).expect("tray icon size")
}

pub fn ensure_icon_png(app_dir: &Path) -> PathBuf {
    let path = app_dir.join("icon.png");
    if fs::read(&path).as_deref().ok() != Some(LOGO) {
        let _ = fs::write(&path, LOGO);
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_match_windows_resources() {
        let ico = include_bytes!("../../../assets/icon.ico");
        assert_eq!(&ico[..4], &[0, 0, 1, 0]);
        let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        let mut sizes = Vec::new();
        for entry in ico[6..6 + count * 16].as_chunks::<16>().0 {
            let len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
            let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
            let data = &ico[offset..offset + len];
            let icon = eframe::icon_data::from_png_bytes(data).unwrap();
            assert_eq!(icon.width, icon.height);
            assert_eq!(icon.width as u8, entry[0]);
            if icon.width == 32 {
                assert_eq!(data, TRAY);
            }
            if icon.width == 256 {
                assert_eq!(data, LOGO);
            }
            sizes.push(icon.width);
        }
        assert_eq!(sizes, [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]);
    }
}

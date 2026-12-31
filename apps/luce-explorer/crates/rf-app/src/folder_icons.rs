//! Original Windows-style folder artwork, rendered at each Windows icon size.
use image::ImageEncoder;
use resvg::{tiny_skia, usvg};

pub struct Folder {
    pub name: &'static str,
    pub file: &'static str,
    // Tab, top edge, front top, front bottom, lower rim, badge, badge bottom
    colors: [&'static str; 7],
}

pub const FOLDERS: [Folder; 4] = [
    Folder { name: "Жёлтый", file: "Luce-Yellow.ico", colors: ["e89408","ffc437","ffe574","ffc326","ce8100","16b7ff","0069cc"] },
    Folder { name: "Чёрный", file: "Luce-Black.ico", colors: ["22262e","565e69","484f5b","12151b","080a0e","94a7bd","536981"] },
    Folder { name: "Красный", file: "Luce-Red.ico", colors: ["b51928","ec3442","ff8272","f53240","ac0d24","ffcfbf","ff8278"] },
    Folder { name: "Голубой", file: "Luce-Blue.ico", colors: ["0873cd","129eea","87e5ff","23aff8","0879c7","178aff","0052b8"] },
];
pub const SIZES: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 128, 256];

impl Folder {
    pub fn svg(&self) -> String {
        let [tab, top, light, face, rim, badge, base] = self.colors;
        format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">
<defs>
<linearGradient id="back" x2="0" y2="1"><stop stop-color="#{top}"/><stop offset="1" stop-color="#{tab}"/></linearGradient>
<linearGradient id="front" x2="0" y2="1"><stop stop-color="#{light}"/><stop offset="1" stop-color="#{face}"/></linearGradient>
<linearGradient id="plate" x2="0" y2="1"><stop stop-color="#{badge}"/><stop offset="1" stop-color="#{base}"/></linearGradient>
</defs>
<path fill="url(#back)" d="M2 11Q2 6 7 6H21Q24 6 26 8L32 14H57Q62 14 62 19V50H2Z"/>
<path fill="#fff" opacity=".32" d="M3 11Q3 7 7 7H21Q24 7 26 9L32 15H58L31 16L25 10Q23 8.5 21 8.5H7Q4.5 8.5 3 11Z"/>
<path fill="#{tab}" d="M2 19H25L30 14H57Q62 14 62 19V49H2Z"/>
<path fill="#{rim}" d="M2 25H62V52Q62 57 57 57H7Q2 57 2 52Z"/>
<path fill="url(#front)" d="M2 25Q2 20 7 20H24Q26 20 28 18L30 16Q32 14 35 14H57Q62 14 62 19V51Q62 55 57 55H7Q2 55 2 51Z"/>
<path d="M3 25Q3 21 7 21H24Q27 21 29 19L31 17Q32 15 35 15H57Q61 15 61 19" fill="none" stroke="#fff" stroke-opacity=".42" stroke-width="1.4"/>
<path fill="#08101a" opacity=".21" d="M13 56V48Q13 42 19 42H45Q51 42 51 48V56Z"/>
<path fill="url(#plate)" d="M15 58V48Q15 44 19 44H45Q49 44 49 48V58Z"/>
<path fill="#fff" opacity=".38" d="M17 48Q17 45 20 45H44Q47 45 47 48L44 47H20Z"/>
<path fill="#102047" opacity=".36" d="M21 51H43V54H21Z"/>
</svg>"##)
    }

    pub fn ico(&self) -> Result<Vec<u8>, String> {
        let tree = usvg::Tree::from_data(self.svg().as_bytes(), &usvg::Options::default(), &usvg::Resolvers::default()).map_err(|e| e.to_string())?;
        let mut out = vec![0u8; 6 + 16 * SIZES.len()];
        out[2] = 1;
        out[4] = SIZES.len() as u8;
        for (i, n) in SIZES.into_iter().enumerate() {
            let mut pix = tiny_skia::Pixmap::new(n, n).ok_or("pixmap")?;
            let scale = n as f32 / 64.;
            resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pix.as_mut());
            let mut rgba = pix.take();
            for c in rgba.chunks_exact_mut(4) {
                let alpha = u32::from(c[3]);
                if alpha > 0 && alpha < 255 {
                    for x in &mut c[..3] {
                        *x = ((u32::from(*x) * 255 + alpha / 2) / alpha).min(255) as u8;
                    }
                }
            }
            let offset = out.len();
            image::codecs::png::PngEncoder::new(&mut out).write_image(&rgba, n, n, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
            let length = (out.len() - offset) as u32;
            let entry = &mut out[6+i*16..][..16];
            entry[0] = n as u8;
            entry[1] = n as u8;
            entry[4] = 1;
            entry[6] = 32;
            entry[8..12].copy_from_slice(&length.to_le_bytes());
            entry[12..].copy_from_slice(&(offset as u32).to_le_bytes());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_icons_have_transparent_multisize_frames() {
        for folder in FOLDERS {
            let bytes = folder.ico().unwrap();
            assert_eq!(&bytes[..6], &[0,0,1,0,9,0]);
            for (entry, n) in bytes[6..].chunks_exact(16).zip(SIZES) {
                let len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
                let at = u32::from_le_bytes(entry[12..].try_into().unwrap()) as usize;
                let img = image::load_from_memory(&bytes[at..at+len]).unwrap().into_rgba8();
                assert_eq!(img.dimensions(), (n,n));
                assert_eq!(img.get_pixel(0,0)[3], 0);
                assert_eq!(img.get_pixel(n/2,n/2)[3], 255);
            }
        }
    }
}

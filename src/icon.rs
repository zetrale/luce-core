use std::fs;
use std::path::{Path, PathBuf};

/// Генерирует иконку 32x32 RGBA (Вариант №3: «Ядро в разрезе»).
/// Сглаживание выполнено через 4x4 суперсэмплинг для идеально ровных краёв в трее.
pub fn generate_luce_icon_rgba() -> Vec<u8> {
    let size = 32usize;
    let ss = 4usize; // 4x4 supersampling
    let mut rgba = vec![0u8; size * size * 4];

    let cx = size as f32 * 0.5;
    let cy = size as f32 * 0.5;
    let tile_r = size as f32 * 0.22;
    let r_outer = size as f32 * 0.40;
    let r_mid = size as f32 * 0.28;
    let r_core = size as f32 * 0.15;

    let sample_color = |x: f32, y: f32| -> [f32; 4] {
        let dx = (x - cx).abs() - (cx - tile_r);
        let dy = (y - cy).abs() - (cy - tile_r);
        let outside =
            (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() + dx.max(dy).min(0.0) - tile_r;
        if outside > 0.0 {
            return [0.0, 0.0, 0.0, 0.0];
        }

        let rx = x - cx;
        let ry = y - cy;
        let dist = (rx * rx + ry * ry).sqrt();

        // Inner crimson core (#E11D48)
        if dist <= r_core {
            return [225.0, 29.0, 72.0, 255.0];
        }

        // Upper-right quarter cutaway: rx > 0 && ry < 0
        let in_cutaway = rx > 0.0 && ry < 0.0;
        if !in_cutaway {
            // Middle off-white ring (#E5E7EB)
            if dist <= r_mid {
                return [229.0, 231.0, 235.0, 255.0];
            }
            // Outer slate-gray ring (#52525B)
            if dist <= r_outer {
                return [82.0, 82.0, 91.0, 255.0];
            }
        }

        // Background matte near-black tile (#0D0D0F)
        [13.0, 13.0, 15.0, 255.0]
    };

    let inv_ss2 = 1.0 / ((ss * ss) as f32);
    for y in 0..size {
        for x in 0..size {
            let mut r_acc = 0.0f32;
            let mut g_acc = 0.0f32;
            let mut b_acc = 0.0f32;
            let mut a_acc = 0.0f32;

            for sy in 0..ss {
                for sx in 0..ss {
                    let fx = x as f32 + (sx as f32 + 0.5) / ss as f32;
                    let fy = y as f32 + (sy as f32 + 0.5) / ss as f32;
                    let c = sample_color(fx, fy);
                    let w = c[3] / 255.0;
                    r_acc += c[0] * w;
                    g_acc += c[1] * w;
                    b_acc += c[2] * w;
                    a_acc += c[3];
                }
            }

            let a = a_acc * inv_ss2;
            let idx = (y * size + x) * 4;
            if a > 0.0 {
                let norm = 255.0 / a_acc;
                rgba[idx] = (r_acc * norm).clamp(0.0, 255.0).round() as u8;
                rgba[idx + 1] = (g_acc * norm).clamp(0.0, 255.0).round() as u8;
                rgba[idx + 2] = (b_acc * norm).clamp(0.0, 255.0).round() as u8;
                rgba[idx + 3] = a.clamp(0.0, 255.0).round() as u8;
            }
        }
    }

    rgba
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn png_chunk(tag: &[u8; 4], data: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let mut crc_buf = Vec::with_capacity(4 + data.len());
    crc_buf.extend_from_slice(tag);
    crc_buf.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
}

pub fn ensure_icon_png(app_dir: &Path) -> PathBuf {
    let png_path = app_dir.join("icon.png");
    let width = 32u32;
    let height = 32u32;
    let rgba = generate_luce_icon_rgba();

    let mut raw = Vec::with_capacity((height * (1 + width * 4)) as usize);
    for y in 0..height as usize {
        raw.push(0);
        let start = y * (width as usize) * 4;
        raw.extend_from_slice(&rgba[start..start + (width as usize) * 4]);
    }

    let len = raw.len() as u16;
    let nlen = !len;
    let mut zlib = Vec::with_capacity(raw.len() + 11);
    zlib.push(0x78);
    zlib.push(0x01);
    zlib.push(0x01);
    zlib.extend_from_slice(&len.to_le_bytes());
    zlib.extend_from_slice(&nlen.to_le_bytes());
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);

    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    png_chunk(b"IHDR", &ihdr, &mut png);
    png_chunk(b"IDAT", &zlib, &mut png);
    png_chunk(b"IEND", &[], &mut png);

    let _ = fs::write(&png_path, png);
    png_path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_icon_has_correct_dimensions() {
        assert_eq!(generate_luce_icon_rgba().len(), 32 * 32 * 4);
    }
}

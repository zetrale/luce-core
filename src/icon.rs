use std::fs;
use std::path::{Path, PathBuf};

pub fn generate_luce_icon_rgba() -> Vec<u8> {
    let size = 32usize;
    let mut rgba = vec![0u8; size * size * 4];

    for y in 0..size {
        for x in 0..size {
            let idx = (y * size + x) * 4;
            let is_border = x == 0 || y == 0 || x == size - 1 || y == size - 1;
            if is_border {
                rgba[idx] = 65;
                rgba[idx + 1] = 65;
                rgba[idx + 2] = 65;
                rgba[idx + 3] = 255;
            } else {
                rgba[idx] = 12;
                rgba[idx + 1] = 12;
                rgba[idx + 2] = 12;
                rgba[idx + 3] = 255;
            }
        }
    }

    let pts: &[(i32, i32)] = &[
        (3, 16),
        (9, 16),
        (11, 11),
        (14, 22),
        (17, 7),
        (20, 25),
        (23, 16),
        (28, 16),
    ];

    let mut draw_pixel = |px: i32, py: i32| {
        for dy in -1..=0 {
            for dx in -1..=0 {
                let nx = px + dx;
                let ny = py + dy;
                if nx >= 1 && nx < (size as i32 - 1) && ny >= 1 && ny < (size as i32 - 1) {
                    let idx = ((ny as usize) * size + (nx as usize)) * 4;
                    rgba[idx] = 245;
                    rgba[idx + 1] = 245;
                    rgba[idx + 2] = 245;
                    rgba[idx + 3] = 255;
                }
            }
        }
    };

    for i in 0..pts.len() - 1 {
        let (x0, y0) = pts[i];
        let (x1, y1) = pts[i + 1];
        let steps = (x1 - x0).abs().max((y1 - y0).abs()) * 2;
        if steps == 0 {
            draw_pixel(x0, y0);
            continue;
        }
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let px = (x0 as f32 + (x1 - x0) as f32 * t).round() as i32;
            let py = (y0 as f32 + (y1 - y0) as f32 * t).round() as i32;
            draw_pixel(px, py);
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
    if png_path.exists() {
        return png_path;
    }

    let width = 32u32;
    let height = 32u32;
    let rgba = generate_luce_icon_rgba();

    let mut raw = Vec::with_capacity((height * (1 + width * 4)) as usize);
    for y in 0..height as usize {
        raw.push(0); // PNG filter: None
        let start = y * (width as usize) * 4;
        raw.extend_from_slice(&rgba[start..start + (width as usize) * 4]);
    }

    let len = raw.len() as u16;
    let nlen = !len;
    let mut zlib = Vec::with_capacity(raw.len() + 11);
    zlib.push(0x78);
    zlib.push(0x01);
    zlib.push(0x01); // BFINAL=1, BTYPE=00 (uncompressed)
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

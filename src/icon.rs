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

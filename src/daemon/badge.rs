//! Shared status-badge renderer for the tray icon and the floating desktop
//! badge. Geometry is authored in a 64-unit space and supersampled, so the
//! circle and microphone stay smooth at any size/DPI.

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Idle,
    Recording,
    Transcribing,
    Loading,
}

/// Premultiplied BGRA pixels, `size * size * 4` bytes.
pub fn render_badge(size: usize, kind: Kind, phase: usize) -> Vec<u8> {
    let mut pixels = vec![0u8; size * size * 4];
    let samples_per_axis = 4usize;
    let sample_count = (samples_per_axis * samples_per_axis) as f32;
    let gap = if matches!(kind, Kind::Transcribing) {
        Some(phase as f32 * 60.0)
    } else {
        None
    };
    let pulse = matches!(kind, Kind::Idle | Kind::Recording) && phase % 2 == 1;

    for y in 0..size {
        for x in 0..size {
            let mut red = 0f32;
            let mut green = 0f32;
            let mut blue = 0f32;
            let mut alpha = 0f32;

            for sy in 0..samples_per_axis {
                for sx in 0..samples_per_axis {
                    let bx = ((x * samples_per_axis + sx) as f32 + 0.5)
                        / (size * samples_per_axis) as f32
                        * 64.0;
                    let by = ((y * samples_per_axis + sy) as f32 + 0.5)
                        / (size * samples_per_axis) as f32
                        * 64.0;
                    let (rgb, a) = sample_badge(bx, by, kind, gap, pulse);
                    red += rgb[0] * a;
                    green += rgb[1] * a;
                    blue += rgb[2] * a;
                    alpha += a;
                }
            }

            let index = (y * size + x) * 4;
            pixels[index] = (blue / sample_count) as u8;
            pixels[index + 1] = (green / sample_count) as u8;
            pixels[index + 2] = (red / sample_count) as u8;
            pixels[index + 3] = (alpha / sample_count * 255.0) as u8;
        }
    }

    pixels
}

fn sample_badge(x: f32, y: f32, kind: Kind, gap: Option<f32>, pulse: bool) -> ([f32; 3], f32) {
    let dx = x - 32.0;
    let dy = y - 32.0;
    let distance = (dx * dx + dy * dy).sqrt();
    let mic = is_mic(x, y);

    let colour = match kind {
        Kind::Idle => [0.0, 245.0, 155.0],
        Kind::Recording => [248.0, 113.0, 113.0],
        Kind::Transcribing => [56.0, 189.0, 248.0],
        Kind::Loading => [251.0, 191.0, 36.0],
    };

    if distance <= 23.0 {
        if let Some(gap) = gap {
            if distance > 13.0 && !mic {
                let angle = dy.atan2(dx).to_degrees().rem_euclid(360.0);
                let delta = (angle - gap).abs().min(360.0 - (angle - gap).abs());
                if delta < 26.0 {
                    return ([0.0, 0.0, 0.0], 0.0);
                }
            }
        }
        if mic {
            return ([245.0, 247.0, 250.0], 1.0);
        }
        return (colour, 1.0);
    }

    if pulse && distance <= 27.0 {
        let a = (1.0 - (distance - 23.0) / 4.0).clamp(0.0, 1.0) * 0.35;
        return (colour, a);
    }

    if distance <= 30.5 {
        let a = (1.0 - (distance - 23.0) / 7.5).clamp(0.0, 1.0) * 0.28;
        return ([0.0, 0.0, 0.0], a);
    }

    ([0.0, 0.0, 0.0], 0.0)
}

fn is_mic(x: f32, y: f32) -> bool {
    // Capsule body: a vertical segment with rounded ends.
    let cy = y.clamp(18.0, 25.5);
    let dx = x - 32.0;
    let dy = y - cy;
    let body = dx * dx + dy * dy <= 6.4 * 6.4;

    // U-shaped pickup arc around the lower body.
    let ax = x - 32.0;
    let ay = y - 30.0;
    let arc_distance = (ax * ax + ay * ay).sqrt();
    let arc = y >= 30.0 && (8.9..=11.6).contains(&arc_distance);

    let stem = (30.4..=33.6).contains(&x) && (40.5..=48.0).contains(&y);
    let base = (25.5..=38.5).contains(&x) && (48.0..=50.5).contains(&y);

    body || arc || stem || base
}

//! Renderers for the tray icon and the floating desktop badge. Geometry is
//! authored in a 64-unit space and anti-aliased, so shapes stay smooth at any
//! size/DPI.

use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// Half the width and height of the pill behind the floating dots.
pub const PILL: (f32, f32) = (22.0, 11.0);
/// Seconds after which `time` may start again from zero. Every speed below is
/// a whole number of cycles in this period, so the restart is not visible.
pub const LOOP_SECONDS: f32 = 60.0;

/// Five dots on a dark pill, as premultiplied BGRA pixels. `energy` turns them
/// from resting dots (0) into a moving wave of colour (1).
pub fn render_dots(size: usize, kind: Kind, time: f32, energy: f32) -> Vec<u8> {
    struct Dot {
        x: f32,
        y: f32,
        /// How far it is stretched up and down into a bar.
        stretch: f32,
        radius: f32,
        colour: [f32; 3],
        alpha: f32,
    }

    // The wave grows out of the idle dots, without a flash of red in between.
    let resting_kind = match kind {
        Kind::Recording => Kind::Idle,
        kind => kind,
    };
    let dots: [Dot; 5] = std::array::from_fn(|i| {
        let i = i as f32;
        // A wave that travels from the first dot to the last.
        let wave = |speed: f32| (TAU * (time * speed - i * 0.16)).sin();
        let breath = 0.5 + 0.5 * wave(if kind == Kind::Loading { 0.8 } else { 0.35 });
        let hop = match kind {
            Kind::Transcribing => 3.5 * wave(1.3).max(0.0) * (1.0 - energy),
            _ => 0.0,
        };
        let resting = kind != Kind::Transcribing;
        let height = 0.5 + 0.35 * wave(1.1) + 0.15 * wave(1.9);
        Dot {
            x: 32.0 + (i - 2.0) * 7.5,
            y: 32.0 - hop,
            stretch: 6.0 * height * energy,
            radius: mix(if resting { 1.7 + 0.7 * breath } else { 2.2 }, 2.2, energy),
            colour: mix_colour(
                status_colour(resting_kind),
                wave_colour(time * 0.4 - i * 0.13),
                energy,
            ),
            alpha: mix(
                if resting { 0.45 + 0.55 * breath } else { 1.0 },
                1.0,
                energy,
            ),
        }
    });

    let pixel = 64.0 / size as f32;
    let coverage = |distance: f32| (0.5 - distance / pixel).clamp(0.0, 1.0);
    let mut pixels = vec![0u8; size * size * 4];
    for (index, out) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = ((index % size) as f32 + 0.5) * pixel;
        let y = ((index / size) as f32 + 0.5) * pixel;

        let straight = PILL.0 - PILL.1;
        let dx = x - 32.0;
        let pill = coverage((dx - dx.clamp(-straight, straight)).hypot(y - 32.0) - PILL.1);
        if pill == 0.0 {
            continue;
        }
        let mut alpha = 0.8 * pill;
        let mut rgb = [9.0, 11.0, 16.0].map(|c| c * alpha);
        for dot in &dots {
            let dy = y - dot.y;
            let dy = dy - dy.clamp(-dot.stretch, dot.stretch);
            let a = dot.alpha * coverage((x - dot.x).hypot(dy) - dot.radius);
            if a > 0.0 {
                alpha = mix(alpha, 1.0, a);
                rgb = mix_colour(rgb, dot.colour, a);
            }
        }
        out.copy_from_slice(&[
            rgb[2] as u8,
            rgb[1] as u8,
            rgb[0] as u8,
            (alpha * 255.0) as u8,
        ]);
    }
    pixels
}

fn mix(from: f32, to: f32, amount: f32) -> f32 {
    from + (to - from) * amount
}

fn mix_colour(from: [f32; 3], to: [f32; 3], amount: f32) -> [f32; 3] {
    std::array::from_fn(|i| mix(from[i], to[i], amount))
}

/// The colours that run through the wave. `position` repeats every 1.0.
fn wave_colour(position: f32) -> [f32; 3] {
    const COLOURS: [[f32; 3]; 5] = [
        [0.0, 245.0, 155.0],
        [56.0, 189.0, 248.0],
        [167.0, 139.0, 250.0],
        [244.0, 114.0, 182.0],
        [251.0, 191.0, 36.0],
    ];
    let position = position.rem_euclid(1.0) * COLOURS.len() as f32;
    let index = position as usize % COLOURS.len();
    let next = (index + 1) % COLOURS.len();
    mix_colour(COLOURS[index], COLOURS[next], position.fract())
}

fn status_colour(kind: Kind) -> [f32; 3] {
    match kind {
        Kind::Idle => [0.0, 245.0, 155.0],
        Kind::Recording => [248.0, 113.0, 113.0],
        Kind::Transcribing => [56.0, 189.0, 248.0],
        Kind::Loading => [251.0, 191.0, 36.0],
    }
}

fn sample_badge(x: f32, y: f32, kind: Kind, gap: Option<f32>, pulse: bool) -> ([f32; 3], f32) {
    let dx = x - 32.0;
    let dy = y - 32.0;
    let distance = (dx * dx + dy * dy).sqrt();
    let mark = is_mark(x, y);

    let colour = status_colour(kind);

    if distance <= 23.0 {
        if let Some(gap) = gap {
            if distance > 13.0 && !mark {
                let angle = dy.atan2(dx).to_degrees().rem_euclid(360.0);
                let delta = (angle - gap).abs().min(360.0 - (angle - gap).abs());
                if delta < 26.0 {
                    return ([0.0, 0.0, 0.0], 0.0);
                }
            }
        }
        if mark {
            return ([9.0, 11.0, 16.0], 1.0);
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

/// The voicr mark, as in `icons/voicr.svg`: a V drawn from five sound-wave bars.
fn is_mark(x: f32, y: f32) -> bool {
    const SPACING: f32 = 7.0;
    const RADIUS: f32 = 2.5;
    /// Top and bottom of the middle bar, then of the pairs beside it.
    const BARS: [(f32, f32); 3] = [(32.5, 46.0), (26.0, 40.0), (20.0, 34.0)];

    let from_centre = (x - 32.0).abs();
    BARS.iter().enumerate().any(|(i, (top, bottom))| {
        let dx = from_centre - i as f32 * SPACING;
        let dy = y - y.clamp(top + RADIUS, bottom - RADIUS);
        dx * dx + dy * dy <= RADIUS * RADIUS
    })
}

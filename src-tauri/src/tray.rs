//! The tray icon is a live ring gauge of the 5-hour rate-limit window, or of
//! the weekly one on plans without a 5-hour window (see `Limits::ring`).

use std::f64::consts::TAU;

use tauri::image::Image;

const BLUE: [u8; 3] = [42, 120, 214];
const AMBER: [u8; 3] = [237, 161, 0];
const RED: [u8; 3] = [227, 73, 72];
/// Mid gray at partial alpha so the empty ring reads on both a light and a
/// dark taskbar.
const TRACK: ([u8; 3], u8) = ([140, 140, 140], 150);

pub fn level_color(pct: f64) -> [u8; 3] {
    if pct >= 80.0 {
        RED
    } else if pct >= 50.0 {
        AMBER
    } else {
        BLUE
    }
}

/// Opacity of the filled arc when the reading is over an hour old: still
/// readable, but visibly not live.
const STALE_ALPHA: u8 = 110;

/// Renders a `size`×`size` RGBA ring. `pct` of the ring, clockwise from
/// 12 o'clock, is drawn in the level color (faded when `stale`); the
/// remainder is the track. `None` draws only the track (no data yet).
pub fn ring_icon(size: u32, pct: Option<f64>, stale: bool) -> Image<'static> {
    const SS: u32 = 4; // supersampling per axis
    let s = size as f64;
    let center = s / 2.0;
    let r_out = center - 0.5;
    let r_in = r_out - (s * 0.28).max(2.0);
    let frac = pct.map(|p| (p / 100.0).clamp(0.0, 1.0));
    let fill = pct.map(level_color);

    let mut px = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (mut rgb, mut alpha) = ([0f64; 3], 0f64);
            for sy in 0..SS {
                for sx in 0..SS {
                    let fx = x as f64 + (sx as f64 + 0.5) / SS as f64 - center;
                    let fy = y as f64 + (sy as f64 + 0.5) / SS as f64 - center;
                    let d = (fx * fx + fy * fy).sqrt();
                    if d < r_in || d > r_out {
                        continue;
                    }
                    // Angle from 12 o'clock, clockwise, as a fraction of a turn.
                    let mut a = fx.atan2(-fy);
                    if a < 0.0 {
                        a += TAU;
                    }
                    let (c, al) = match (fill, frac) {
                        (Some(c), Some(f)) if a / TAU < f => (c, if stale { STALE_ALPHA } else { 255 }),
                        _ => TRACK,
                    };
                    let al = al as f64;
                    for i in 0..3 {
                        rgb[i] += c[i] as f64 * al;
                    }
                    alpha += al;
                }
            }
            let samples = (SS * SS) as f64;
            if alpha > 0.0 {
                px.extend(rgb.map(|v| (v / alpha).round() as u8));
                px.push((alpha / samples).round() as u8);
            } else {
                px.extend([0, 0, 0, 0]);
            }
        }
    }
    Image::new_owned(px, size, size)
}

/// "1h 12m", "2d 3h", "now"
pub fn fmt_until(secs: i64) -> String {
    if secs <= 0 {
        return "now".into();
    }
    let m = secs / 60;
    match m {
        m if m >= 1440 => format!("{}d {}h", m / 1440, (m % 1440) / 60),
        m if m >= 60 => format!("{}h {}m", m / 60, m % 60),
        m => format!("{}m", m.max(1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_has_transparent_center_and_colored_top_when_filled() {
        let size = 32;
        let img = ring_icon(size, Some(30.0), false);
        let px = |x: u32, y: u32| {
            let i = ((y * size + x) * 4) as usize;
            &img.rgba()[i..i + 4]
        };
        assert_eq!(px(16, 16)[3], 0, "center is transparent");
        // Just right of 12 o'clock is inside the filled 30% (blue).
        assert_eq!(&px(18, 2)[..3], &BLUE);
        // Just left of 12 o'clock is the track.
        assert_eq!(&px(13, 2)[..3], &TRACK.0);
        assert_eq!(img.width(), size);
        let faded = ring_icon(size, Some(30.0), true);
        assert!(
            faded.rgba()[((2 * size + 18) * 4 + 3) as usize] < 255,
            "stale arc is faded"
        );
    }

    #[test]
    fn level_colors_and_countdown_format() {
        assert_eq!(level_color(10.0), BLUE);
        assert_eq!(level_color(50.0), AMBER);
        assert_eq!(level_color(80.0), RED);
        assert_eq!(fmt_until(0), "now");
        assert_eq!(fmt_until(59), "1m");
        assert_eq!(fmt_until(3600 + 120), "1h 2m");
        assert_eq!(fmt_until(86400 * 2 + 3600 * 3), "2d 3h");
    }
}

//! Orientation, alignment and saving. The screen and the saved files use the
//! same mappings, so a snapshot matches what was shown.
use std::{
    fs::{self, File},
    io::BufWriter,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use eframe::egui::{Color32, ColorImage, Pos2, Vec2, emath::Rot2, pos2, vec2};
use serde::{Deserialize, Serialize};
use windows::Win32::System::SystemInformation::GetLocalTime;

/// Quarter turns clockwise, then an optional left-right mirror.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Orientation {
    turns: u8,
    pub mirror: bool,
}

impl Orientation {
    /// Turns the picture clockwise as seen on screen, mirrored or not.
    pub fn rotate(&mut self) {
        self.turns = (self.turns + if self.mirror { 3 } else { 1 }) % 4;
    }

    pub fn size(self, [w, h]: [usize; 2]) -> Vec2 {
        if self.turns % 2 == 1 {
            vec2(h as f32, w as f32)
        } else {
            vec2(w as f32, h as f32)
        }
    }

    /// Maps a displayed position (0..1) to its position in the camera image.
    pub fn source(self, p: Pos2) -> Pos2 {
        let x = if self.mirror { 1.0 - p.x } else { p.x };
        match self.turns % 4 {
            0 => pos2(x, p.y),
            1 => pos2(p.y, 1.0 - x),
            2 => pos2(1.0 - x, 1.0 - p.y),
            _ => pos2(1.0 - p.y, x),
        }
    }
}

/// Where B sits over A, relative to being centered and fitted to it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alignment {
    /// Fraction of A's width, so it does not depend on the resolution.
    pub offset: [f32; 2],
    pub scale: f32,
    pub degrees: f32,
}

impl Default for Alignment {
    fn default() -> Self {
        Self {
            offset: [0.0, 0.0],
            scale: 1.0,
            degrees: 0.0,
        }
    }
}

pub fn fit(inner: Vec2, outer: Vec2) -> f32 {
    (outer.x / inner.x).min(outer.y / inner.y)
}

impl Alignment {
    fn rotation(self) -> Rot2 {
        Rot2::from_angle(self.degrees.to_radians())
    }

    /// Maps a position in B (0..1) to a position on A (0..1).
    pub fn place(self, p: Pos2, b: Vec2, a: Vec2) -> Pos2 {
        let from_center = (p - pos2(0.5, 0.5)) * b * (self.scale * fit(b, a));
        let on_a = self.rotation() * from_center + Vec2::from(self.offset) * a.x;
        pos2(0.5, 0.5) + on_a / a
    }

    /// The reverse of `place`.
    pub fn unplace(self, p: Pos2, b: Vec2, a: Vec2) -> Pos2 {
        let on_a = (p - pos2(0.5, 0.5)) * a - Vec2::from(self.offset) * a.x;
        let from_center = self.rotation().inverse() * on_a / (self.scale * fit(b, a));
        pos2(0.5, 0.5) + from_center / b
    }

    /// The same physical alignment once A and B have traded places.
    pub fn swapped(self, b: Vec2, a: Vec2) -> Self {
        let scale = self.scale * fit(b, a);
        let offset = self.rotation().inverse() * (Vec2::from(self.offset) * -a.x) / scale / b.x;
        Self {
            offset: offset.into(),
            scale: 1.0 / (scale * fit(a, b)),
            degrees: -self.degrees,
        }
    }
}

/// Which microscope is visible at a position on A (0..1).
#[derive(Clone, Copy, Debug)]
pub enum Mix {
    /// A is left of this position, B is right of it.
    LeftRight(f32),
    /// A is above this position, B is below it.
    TopBottom(f32),
    /// Amount of B everywhere.
    Blend(f32),
}

fn sample(image: &ColorImage, p: Pos2) -> [f32; 3] {
    let [w, h] = image.size;
    let x = (p.x * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
    let y = (p.y * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x.fract(), y.fract());
    let at = |x: usize, y: usize| image.pixels[y * w + x];
    let corners = [at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1)];
    [0, 1, 2].map(|c| {
        let v = corners.map(|p| p[c] as f32);
        (v[0] * (1.0 - fx) + v[1] * fx) * (1.0 - fy) + (v[2] * (1.0 - fx) + v[3] * fx) * fy
    })
}

fn render(size: Vec2, mut color: impl FnMut(Pos2) -> [f32; 3]) -> ColorImage {
    let (w, h) = (size.x as usize, size.y as usize);
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let p = pos2((x as f32 + 0.5) / size.x, (y as f32 + 0.5) / size.y);
            let [r, g, b] = color(p).map(|c| c.round() as u8);
            pixels.push(Color32::from_rgb(r, g, b));
        }
    }
    ColorImage {
        size: [w, h],
        pixels,
    }
}

/// Stretches or flattens each color around its average, which keeps the
/// overall brightness and tint of the picture.
pub fn with_contrast(image: &ColorImage, contrast: f32) -> ColorImage {
    let mut sums = [0u64; 3];
    for p in &image.pixels {
        for (sum, v) in sums.iter_mut().zip([p.r(), p.g(), p.b()]) {
            *sum += v as u64;
        }
    }
    let count = image.pixels.len().max(1) as f32;
    let [r, g, b] = sums.map(|sum| {
        let mean = sum as f32 / count;
        std::array::from_fn::<u8, 256, _>(|v| (mean + (v as f32 - mean) * contrast).round() as u8)
    });
    let adjust = |p: &Color32| {
        let [pr, pg, pb] = [p.r(), p.g(), p.b()].map(usize::from);
        Color32::from_rgb(r[pr], g[pg], b[pb])
    };
    ColorImage {
        size: image.size,
        pixels: image.pixels.iter().map(adjust).collect(),
    }
}

pub fn oriented(image: &ColorImage, orientation: Orientation) -> ColorImage {
    render(orientation.size(image.size), |p| {
        sample(image, orientation.source(p))
    })
}

pub fn combined(
    (a, a_turn): (&ColorImage, Orientation),
    (b, b_turn): (&ColorImage, Orientation),
    alignment: Alignment,
    mix: Mix,
    // How much of the hidden picture shows through a split; 0 hides it.
    onion: f32,
) -> ColorImage {
    let (a_size, b_size) = (a_turn.size(a.size), b_turn.size(b.size));
    render(a_size, |p| {
        let side = |shows_b| if shows_b { 1.0 - onion } else { onion };
        let amount = match mix {
            Mix::LeftRight(x) => side(p.x >= x),
            Mix::TopBottom(y) => side(p.y >= y),
            Mix::Blend(amount) => amount,
        };
        let see_through = onion > 0.0 || matches!(mix, Mix::Blend(_));
        let on_b = alignment.unplace(p, b_size, a_size);
        let covered = (0.0..=1.0).contains(&on_b.x) && (0.0..=1.0).contains(&on_b.y);
        match covered {
            // Beyond B's edge A shows through, unless the split is opaque.
            false if see_through => sample(a, a_turn.source(p)),
            _ if amount == 0.0 => sample(a, a_turn.source(p)),
            false => [0.0; 3],
            true => {
                let front = sample(b, b_turn.source(on_b));
                if amount == 1.0 {
                    return front;
                }
                let back = sample(a, a_turn.source(p));
                [0, 1, 2].map(|c| back[c] * (1.0 - amount) + front[c] * amount)
            }
        }
    })
}

pub fn folder() -> PathBuf {
    dirs::picture_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_default()
        .join("Microcapture")
}

/// A date-stamped file name that Windows accepts, whatever the scope is called.
pub fn file_name(label: &str) -> String {
    let t = unsafe { GetLocalTime() };
    let label: String = label
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .take(80)
        .collect();
    format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}-{:03}_{label}.png",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

pub fn save(image: &ColorImage, path: &Path) -> Result<()> {
    fs::create_dir_all(path.parent().context("No folder for pictures")?)?;
    let file = File::create_new(path)?;
    let [w, h] = image.size.map(|n| n as u32);
    let mut encoder = png::Encoder::new(BufWriter::new(file), w, h);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    let rgb: Vec<u8> = image
        .pixels
        .iter()
        .flat_map(|p| [p.r(), p.g(), p.b()])
        .collect();
    writer.write_image_data(&rgb)?;
    writer.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(size: [usize; 2], values: &[u8]) -> ColorImage {
        ColorImage {
            size,
            pixels: values.iter().map(|&v| Color32::from_gray(v)).collect(),
        }
    }

    fn values(image: &ColorImage) -> Vec<u8> {
        image.pixels.iter().map(|p| p.r()).collect()
    }

    #[test]
    fn rotates_clockwise_and_mirrors_as_displayed() {
        // 1 2 3
        // 4 5 6
        let image = picture([3, 2], &[1, 2, 3, 4, 5, 6]);
        let mut turn = Orientation::default();
        turn.rotate();
        let turned = oriented(&image, turn);
        assert_eq!(turned.size, [2, 3]);
        assert_eq!(values(&turned), [4, 1, 5, 2, 6, 3]);
        turn.mirror = true;
        assert_eq!(values(&oriented(&image, turn)), [1, 4, 2, 5, 3, 6]);
        // Still clockwise on screen when mirrored.
        turn.rotate();
        assert_eq!(values(&oriented(&image, turn)), [3, 2, 1, 6, 5, 4]);
    }

    #[test]
    fn splits_put_a_first() {
        let (a, b) = (picture([4, 2], &[10; 8]), picture([4, 2], &[20; 8]));
        let up = Orientation::default();
        let mix = |mix| {
            values(&combined(
                (&a, up),
                (&b, up),
                Alignment::default(),
                mix,
                0.0,
            ))
        };
        assert_eq!(mix(Mix::LeftRight(0.25)), [10, 20, 20, 20, 10, 20, 20, 20]);
        assert_eq!(mix(Mix::TopBottom(0.5)), [10, 10, 10, 10, 20, 20, 20, 20]);
        assert_eq!(mix(Mix::Blend(0.5)), [15; 8]);
        assert_eq!(mix(Mix::LeftRight(1.0)), [10; 8]);
        assert_eq!(mix(Mix::LeftRight(0.0)), [20; 8]);
    }

    #[test]
    fn contrast_spreads_around_the_average() {
        let image = picture([4, 1], &[90, 110, 100, 100]);
        assert_eq!(values(&with_contrast(&image, 1.0)), values(&image));
        assert_eq!(values(&with_contrast(&image, 3.0)), [70, 130, 100, 100]);
        assert_eq!(values(&with_contrast(&image, 0.5)), [95, 105, 100, 100]);
        assert_eq!(values(&with_contrast(&image, 50.0)), [0, 255, 100, 100]);
    }

    #[test]
    fn onion_skin_shows_the_hidden_picture_faintly() {
        let (a, b) = (picture([4, 1], &[100; 4]), picture([4, 1], &[200; 4]));
        let up = Orientation::default();
        let mix =
            |alignment, mix, onion| values(&combined((&a, up), (&b, up), alignment, mix, onion));
        let centered = Alignment::default();
        let half = Mix::LeftRight(0.5);
        assert_eq!(mix(centered, half, 0.2), [120, 120, 180, 180]);
        assert_eq!(mix(centered, half, 0.5), [150; 4]);
        assert_eq!(mix(centered, half, 0.0), [100, 100, 200, 200]);
        assert_eq!(mix(centered, half, 1.0), [200, 200, 100, 100]);
        // Beyond B's edge an onion skin shows A, where a plain split is empty.
        let moved = Alignment {
            offset: [-0.25, 0.0],
            ..centered
        };
        assert_eq!(mix(moved, half, 0.2), [120, 120, 180, 100]);
        assert_eq!(mix(moved, half, 0.0), [100, 100, 200, 0]);
    }

    #[test]
    fn alignment_inverts_and_survives_a_swap() {
        let alignment = Alignment {
            offset: [0.1, -0.2],
            scale: 1.3,
            degrees: 25.0,
        };
        let (a, b) = (vec2(1280.0, 960.0), vec2(600.0, 800.0));
        let p = pos2(0.2, 0.9);
        let on_a = alignment.place(p, b, a);
        assert!((alignment.unplace(on_a, b, a) - p).length() < 1e-4);
        // Placing A over B must undo placing B over A.
        let back = alignment.swapped(b, a).place(on_a, a, b);
        assert!((back - p).length() < 1e-4, "{back:?}");
    }

    #[test]
    fn saves_a_readable_png() {
        let path = std::env::temp_dir().join(file_name("test: A/B"));
        save(&picture([2, 1], &[7, 9]), &path).unwrap();
        let mut reader = png::Decoder::new(std::io::BufReader::new(File::open(&path).unwrap()))
            .read_info()
            .unwrap();
        let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut bytes).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(bytes, [7, 7, 7, 9, 9, 9]);
    }
}

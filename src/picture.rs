//! Orientation, alignment and saving. The screen and the saved files use the
//! same mappings, so a snapshot matches what was shown.
use std::{
    fs::{self, File},
    io::BufWriter,
    path::{Path, PathBuf},
};

use crate::theme::colors;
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

    /// The reverse of `source`.
    pub fn shown(self, q: Pos2) -> Pos2 {
        let p = match self.turns % 4 {
            0 => q,
            1 => pos2(1.0 - q.y, q.x),
            2 => pos2(1.0 - q.x, 1.0 - q.y),
            _ => pos2(q.y, 1.0 - q.x),
        };
        pos2(if self.mirror { 1.0 - p.x } else { p.x }, p.y)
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

    /// Resizes and turns B about a point on A, given relative to the middle
    /// of A in widths of A.
    pub fn about(self, point: Vec2, by: f32, degrees: f32) -> Self {
        let scale = (self.scale * by).clamp(0.05, 20.0);
        let by = scale / self.scale;
        let turn = Rot2::from_angle(degrees.to_radians());
        let offset = point + turn * (Vec2::from(self.offset) - point) * by;
        Self {
            offset: offset.into(),
            scale,
            degrees: upright(self.degrees + degrees),
        }
    }

    /// Keeps B in place on A when A is turned clockwise. `a` is A before.
    pub fn with_a_turned(self, b: Vec2, a: Vec2) -> Self {
        let turned = vec2(a.y, a.x);
        let offset = Vec2::from(self.offset) * a.x / turned.x;
        Self {
            offset: [-offset.y, offset.x],
            scale: self.scale * fit(b, a) / fit(b, turned),
            degrees: upright(self.degrees + 90.0),
        }
    }

    /// Keeps B in place on A when B is turned clockwise. `b` is B before.
    pub fn with_b_turned(self, b: Vec2, a: Vec2) -> Self {
        Self {
            scale: self.scale * fit(b, a) / fit(vec2(b.y, b.x), a),
            degrees: upright(self.degrees - 90.0),
            ..self
        }
    }

    /// Part of the way to another alignment, the short way around.
    pub fn toward(self, other: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            offset: [0, 1].map(|i| mix(self.offset[i], other.offset[i])),
            scale: mix(self.scale.ln(), other.scale.ln()).exp(),
            degrees: self.degrees + upright(other.degrees - self.degrees) * t,
        }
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

/// The same angle between -180 and 180.
fn upright(degrees: f32) -> f32 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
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

fn plain(color: Color32) -> [f32; 3] {
    [color.r(), color.g(), color.b()].map(f32::from)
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
    let beyond = plain(colors().backdrop);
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
            false => beyond,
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

/// The space between A and B when they are next to each other.
pub const BETWEEN: f32 = 12.0;

/// A and B next to each other, equally tall. Also returns where B starts.
pub fn side_by_side(
    (a, a_turn): (&ColorImage, Orientation),
    (b, b_turn): (&ColorImage, Orientation),
) -> (ColorImage, usize) {
    let (a_size, b_size) = (a_turn.size(a.size), b_turn.size(b.size));
    let height = a_size.y.max(b_size.y);
    let widths = [a_size, b_size].map(|s| (s.x * height / s.y).round());
    let total = vec2(widths[0] + BETWEEN + widths[1], height);
    let between = plain(colors().panel);
    let image = render(total, |p| {
        let x = p.x * total.x;
        if x < widths[0] {
            sample(a, a_turn.source(pos2(x / widths[0], p.y)))
        } else if x >= widths[0] + BETWEEN {
            let x = x - widths[0] - BETWEEN;
            sample(b, b_turn.source(pos2(x / widths[1], p.y)))
        } else {
            between
        }
    });
    (image, (widths[0] + BETWEEN) as usize)
}

/// A small copy for a preview, at most `longest` pixels on a side.
pub fn thumbnail(image: &ColorImage, longest: f32) -> ColorImage {
    let size = vec2(image.size[0] as f32, image.size[1] as f32);
    let size = size * (longest / size.max_elem()).min(1.0);
    render(size, |p| {
        // Averaging a few samples keeps thin lines from flickering away.
        let mut sum = [0.0; 3];
        for i in 0..9 {
            let step = vec2((i % 3) as f32 - 1.0, (i / 3) as f32 - 1.0) / 3.0;
            let c = sample(image, p + step / size);
            (0..3).for_each(|k| sum[k] += c[k] / 9.0);
        }
        sum
    })
}

/// What a saved picture says about itself, so it can be opened again as it was.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Notes {
    /// What its whole width shows, in millimeters.
    pub wide_mm: Option<f32>,
    /// How high it is without the caption below it.
    pub height: Option<usize>,
}

const WIDE: &str = "Microcapture width in mm";
const HIGH: &str = "Microcapture height without caption";

fn notes(path: &Path) -> Option<Notes> {
    let file = std::io::BufReader::new(File::open(path).ok()?);
    let reader = png::Decoder::new(file).read_info().ok()?;
    let texts = &reader.info().uncompressed_latin1_text;
    let find = |key: &str| Some(texts.iter().find(|t| t.keyword == key)?.text.clone());
    Some(Notes {
        wide_mm: find(WIDE)
            .and_then(|t| t.parse().ok())
            .filter(|mm: &f32| mm.is_finite() && *mm > 0.0),
        height: find(HIGH).and_then(|t| t.parse().ok()),
    })
}

/// Opens a picture, without its caption if it has one.
pub fn load(path: &Path) -> Result<(ColorImage, Notes)> {
    let image = image::ImageReader::open(path)
        .and_then(|reader| reader.with_guessed_format())
        .context("The file could not be read")?
        .decode()
        .map_err(|_| {
            anyhow::anyhow!("The file is damaged or not a picture. Try a PNG or JPEG file.")
        })?
        .into_rgb8();
    let mut size = [image.width() as usize, image.height() as usize];
    anyhow::ensure!(
        size[0] >= 16 && size[1] >= 16,
        "The picture is too small to show."
    );
    let notes = notes(path).unwrap_or_default();
    size[1] = notes.height.map_or(size[1], |h| h.clamp(16, size[1]));
    let pixels = &image.as_raw()[..size[0] * size[1] * 3];
    Ok((ColorImage::from_rgb(size, pixels), notes))
}

pub fn folder() -> PathBuf {
    dirs::picture_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_default()
        .join("Microcapture")
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub fn date() -> String {
    let t = unsafe { GetLocalTime() };
    let month = MONTHS[(t.wMonth as usize).clamp(1, 12) - 1];
    format!(
        "{} {month} {}, {:02}:{:02}",
        t.wDay, t.wYear, t.wHour, t.wMinute
    )
}

/// A date-stamped file name that Windows accepts, whatever the scope is called.
/// Each part is kept short on its own, so the last one is never lost.
pub fn file_name(parts: &[String]) -> String {
    let t = unsafe { GetLocalTime() };
    // Windows programs get into trouble with paths beyond 260 letters.
    let most = if parts.len() > 2 { 60 } else { 80 };
    let tidy = |part: &String| {
        let words = part.split(|c: char| !c.is_alphanumeric());
        let words: Vec<_> = words.filter(|w| !w.is_empty()).collect();
        let part: String = words.join("-").chars().take(most).collect();
        part.trim_matches('-').to_owned()
    };
    let label = parts.iter().map(tidy).collect::<Vec<_>>().join("_");
    format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}-{:03}_{label}.png",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

/// What to call a picture from disk. The ones saved here say more than their
/// file name, which starts with the time down to the millisecond.
pub fn title(stem: &str) -> String {
    let parts: Vec<&str> = stem.split('_').collect();
    let [date, time, about @ ..] = &parts[..] else {
        return stem.into();
    };
    let numbers =
        |text: &str| -> Option<Vec<usize>> { text.split('-').map(|n| n.parse().ok()).collect() };
    let (Some(date), Some(time)) = (numbers(date), numbers(time)) else {
        return stem.into();
    };
    let (&[_, month, day], &[hour, minute, ..], [_, ..]) = (&date[..], &time[..], about) else {
        return stem.into();
    };
    let about = match about {
        ["A" | "B", name] => name.to_string(),
        _ => about.join(" "),
    };
    let month = MONTHS[month.clamp(1, 12) - 1];
    format!(
        "{} · {day} {month}, {hour:02}:{minute:02}",
        about.replace('-', " ")
    )
}

#[cfg(test)]
pub fn save(image: &ColorImage, path: &Path) -> Result<()> {
    save_with(image, path, Notes::default())
}

pub fn save_with(image: &ColorImage, path: &Path, notes: Notes) -> Result<()> {
    fs::create_dir_all(path.parent().context("No folder for pictures")?)?;
    let file = File::create_new(path)?;
    let [w, h] = image.size.map(|n| n as u32);
    let mut encoder = png::Encoder::new(BufWriter::new(file), w, h);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    if let Some(mm) = notes.wide_mm {
        encoder.add_text_chunk(WIDE.into(), mm.to_string())?;
    }
    if let Some(height) = notes.height {
        encoder.add_text_chunk(HIGH.into(), height.to_string())?;
    }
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

    #[test]
    fn saved_pictures_get_readable_titles() {
        assert_eq!(
            title("2026-12-28_16-23-05-123_A_Questioned-note"),
            "Questioned note · 28 Dec, 16:23"
        );
        assert_eq!(title("holiday_photo_3"), "holiday_photo_3");
        assert_eq!(title("note"), "note");
        let name = file_name(&["Compare".into(), "a/b?".into(), "x".repeat(99)]);
        assert!(!file_name(&["a -- b".into()]).contains("--"));
        assert!(name.ends_with(&format!("_Compare_a-b_{}.png", "x".repeat(60))));
    }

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
    fn positions_go_to_the_camera_image_and_back() {
        for i in 0..8 {
            let turn = Orientation {
                turns: i % 4,
                mirror: i >= 4,
            };
            let p = pos2(0.2, 0.7);
            assert!((turn.shown(turn.source(p)) - p).length() < 1e-6, "{turn:?}");
        }
    }

    #[test]
    fn turning_a_picture_keeps_the_alignment() {
        let start = Alignment {
            offset: [0.1, -0.2],
            scale: 0.8,
            degrees: 130.0,
        };
        let (a, b) = (vec2(1280.0, 960.0), vec2(600.0, 800.0));
        let mut quarter = Orientation::default();
        quarter.rotate();
        let turned = |v: Vec2| vec2(v.y, v.x);
        for p in [pos2(0.1, 0.2), pos2(0.9, 0.6)] {
            let before = start.place(p, b, a);
            let now = start.with_a_turned(b, a).place(p, b, turned(a));
            assert!((quarter.source(now) - before).length() < 1e-4);
            let shown = quarter.shown(p);
            let now = start.with_b_turned(b, a).place(shown, turned(b), a);
            assert!((now - before).length() < 1e-4);
        }
    }

    #[test]
    fn resizing_about_a_point_leaves_it_in_place() {
        let start = Alignment {
            offset: [0.1, -0.2],
            scale: 0.8,
            degrees: 170.0,
        };
        let (a, b) = (vec2(1280.0, 960.0), vec2(800.0, 600.0));
        let p = pos2(0.3, 0.6);
        let on_a = (start.place(p, b, a) - pos2(0.5, 0.5)) * a / a.x;
        let moved = start.about(on_a, 1.5, 40.0);
        assert!((moved.place(p, b, a) - start.place(p, b, a)).length() < 1e-4);
        assert!((moved.degrees + 150.0).abs() < 1e-3);
        // Halfway from 170 to -150 is 190, not 10.
        let half = start.toward(moved, 0.5);
        assert!((half.degrees - 190.0).abs() < 1e-3);
        assert_eq!(start.toward(moved, 0.0), start);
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
        let empty = colors().backdrop.r();
        assert_eq!(mix(moved, half, 0.0), [100, 100, 200, empty]);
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
        let path = std::env::temp_dir().join(file_name(&["test: A/B".into()]));
        save(&picture([2, 1], &[7, 9]), &path).unwrap();
        let mut reader = png::Decoder::new(std::io::BufReader::new(File::open(&path).unwrap()))
            .read_info()
            .unwrap();
        let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut bytes).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(bytes, [7, 7, 7, 9, 9, 9]);
    }

    #[test]
    fn opens_its_own_pictures_without_the_caption() {
        let path = std::env::temp_dir().join(file_name(&["notes".into()]));
        let told = Notes {
            wide_mm: Some(2.5),
            height: Some(20),
        };
        let image = ColorImage::new([16, 30], Color32::RED);
        save_with(&image, &path, told).unwrap();
        let (image, notes) = load(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(notes, told);
        assert_eq!(image.size, [16, 20]);
    }
}

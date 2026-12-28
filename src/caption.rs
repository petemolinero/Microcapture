//! Writes on saved pictures what they show, so they still make sense later.
use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use eframe::egui::{Color32, ColorImage, Pos2, Rect, Vec2, pos2, vec2};

use crate::{
    picture::Mix,
    theme::{COLORS, INK, LETTERS, colors},
};

/// What to write below, and on, a saved picture.
pub struct Caption {
    /// Which picture comes first, from the left or the top.
    pub order: [usize; 2],
    pub names: [String; 2],
    pub details: String,
    /// Where to mark the pictures as A and B, in pixels.
    pub marks: [Option<Pos2>; 2],
    /// Where one picture ends and the other begins.
    pub divider: Option<Mix>,
    /// Scale bars: their length in pixels, what it stands for, and the right
    /// edge of their picture.
    pub scales: Vec<(f32, String, f32)>,
    /// Where the second picture starts, if they are next to each other.
    pub second: Option<f32>,
}

struct Canvas {
    image: ColorImage,
}

impl Canvas {
    fn mix(&mut self, x: i32, y: i32, color: Color32, amount: f32) {
        let [w, h] = self.image.size;
        if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
            return;
        }
        let pixel = &mut self.image.pixels[y as usize * w + x as usize];
        *pixel = pixel.lerp_to_gamma(color, amount.clamp(0.0, 1.0));
    }

    fn fill(&mut self, rect: Rect, radius: f32, color: Color32, amount: f32) {
        let inner = rect.shrink(radius);
        for y in rect.min.y.floor() as i32..rect.max.y.ceil() as i32 {
            for x in rect.min.x.floor() as i32..rect.max.x.ceil() as i32 {
                let p = pos2(x as f32 + 0.5, y as f32 + 0.5);
                // How far outside the shape, or how far inside if negative.
                let from_edge = (p - inner.center()).abs() - inner.size() / 2.0;
                let outside =
                    from_edge.max(Vec2::ZERO).length() + from_edge.max_elem().min(0.0) - radius;
                self.mix(x, y, color, amount * (0.5 - outside).clamp(0.0, 1.0));
            }
        }
    }

    /// Returns where the text ends. `y` is the middle of the line.
    fn text(&mut self, font: &FontVec, size: f32, at: Pos2, text: &str, color: Color32) -> f32 {
        let scaled = font.as_scaled(PxScale::from(size));
        let base = at.y + (scaled.ascent() + scaled.descent()) / 2.0;
        let mut x = at.x;
        for c in text.chars() {
            let glyph = scaled.scaled_glyph(c);
            let advance = scaled.h_advance(glyph.id);
            let glyph = glyph.id.with_scale_and_position(size, point(x, base));
            if let Some(outline) = font.outline_glyph(glyph) {
                let from = outline.px_bounds().min;
                outline.draw(|dx, dy, cover| {
                    let (x, y) = (from.x as i32 + dx as i32, from.y as i32 + dy as i32);
                    self.mix(x, y, color, cover);
                });
            }
            x += advance;
        }
        x
    }

    fn badge(&mut self, font: &FontVec, rect: Rect, slot: usize) {
        self.fill(rect, rect.height() * 0.2, COLORS[slot], 1.0);
        let size = rect.height() * 0.8;
        let width = width(font, size, LETTERS[slot]);
        let at = pos2(rect.center().x - width / 2.0, rect.center().y);
        self.text(font, size, at, LETTERS[slot], INK);
    }
}

fn width(font: &FontVec, size: f32, text: &str) -> f32 {
    let font = font.as_scaled(PxScale::from(size));
    text.chars().map(|c| font.h_advance(font.glyph_id(c))).sum()
}

/// Cuts a text that is too wide.
fn fitted(font: &FontVec, size: f32, text: &str, most: f32) -> String {
    if width(font, size, text) <= most {
        return text.into();
    }
    let mut short: String = text.into();
    while !short.is_empty() && width(font, size, &short) + width(font, size, "…") > most {
        short.pop();
    }
    short.trim_end().to_owned() + "…"
}

pub fn add(image: ColorImage, caption: &Caption) -> ColorImage {
    let load = |file: &str| {
        let bytes = std::fs::read(format!(r"C:\Windows\Fonts\{file}")).ok()?;
        FontVec::try_from_vec(bytes).ok()
    };
    let (Some(font), Some(strong)) = (load("segoeui.ttf"), load("seguisb.ttf")) else {
        return image;
    };
    let [w, h] = image.size;
    let unit = (w.min(h) as f32 / 40.0).clamp(14.0, 40.0);
    let strip = (unit * 4.2).round() as usize;
    let mut pixels = image.pixels;
    pixels.resize(w * (h + strip), colors().panel);
    let mut canvas = Canvas {
        image: ColorImage {
            size: [w, h + strip],
            pixels,
        },
    };
    let (wide, high) = (w as f32, h as f32);

    let line = (unit * 0.12).max(2.0);
    let whole = Rect::from_min_size(Pos2::ZERO, vec2(wide, high));
    let split = match caption.divider {
        Some(Mix::LeftRight(x)) => Some(Rect::from_center_size(
            pos2(x * wide, high / 2.0),
            vec2(line, high),
        )),
        Some(Mix::TopBottom(y)) => Some(Rect::from_center_size(
            pos2(wide / 2.0, y * high),
            vec2(wide, line),
        )),
        _ => None,
    };
    if let Some(split) = split.filter(|s| whole.shrink(line).contains(s.center())) {
        let shade = split.expand(line * 0.6).intersect(whole);
        canvas.fill(shade, 0.0, Color32::BLACK, 0.35);
        canvas.fill(split.intersect(whole), 0.0, Color32::WHITE, 1.0);
    }
    for (slot, at) in caption.marks.iter().enumerate() {
        if let Some(at) = at {
            let mark = Rect::from_min_size(*at, vec2(unit * 1.7, unit * 1.7));
            canvas.badge(&strong, mark, slot);
        }
    }
    for (length, text, edge) in &caption.scales {
        let size = unit * 0.95;
        let text_width = width(&strong, size, text);
        let right = edge - unit;
        let middle = right - length.max(text_width) / 2.0;
        let bottom = high - unit;
        let back = Rect::from_min_max(
            pos2(
                middle - length.max(text_width) / 2.0 - unit * 0.5,
                bottom - unit * 1.9,
            ),
            pos2(right + unit * 0.5, bottom + unit * 0.5),
        );
        canvas.fill(back, unit * 0.3, Color32::BLACK, 0.6);
        let bar = Rect::from_center_size(pos2(middle, bottom), vec2(*length, unit * 0.22));
        canvas.fill(bar, 0.0, Color32::WHITE, 1.0);
        let at = pos2(middle - text_width / 2.0, bottom - unit * 0.95);
        canvas.text(&strong, size, at, text, Color32::WHITE);
    }

    // First line: which picture is which. Second line: how it was made.
    let mut x = unit;
    let y = high + unit * 1.35;
    let most = wide / 2.0 - unit * 3.4;
    for (i, slot) in caption.order.into_iter().enumerate() {
        if let (1, Some(start)) = (i, caption.second) {
            x = start + unit;
        }
        let size = unit * 1.45;
        let mark = Rect::from_min_size(pos2(x, y - size / 2.0), vec2(size, size));
        canvas.badge(&strong, mark, slot);
        let name = fitted(&strong, unit * 1.15, &caption.names[slot], most);
        let at = pos2(mark.max.x + unit * 0.5, y);
        x = canvas.text(&strong, unit * 1.15, at, &name, colors().bold) + unit * 1.4;
    }
    let details = fitted(&font, unit * 0.95, &caption.details, wide - unit * 2.0);
    let at = pos2(unit, high + unit * 3.05);
    canvas.text(&font, unit * 0.95, at, &details, colors().weak);
    canvas.image
}

/// A round length for a scale bar about `target` pixels long. `mm` is what one
/// pixel shows. Returns its length in pixels and what to call it.
pub fn scale_bar(mm: f32, target: f32) -> (f32, String) {
    let most = mm * target * 1.4;
    let power = 10f32.powf(most.log10().floor());
    let length = [5.0, 2.0, 1.0]
        .map(|n| n * power)
        .into_iter()
        .find(|n| *n <= most)
        .unwrap_or(power);
    (length / mm, length_text(length))
}

/// A length as people write it.
pub fn length_text(mm: f32) -> String {
    let (value, unit) = if mm < 0.0995 {
        (mm * 1000.0, "µm")
    } else {
        (mm, "mm")
    };
    let digits = (2 - value.max(1e-6).log10().floor() as i32).clamp(0, 3) as usize;
    let text = format!("{value:.digits$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        &text
    };
    format!("{text} {unit}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_read_naturally() {
        for (mm, text) in [
            (0.05, "50 µm"),
            (0.5, "0.5 mm"),
            (2.0, "2 mm"),
            (12.34, "12.3 mm"),
            (123.4, "123 mm"),
            (0.0123, "12.3 µm"),
        ] {
            assert_eq!(length_text(mm), text);
        }
    }

    #[test]
    fn scale_bars_have_round_lengths() {
        for (mm, text) in [(0.01, "1 mm"), (0.002, "0.2 mm"), (0.0004, "50 µm")] {
            let (pixels, name) = scale_bar(mm, 100.0);
            assert_eq!(name, text);
            assert!((50.0..=140.0).contains(&pixels), "{pixels}");
        }
    }

    #[test]
    fn captions_add_a_strip_and_leave_the_rest_alone() {
        let image = ColorImage::new([400, 300], Color32::from_rgb(200, 100, 50));
        let caption = Caption {
            order: [0, 1],
            names: ["Left one".into(), "A very long name ".repeat(9)],
            details: "Left / right".into(),
            marks: [None, None],
            divider: None,
            scales: vec![(80.0, "1 mm".into(), 400.0)],
            second: None,
        };
        let out = add(image, &caption);
        assert_eq!(out.size[0], 400);
        assert!(out.size[1] > 330);
        let same = |p: &Color32| *p == Color32::from_rgb(200, 100, 50);
        assert!(out.pixels[..400 * 200].iter().all(same));
        // The bar itself is white, on a plate that lets the picture through.
        assert!(out.pixels.contains(&Color32::WHITE));
        assert!(!out.pixels.contains(&Color32::BLACK));
        assert!(!out.pixels[400 * 300..].iter().any(same));
    }
}

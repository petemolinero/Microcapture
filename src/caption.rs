//! Writes on saved pictures what they show, so they still make sense later.
use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use eframe::egui::{Color32, ColorImage, Pos2, Rect, Vec2, pos2, vec2};

use crate::{
    picture::Mix,
    theme::{COLORS, INK, LETTERS, colors},
    view,
};

/// A measured line on a saved picture, in pixels.
pub struct Line {
    pub ends: [Pos2; 2],
    pub text: String,
    pub slot: usize,
    /// Where its picture shows.
    pub area: Rect,
}

/// What to write below, and on, a saved picture.
pub struct Caption {
    /// Which pictures it shows, from the left or the top.
    pub order: Vec<usize>,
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
    /// A scale bar below the picture instead of on it.
    pub scale_below: Option<(f32, String)>,
}

struct Canvas {
    image: ColorImage,
    clip: Rect,
}

impl Canvas {
    fn mix(&mut self, x: i32, y: i32, color: Color32, amount: f32) {
        let [w, h] = self.image.size;
        if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
            return;
        }
        if !self.clip.contains(pos2(x as f32 + 0.5, y as f32 + 0.5)) {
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

    fn stroke(&mut self, [from, to]: [Pos2; 2], width: f32, color: Color32, amount: f32) {
        let around = Rect::from_two_pos(from, to).expand(width);
        let along = to - from;
        let length = along.length_sq().max(1e-6);
        for y in around.min.y.floor() as i32..around.max.y.ceil() as i32 {
            for x in around.min.x.floor() as i32..around.max.x.ceil() as i32 {
                let p = pos2(x as f32 + 0.5, y as f32 + 0.5);
                let t = ((p - from).dot(along) / length).clamp(0.0, 1.0);
                let outside = (p - (from + along * t)).length() - width / 2.0;
                self.mix(x, y, color, amount * (0.5 - outside).clamp(0.0, 1.0));
            }
        }
    }

    /// A measured line.
    fn ruler(&mut self, line: &Line, unit: f32) {
        self.clip = line.area;
        let [from, to] = line.ends;
        let tick = (to - from).normalized().rot90() * unit * 0.45;
        let shades = [(0.3, Color32::BLACK, 0.55), (0.14, COLORS[line.slot], 1.0)];
        for (width, color, amount) in shades {
            for part in [
                [from, to],
                [from - tick, from + tick],
                [to - tick, to + tick],
            ] {
                self.stroke(part, (unit * width).max(1.5), color, amount);
            }
        }
        self.clip = Rect::EVERYTHING;
    }

    /// The length of a line next to it, clear of the other `lines` and of the
    /// labels in `taken`.
    fn length(
        &mut self,
        font: &FontVec,
        line: &Line,
        unit: f32,
        lines: &[[Pos2; 2]],
        taken: &mut Vec<Rect>,
    ) {
        let area = line.area.shrink(unit * 0.3);
        let Some(ends) = view::clip_line(line.ends, area) else {
            return;
        };
        self.clip = line.area;
        let size = unit * 0.95;
        let plate = vec2(width(font, size, &line.text) + unit, unit * 1.5);
        let place = beside(ends, plate, unit * 0.6, area, lines, taken);
        taken.push(place);
        self.fill(place, unit * 0.3, Color32::BLACK, 0.7);
        let at = pos2(place.min.x + unit * 0.5, place.center().y);
        self.text(font, size, at, &line.text, Color32::WHITE);
        self.clip = Rect::EVERYTHING;
    }

    /// A bar of that length, with what it stands for above it.
    fn scale(&mut self, font: &FontVec, bar: Rect, unit: f32, text: &str, color: Color32) {
        self.fill(bar, 0.0, color, 1.0);
        let size = unit * 0.95;
        let x = bar.center().x - width(font, size, text) / 2.0;
        let at = pos2(x, bar.center().y - unit * 0.95);
        self.text(font, size, at, text, color);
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
        // Capitals have nothing below the line, so they would look low.
        let at = rect.center() - vec2(width / 2.0, size * 0.048);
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

/// Where a label goes next to a line, `gap` clear of it and inside the `area`.
/// It is at the middle unless other `lines` or labels in `taken` are there.
pub fn beside(
    [from, to]: [Pos2; 2],
    size: Vec2,
    gap: f32,
    area: Rect,
    lines: &[[Pos2; 2]],
    taken: &[Rect],
) -> Rect {
    let normal = (to - from).normalized().rot90();
    let up = if normal.y > 0.0 || (normal.y == 0.0 && normal.x < 0.0) {
        -normal
    } else {
        normal
    };
    let reach = (up.x.abs() * size.x + up.y.abs() * size.y) / 2.0;
    let along = [0.5, 0.35, 0.65, 0.2, 0.8, 0.05, 0.95];
    let places = along.map(|t| {
        let at = from + (to - from) * t;
        [1.0, -1.0].map(|side| Rect::from_center_size(at + up * side * (reach + gap), size))
    });
    let free = |place: &Rect| {
        let apart = place.expand(gap * 0.4);
        area.contains_rect(*place) && !taken.iter().any(|r| r.intersects(apart))
    };
    let uncrossed = |place: &Rect| {
        let crosses = |line: &[Pos2; 2]| view::clip_line(*line, *place).is_some();
        !lines.iter().any(crosses)
    };
    let places = places.as_flattened();
    let place = (places.iter().find(|p| free(p) && uncrossed(p)))
        .or_else(|| places.iter().find(|p| free(p)))
        .unwrap_or(&places[0]);
    let most = (area.max - size).max(area.min);
    Rect::from_min_size(place.min.clamp(area.min, most), size)
}

/// The size of the marks and the text for a picture this large.
fn unit([w, h]: [usize; 2]) -> f32 {
    (w.min(h) as f32 / 40.0).clamp(14.0, 40.0)
}

/// How wide a mark is.
pub fn mark(size: [usize; 2]) -> f32 {
    unit(size) * 1.7
}

/// Draws the measured `lines`, and adds the caption if there is one.
pub fn add(image: ColorImage, lines: &[Line], caption: Option<&Caption>) -> ColorImage {
    if lines.is_empty() && caption.is_none() {
        return image;
    }
    let load = |file: &str| {
        let bytes = std::fs::read(format!(r"C:\Windows\Fonts\{file}")).ok()?;
        FontVec::try_from_vec(bytes).ok()
    };
    let (Some(font), Some(strong)) = (load("segoeui.ttf"), load("seguisb.ttf")) else {
        return image;
    };
    let [w, h] = image.size;
    let unit = unit(image.size);
    let mut canvas = Canvas {
        image,
        clip: Rect::EVERYTHING,
    };
    for line in lines {
        canvas.ruler(line, unit);
    }
    let ends: Vec<_> = lines.iter().map(|line| line.ends).collect();
    let mut taken = Vec::new();
    for line in lines {
        canvas.length(&strong, line, unit, &ends, &mut taken);
    }
    let Some(caption) = caption else {
        return canvas.image;
    };
    let strip = (unit * 4.2).round() as usize;
    canvas.image.pixels.resize(w * (h + strip), colors().panel);
    canvas.image.size[1] = h + strip;
    let (wide, high) = (w as f32, h as f32);
    let image_size = [w, h];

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
            let mark = Rect::from_min_size(*at, Vec2::splat(mark(image_size)));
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
        canvas.scale(&strong, bar, unit, text, Color32::WHITE);
    }
    let mut below = 0.0;
    if let Some((length, text)) = &caption.scale_below {
        let taken = length.max(width(&strong, unit * 0.95, text));
        below = taken + unit * 2.0;
        let center = pos2(wide - unit - taken / 2.0, high + unit * 2.75);
        let bar = Rect::from_center_size(center, vec2(*length, unit * 0.22));
        canvas.scale(&strong, bar, unit, text, colors().bold);
    }

    // First line: which picture is which. Second line: how it was made.
    let mut x = unit;
    let y = high + unit * 1.35;
    let most = (wide - below) / caption.order.len() as f32 - unit * 3.4;
    for (i, slot) in caption.order.iter().copied().enumerate() {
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
    let details = fitted(
        &font,
        unit * 0.95,
        &caption.details,
        wide - below - unit * 2.0,
    );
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

/// Reads a length in millimeters, or in the unit that follows it.
pub fn parse_length(text: &str) -> Option<f32> {
    let text = text.trim().replace(',', ".").to_lowercase();
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(end);
    let factor = match unit.trim() {
        "" | "mm" => 1.0,
        "µm" | "μm" | "um" => 0.001,
        "cm" => 10.0,
        "in" | "\"" => 25.4,
        _ => return None,
    };
    let mm = number.parse::<f32>().ok()? * factor;
    (1e-4..=1e4).contains(&mm).then_some(mm)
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
    fn lengths_can_be_typed_in_several_ways() {
        for (text, mm) in [
            ("1", 1.0),
            (" 0,5 mm", 0.5),
            ("500 µm", 0.5),
            ("250um", 0.25),
            ("2 cm", 20.0),
        ] {
            assert!((parse_length(text).unwrap() - mm).abs() < 1e-5, "{text}");
        }
        for text in ["", "mm", "0", "-1", "1 mile", "1.2.3"] {
            assert_eq!(parse_length(text), None, "{text}");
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
    fn labels_stay_clear_of_their_line() {
        let size = vec2(60.0, 26.0);
        for i in 0..36 {
            let end =
                pos2(100.0, 100.0) + Vec2::angled(i as f32 / 36.0 * std::f32::consts::TAU) * 90.0;
            let place = beside(
                [pos2(100.0, 100.0), end],
                size,
                10.0,
                Rect::EVERYTHING,
                &[],
                &[],
            );
            for t in 0..=20 {
                let on_line = pos2(100.0, 100.0).lerp(end, t as f32 / 20.0);
                assert!(place.distance_to_pos(on_line) > 7.0, "{i}");
            }
        }
    }

    #[test]
    fn labels_stay_clear_of_each_other() {
        let size = vec2(110.0, 26.0);
        let area = Rect::from_min_size(Pos2::ZERO, vec2(700.0, 500.0));
        let lines = [
            [pos2(300.0, 300.0), pos2(520.0, 300.0)],
            [pos2(270.0, 380.0), pos2(465.0, 215.0)],
            [pos2(300.0, 320.0), pos2(520.0, 320.0)],
        ];
        let mut taken = Vec::new();
        for line in lines {
            let place = beside(line, size, 10.0, area, &lines, &taken);
            assert!(!taken.iter().any(|r: &Rect| r.intersects(place)));
            assert!(!lines.iter().any(|l| view::clip_line(*l, place).is_some()));
            taken.push(place);
        }
    }

    #[test]
    fn measured_lines_stay_on_their_picture() {
        let gray = Color32::from_gray(200);
        let line = Line {
            ends: [pos2(20.0, 150.0), pos2(380.0, 150.0)],
            text: "1 mm".into(),
            slot: 0,
            area: Rect::from_min_max(pos2(0.0, 0.0), pos2(200.0, 300.0)),
        };
        let out = add(ColorImage::new([400, 300], gray), &[line], None);
        assert_eq!(out.size, [400, 300]);
        let amber = out[(100, 150)];
        assert!(amber.r() - amber.b() > 150, "{amber:?}");
        assert_eq!(out[(300, 150)], gray);
    }

    #[test]
    fn captions_add_a_strip_and_leave_the_rest_alone() {
        let image = ColorImage::new([400, 300], Color32::from_rgb(200, 100, 50));
        let caption = Caption {
            order: vec![0, 1],
            names: ["Left one".into(), "A very long name ".repeat(9)],
            details: "Left / right".into(),
            marks: [None, None],
            divider: None,
            scales: vec![(80.0, "1 mm".into(), 400.0)],
            second: None,
            scale_below: None,
        };
        let out = add(image, &[], Some(&caption));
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

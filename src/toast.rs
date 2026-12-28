//! Short messages about what just happened, placed clear of the pictures.
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align2, Area, Color32, ColorImage, Context, FontId, Id, Margin, Order, Pos2, Rect, Sense,
    TextureHandle, TextureOptions, Ui, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};

use crate::{
    picture,
    theme::{HEIGHT, Icon, Tool, baseline, colors, floating, strong},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Good,
    Caution,
    Problem,
}

pub struct Saved {
    pub paths: Vec<PathBuf>,
    pub images: Vec<Arc<ColorImage>>,
}

/// What was clicked on a message.
#[derive(Clone)]
pub enum Reply {
    Undo,
    Open(PathBuf),
    ShowInFolder(PathBuf),
    Copy(Arc<ColorImage>),
    /// Switches back and forth between the two.
    Blink,
}

struct Button {
    icon: Option<Icon>,
    text: &'static str,
    hint: &'static str,
    reply: Reply,
}

impl Button {
    fn tool(&self) -> Tool<'static> {
        match (self.icon, self.text) {
            (Some(icon), "") => Tool::icon(icon).hint(self.hint, ""),
            (Some(icon), text) => Tool::new(icon, text).hint(self.hint, ""),
            (None, text) => Tool::text(text).hint(self.hint, ""),
        }
    }
}

pub struct Toast {
    kind: Kind,
    title: String,
    text: String,
    pictures: Vec<TextureHandle>,
    buttons: Vec<Button>,
    /// In the future while it waits for something else to finish.
    shown_since: Instant,
    seconds: f32,
    id: Id,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Form {
    /// Narrow, with the buttons below the text.
    Card,
    /// Two lines, with the buttons beside them.
    Wide,
    /// Everything on one line.
    Line,
}

/// Where a message floats.
pub struct Spot {
    pub at: Pos2,
    pub pivot: Align2,
    /// Of the whole message, at most.
    pub width: f32,
    pub form: Form,
}

/// How far a second picture sticks out from behind the first, in widths.
const BEHIND: f32 = 0.35;
/// Seconds to appear, and to go away.
const FADE: f32 = 0.18;
/// The padding in `floating`.
const PADDING: f32 = 14.0;
const CLOSE: f32 = 24.0;

impl Toast {
    pub fn new(kind: Kind, title: impl Into<String>, text: impl Into<String>) -> Self {
        let now = Instant::now();
        Self {
            kind,
            title: title.into(),
            text: text.into(),
            pictures: Vec::new(),
            buttons: Vec::new(),
            shown_since: now,
            seconds: if kind == Kind::Good { 5.0 } else { 9.0 },
            id: Id::new(("toast", now)),
        }
    }

    fn button(
        mut self,
        icon: Option<Icon>,
        text: &'static str,
        hint: &'static str,
        reply: Reply,
    ) -> Self {
        self.buttons.push(Button {
            icon,
            text,
            hint,
            reply,
        });
        self.seconds += 1.0;
        self
    }

    pub fn undoable(self) -> Self {
        self.button(Some(Icon::Undo), "Undo", "", Reply::Undo)
    }

    pub fn blinkable(self) -> Self {
        let about = "Switch back and forth to check the match by eye";
        self.button(Some(Icon::Blink), "Blink", about, Reply::Blink)
    }

    /// Waits until what it is about has been seen.
    pub fn after(mut self, seconds: f32) -> Self {
        self.shown_since += Duration::from_secs_f32(seconds);
        self
    }

    pub fn saved(ctx: &Context, saved: Saved) -> Self {
        let pictures = saved
            .images
            .iter()
            .map(|image| {
                let small = picture::thumbnail(image, 144.0);
                ctx.load_texture("saved", small, TextureOptions::LINEAR)
            })
            .collect();
        let place = "In Pictures › Microcapture";
        let toast = match (&saved.paths[..], &saved.images[..]) {
            ([path], [image]) => Self::new(Kind::Good, "Saved", place)
                .button(None, "Open", "", Reply::Open(path.clone()))
                .button(
                    Some(Icon::Folder),
                    "",
                    "Show in folder",
                    Reply::ShowInFolder(path.clone()),
                )
                .button(
                    Some(Icon::Copy),
                    "",
                    "Copy the picture",
                    Reply::Copy(image.clone()),
                ),
            (paths, _) => Self::new(Kind::Good, "Both saved", place).button(
                Some(Icon::Folder),
                "Show in folder",
                "",
                Reply::ShowInFolder(paths[0].clone()),
            ),
        };
        Self { pictures, ..toast }
    }

    /// How visible it is right now, or nothing once it is over.
    fn seen(&self, ctx: &Context) -> Option<f32> {
        let now = Instant::now();
        if now < self.shown_since {
            ctx.request_repaint_after(self.shown_since - now);
            return Some(0.0);
        }
        let age = self.shown_since.elapsed().as_secs_f32();
        let left = self.seconds - age;
        if left <= 0.0 {
            return None;
        }
        ctx.request_repaint_after_secs((left - FADE).clamp(0.016, 0.25));
        let seen = (age / FADE).min(left / FADE).clamp(0.0, 1.0);
        if seen < 1.0 {
            ctx.request_repaint();
        }
        Some(seen)
    }

    /// Reading or using it takes as long as it takes.
    fn hold(&mut self) {
        if self.shown_since.elapsed().as_secs_f32() > FADE {
            self.shown_since = Instant::now() - Duration::from_secs_f32(FADE);
        }
    }

    /// Returns false once it is over.
    fn float(&mut self, ctx: &Context, spot: &Spot, replies: &mut Vec<Reply>) -> bool {
        let Some(seen) = self.seen(ctx) else {
            return false;
        };
        if seen == 0.0 {
            return true;
        }
        let mut keep = true;
        let rise = 8.0 * (1.0 - (self.shown_since.elapsed().as_secs_f32() / FADE).min(1.0));
        let frame = match spot.form {
            Form::Line => floating().inner_margin(Margin::symmetric(PADDING as i8, 5)),
            _ => floating(),
        };
        let response = Area::new(self.id)
            .order(Order::Middle)
            .pivot(spot.pivot)
            .fixed_pos(spot.at + vec2(0.0, rise))
            .show(ctx, |ui| {
                ui.set_opacity(seen);
                frame.show(ui, |ui| match spot.form {
                    Form::Line => {
                        let most = spot.width - 2.0 * PADDING;
                        self.line(ui, most, false, replies, &mut keep);
                    }
                    _ => self.contents(ui, spot, replies, &mut keep),
                });
            })
            .response;
        if response.contains_pointer() {
            self.hold();
        }
        keep
    }

    /// All of it on one line, with the buttons at the end. Fills the `width`
    /// if it is part of the window.
    fn line(
        &self,
        ui: &mut Ui,
        width: f32,
        fills: bool,
        replies: &mut Vec<Reply>,
        keep: &mut bool,
    ) {
        const PICTURE: f32 = 28.0;
        let c = colors();
        let widths: Vec<f32> = self.buttons.iter().map(|b| b.tool().width(ui)).collect();
        let row = widths.iter().map(|w| w + 4.0).sum::<f32>();
        let lead = if self.pictures.is_empty() {
            18.0
        } else {
            self.stack(PICTURE)
        };
        let close = HEIGHT + 2.0;
        let title = ui
            .painter()
            .layout_no_wrap(self.title.clone(), strong(14.0), c.bold);
        let start = lead + 10.0;
        let room = width - start - title.size().x - 12.0 - 16.0 - row - close;
        let font = FontId::proportional(13.0);
        let mut job = LayoutJob::simple_singleline(self.text.clone(), font, c.weak);
        job.wrap = TextWrapping::truncate_at_width(room.max(20.0));
        let text = ui.painter().layout_job(job);
        let cut = text.elided;
        let used = width - room.max(20.0) + text.size().x;
        let size = vec2(if fills { width } else { used }, HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        if cut {
            response.on_hover_text(&self.text);
        }
        let middle = rect.center().y;
        self.lead(ui, pos2(rect.min.x, middle), PICTURE);
        let x = rect.min.x + start;
        let top = (middle - title.size().y / 2.0).floor();
        let base = top + baseline(&title);
        let beside = x + title.size().x + 12.0;
        ui.painter().galley(pos2(x, top), title, c.bold);
        let at = pos2(beside, base - baseline(&text));
        ui.painter().galley(at, text, c.weak);
        // The glyph of the cross, not its button, ends at the edge.
        let right = rect.max.x + if fills { 8.0 } else { 4.0 };
        self.row(
            ui,
            pos2(right - close - row, rect.min.y),
            &widths,
            replies,
            keep,
        );
        let close = Rect::from_min_size(pos2(right - close, rect.min.y), vec2(close, HEIGHT));
        self.close(ui, close, keep);
    }

    /// How wide its pictures are together, partly behind each other.
    fn stack(&self, size: f32) -> f32 {
        size + (self.pictures.len() as f32 - 1.0) * size * BEHIND
    }

    /// The pictures it is about, or a symbol. `at` is the middle of the left.
    fn lead(&self, ui: &Ui, at: Pos2, size: f32) {
        if self.pictures.is_empty() {
            let c = colors();
            let (icon, color) = match self.kind {
                Kind::Good => (Icon::Check, c.good),
                Kind::Caution => (Icon::Info, c.caution),
                Kind::Problem => (Icon::Warning, c.warning),
            };
            icon.paint(ui.painter(), at + vec2(9.0, 0.0), 18.0, color);
        }
        for (i, picture) in self.pictures.iter().enumerate() {
            let shown = picture.size_vec2() * (size / picture.size_vec2().max_elem());
            let x = i as f32 * size * BEHIND + size / 2.0;
            let place = Rect::from_center_size(at + vec2(x, 0.0), shown);
            if i > 0 {
                let edge = place.expand(2.0);
                ui.painter().rect_filled(edge, 4.0, colors().floating);
            }
            egui::Image::new((picture.id(), shown))
                .corner_radius(3)
                .paint_at(ui, place);
        }
    }

    fn row(
        &self,
        ui: &mut Ui,
        mut at: Pos2,
        widths: &[f32],
        replies: &mut Vec<Reply>,
        keep: &mut bool,
    ) {
        for (button, width) in self.buttons.iter().zip(widths) {
            let place = Rect::from_min_size(at, vec2(*width, HEIGHT));
            if ui.put(place, button.tool()).clicked() {
                replies.push(button.reply.clone());
                *keep = matches!(button.reply, Reply::Open(_) | Reply::ShowInFolder(_));
            }
            at.x += width + 4.0;
        }
    }

    fn close(&self, ui: &mut Ui, place: Rect, keep: &mut bool) {
        let cross = Tool::icon(Icon::Close).hint("Close", "");
        if ui.put(place, cross).clicked() {
            *keep = false;
        }
    }

    fn contents(&self, ui: &mut Ui, spot: &Spot, replies: &mut Vec<Reply>, keep: &mut bool) {
        const PICTURE: f32 = 40.0;
        let card = spot.form == Form::Card;
        let count = self.pictures.len() as f32;
        let lead = if self.pictures.is_empty() {
            18.0
        } else {
            self.stack(PICTURE)
        };
        let widths: Vec<f32> = self.buttons.iter().map(|b| b.tool().width(ui)).collect();
        let row = widths.iter().map(|w| w + 4.0).sum::<f32>() - 4.0;
        let beside = !card && !self.buttons.is_empty();
        let taken = lead + 12.0 + 8.0 + CLOSE + if beside { 16.0 + row } else { 0.0 };
        let whole = spot.width - 2.0 * PADDING;
        let most = (whole - taken).max(40.0);
        let c = colors();
        let layout =
            |text: &str, font, color, most| ui.painter().layout(text.into(), font, color, most);
        let title = layout(&self.title, strong(14.0), c.bold, most);
        let font = FontId::proportional(13.0);
        let text = layout(&self.text, font, c.weak, most);
        let line = title.rows.first().map_or(19.0, |row| row.rect.height());
        let picture_height = if count > 0.0 { PICTURE } else { 0.0 };
        let below_title = title.size().y + 2.0;
        let words = vec2(
            title.size().x.max(text.size().x),
            below_title + text.size().y,
        );
        let height = words.y.max(picture_height);
        let size = if card {
            let below = if self.buttons.is_empty() {
                0.0
            } else {
                10.0 + HEIGHT
            };
            vec2(whole, height + below)
        } else {
            vec2(taken + words.x, height.max(HEIGHT))
        };
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());

        // The first line of a card, or the middle of a wide message.
        let (top, middle) = if card {
            (rect.min.y, rect.min.y + line / 2.0)
        } else {
            (rect.center().y - words.y / 2.0, rect.center().y)
        };
        let lead_y = if card && count > 0.0 {
            rect.min.y + PICTURE / 2.0
        } else {
            middle
        };
        self.lead(ui, pos2(rect.min.x, lead_y), PICTURE);
        let x = rect.min.x + lead + 12.0;
        ui.painter().galley(pos2(x, top), title, c.bold);
        let at = pos2(x, top + below_title);
        ui.painter().galley(at, text, c.weak);

        let at = if card {
            pos2(x, rect.max.y - HEIGHT)
        } else {
            let x = rect.max.x - 8.0 - CLOSE - row;
            pos2(x, rect.center().y - HEIGHT / 2.0)
        };
        self.row(ui, at, &widths, replies, keep);
        // The cross itself ends at the padding.
        let close = pos2(rect.max.x - 6.0, middle);
        let close = Rect::from_center_size(close, vec2(CLOSE + 8.0, HEIGHT));
        self.close(ui, close, keep);
    }
}

/// Only the newest message shows, so they never pile up over the picture.
#[derive(Default)]
pub struct Toasts(Option<Toast>);

impl Toasts {
    pub fn add(&mut self, toast: Toast) {
        self.0 = Some(toast);
    }

    pub fn clear(&mut self) {
        self.0 = None;
    }

    /// Shows it over the window.
    pub fn float(&mut self, ctx: &Context, spot: &Spot) -> Vec<Reply> {
        let mut replies = Vec::new();
        if let Some(toast) = &mut self.0
            && !toast.float(ctx, spot, &mut replies)
        {
            self.0 = None;
        }
        replies
    }

    /// Shows it as a part of the window, unless there is none to show.
    pub fn fill(&mut self, ui: &mut Ui) -> Option<Vec<Reply>> {
        let toast = self.0.as_mut()?;
        let Some(seen) = toast.seen(ui.ctx()) else {
            self.0 = None;
            return None;
        };
        if seen == 0.0 {
            return None;
        }
        let (mut replies, mut keep) = (Vec::new(), true);
        let place = ui.scope(|ui| {
            ui.set_opacity(seen);
            toast.line(ui, ui.available_width(), true, &mut replies, &mut keep);
        });
        if place.response.contains_pointer() {
            toast.hold();
        }
        if !keep {
            self.0 = None;
        }
        Some(replies)
    }
}

/// A short white flash, like a camera shutter.
pub fn flash(painter: &egui::Painter, area: Rect, since: Instant) -> bool {
    let t = since.elapsed().as_secs_f32() / 0.28;
    if t < 1.0 {
        let alpha = (150.0 * (1.0 - t).powi(2)) as u8;
        painter.rect_filled(area, 0.0, Color32::from_white_alpha(alpha));
    }
    t < 1.0
}

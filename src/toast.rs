//! Short messages about what just happened, placed clear of the pictures.
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align2, Area, Color32, ColorImage, Context, FontId, Id, Order, Pos2, Rect, Sense,
    TextureHandle, TextureOptions, Ui, pos2, vec2,
};

use crate::{
    picture,
    theme::{HEIGHT, Icon, Tool, colors, floating, strong},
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
    /// Uses this width of the picture in millimeters for both microscopes.
    ScaleBoth(f32),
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

/// Where a message goes.
pub struct Spot {
    pub at: Pos2,
    pub pivot: Align2,
    /// Of the whole message, at most.
    pub width: f32,
    /// Buttons go below the text instead of beside it.
    pub narrow: bool,
}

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

    pub fn offer(self, text: &'static str, reply: Reply) -> Self {
        self.button(None, text, "", reply)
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
            ([path], [image]) => Self::new(Kind::Good, "Picture saved", place)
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
            (paths, _) => Self::new(Kind::Good, format!("{} pictures saved", paths.len()), place)
                .button(
                    Some(Icon::Folder),
                    "Show in folder",
                    "",
                    Reply::ShowInFolder(paths[0].clone()),
                ),
        };
        Self { pictures, ..toast }
    }

    /// Returns false once it is over.
    fn show(&mut self, ctx: &Context, spot: &Spot, replies: &mut Vec<Reply>) -> bool {
        const FADE: f32 = 0.18;
        let now = Instant::now();
        if now < self.shown_since {
            ctx.request_repaint_after(self.shown_since - now);
            return true;
        }
        let age = self.shown_since.elapsed().as_secs_f32();
        let left = self.seconds - age;
        if left <= 0.0 {
            return false;
        }
        let seen = (age / FADE).min(left / FADE).clamp(0.0, 1.0);
        let mut keep = true;
        let rise = 8.0 * (1.0 - (age / FADE).min(1.0));
        let response = Area::new(self.id)
            .order(Order::Middle)
            .pivot(spot.pivot)
            .fixed_pos(spot.at + vec2(0.0, rise))
            .show(ctx, |ui| {
                ui.set_opacity(seen);
                floating().show(ui, |ui| self.contents(ui, spot, replies, &mut keep));
            })
            .response;
        // Reading or using it takes as long as it takes.
        if response.contains_pointer() && age > FADE {
            self.shown_since = now - Duration::from_secs_f32(FADE);
        }
        ctx.request_repaint_after_secs((left - FADE).clamp(0.016, 0.25));
        if seen < 1.0 {
            ctx.request_repaint();
        }
        keep
    }

    fn contents(&self, ui: &mut Ui, spot: &Spot, replies: &mut Vec<Reply>, keep: &mut bool) {
        const PICTURE: f32 = 40.0;
        let count = self.pictures.len() as f32;
        let lead = if self.pictures.is_empty() {
            18.0
        } else {
            count * (PICTURE + 4.0) - 4.0
        };
        let widths: Vec<f32> = self.buttons.iter().map(|b| b.tool().width(ui)).collect();
        let row = widths.iter().map(|w| w + 4.0).sum::<f32>() - 4.0;
        let beside = !spot.narrow && !self.buttons.is_empty();
        let taken = lead + 12.0 + 8.0 + CLOSE + if beside { 16.0 + row } else { 0.0 };
        let most = (spot.width - 2.0 * PADDING - taken).max(80.0);
        let c = colors();
        let layout = |text: &str, font, color| ui.painter().layout(text.into(), font, color, most);
        let title = layout(&self.title, strong(14.0), c.bold);
        let text = layout(&self.text, FontId::proportional(13.0), c.weak);
        let line = title.rows.first().map_or(19.0, |row| row.rect.height());
        let words = vec2(
            title.size().x.max(text.size().x),
            title.size().y + 2.0 + text.size().y,
        );
        let picture_height = if count > 0.0 { PICTURE } else { 0.0 };
        let height = words.y.max(picture_height);
        let size = if spot.narrow {
            let below = if self.buttons.is_empty() {
                0.0
            } else {
                10.0 + HEIGHT
            };
            vec2(spot.width - 2.0 * PADDING, height + below)
        } else {
            vec2(taken + words.x, height.max(HEIGHT))
        };
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());

        // The first line of a narrow message, or the middle of a wide one.
        let (top, middle) = if spot.narrow {
            (rect.min.y, rect.min.y + line / 2.0)
        } else {
            (rect.center().y - words.y / 2.0, rect.center().y)
        };
        let painter = ui.painter();
        if self.pictures.is_empty() {
            let (icon, color) = match self.kind {
                Kind::Good => (Icon::Check, c.good),
                Kind::Caution => (Icon::Info, c.caution),
                Kind::Problem => (Icon::Warning, c.warning),
            };
            icon.paint(painter, pos2(rect.min.x + 9.0, middle), 18.0, color);
        }
        for (i, picture) in self.pictures.iter().enumerate() {
            let size = picture.size_vec2() * (PICTURE / picture.size_vec2().max_elem());
            let x = rect.min.x + i as f32 * (PICTURE + 4.0) + PICTURE / 2.0;
            let y = if spot.narrow {
                rect.min.y + PICTURE / 2.0
            } else {
                middle
            };
            let place = Rect::from_center_size(pos2(x, y), size);
            egui::Image::new((picture.id(), size))
                .corner_radius(3)
                .paint_at(ui, place);
        }
        let x = rect.min.x + lead + 12.0;
        let below = top + title.size().y + 2.0;
        ui.painter().galley(pos2(x, top), title, c.bold);
        ui.painter().galley(pos2(x, below), text, c.weak);

        let (mut left, top) = if spot.narrow {
            (x, rect.max.y - HEIGHT)
        } else {
            (
                rect.max.x - 8.0 - CLOSE - row,
                rect.center().y - HEIGHT / 2.0,
            )
        };
        for (button, width) in self.buttons.iter().zip(widths) {
            let place = Rect::from_min_size(pos2(left, top), vec2(width, HEIGHT));
            if ui.put(place, button.tool()).clicked() {
                replies.push(button.reply.clone());
                *keep = matches!(button.reply, Reply::Open(_) | Reply::ShowInFolder(_));
            }
            left += width + 4.0;
        }
        let close = pos2(rect.max.x - CLOSE / 2.0 + 4.0, middle);
        let close = Rect::from_center_size(close, vec2(CLOSE + 8.0, HEIGHT));
        if ui
            .put(close, Tool::icon(Icon::Close).hint("Close", ""))
            .clicked()
        {
            *keep = false;
        }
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

    pub fn show(&mut self, ctx: &Context, spot: &Spot) -> Vec<Reply> {
        let mut replies = Vec::new();
        if let Some(toast) = &mut self.0
            && !toast.show(ctx, spot, &mut replies)
        {
            self.0 = None;
        }
        replies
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

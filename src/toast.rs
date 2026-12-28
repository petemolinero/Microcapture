//! Messages that float over the pictures for a while.
use std::{path::PathBuf, sync::Arc, time::Instant};

use eframe::egui::{
    self, Align2, Area, Color32, ColorImage, Context, Id, Label, Order, Rect, RichText, Sense,
    TextureHandle, TextureOptions, Ui, vec2,
};

use crate::{
    picture,
    theme::{Icon, Tool, colors, floating, strong},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Good,
    Caution,
    Problem,
}

pub struct Saved {
    pub paths: Vec<PathBuf>,
    pub image: Arc<ColorImage>,
}

pub struct Toast {
    kind: Kind,
    title: String,
    text: String,
    saved: Option<(Saved, TextureHandle)>,
    can_undo: bool,
    shown_since: Instant,
    seconds: f32,
    id: Id,
}

/// What was clicked on a message.
pub enum Reply {
    Undo,
    Open(PathBuf),
    ShowInFolder(PathBuf),
    Copy(Arc<ColorImage>),
}

impl Toast {
    pub fn new(kind: Kind, title: impl Into<String>, text: impl Into<String>) -> Self {
        let now = Instant::now();
        Self {
            kind,
            title: title.into(),
            text: text.into(),
            saved: None,
            can_undo: false,
            shown_since: now,
            seconds: if kind == Kind::Good { 5.0 } else { 9.0 },
            id: Id::new(("toast", now)),
        }
    }

    pub fn undoable(mut self) -> Self {
        self.can_undo = true;
        self.seconds += 2.0;
        self
    }

    pub fn saved(ctx: &Context, saved: Saved) -> Self {
        let small = picture::thumbnail(&saved.image, 144.0);
        let texture = ctx.load_texture("saved", small, TextureOptions::LINEAR);
        let title = match saved.paths.len() {
            1 => "Picture saved".to_owned(),
            n => format!("{n} pictures saved"),
        };
        let [w, h] = saved.image.size;
        let text = match saved.paths.len() {
            1 => format!("{w} × {h}, in Pictures › Microcapture"),
            _ => "In Pictures › Microcapture".to_owned(),
        };
        Self {
            saved: Some((saved, texture)),
            seconds: 7.0,
            ..Self::new(Kind::Good, title, text)
        }
    }

    /// Returns false once it is over.
    fn show(&mut self, ctx: &Context, area: Rect, replies: &mut Vec<Reply>) -> bool {
        const FADE: f32 = 0.18;
        let age = self.shown_since.elapsed().as_secs_f32();
        let left = self.seconds - age;
        if left <= 0.0 {
            return false;
        }
        let seen = (age / FADE).min(left / FADE).clamp(0.0, 1.0);
        let mut keep = true;
        let rise = 10.0 * (1.0 - (age / FADE).min(1.0));
        let response = Area::new(self.id)
            .order(Order::Middle)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(area.center_bottom() + vec2(0.0, rise))
            .show(ctx, |ui| {
                ui.set_opacity(seen);
                floating().show(ui, |ui| {
                    ui.set_max_width((area.width() - 48.0).min(640.0));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = vec2(10.0, 2.0);
                        self.contents(ui, replies, &mut keep);
                    });
                });
            })
            .response;
        // Reading or using it takes as long as it takes.
        if response.contains_pointer() && age > FADE {
            self.shown_since = Instant::now() - std::time::Duration::from_secs_f32(FADE);
        }
        ctx.request_repaint_after_secs((left - FADE).clamp(0.016, 0.25));
        if seen < 1.0 {
            ctx.request_repaint();
        }
        keep
    }

    fn contents(&self, ui: &mut Ui, replies: &mut Vec<Reply>, keep: &mut bool) {
        if let Some((_, texture)) = &self.saved {
            let size = texture.size_vec2() * (44.0 / texture.size_vec2().max_elem());
            ui.add(egui::Image::new((texture.id(), size)).corner_radius(4));
        } else {
            let (icon, color) = match self.kind {
                Kind::Good => (Icon::Check, colors().good),
                Kind::Caution => (Icon::Info, colors().caution),
                Kind::Problem => (Icon::Warning, colors().warning),
            };
            let (rect, _) = ui.allocate_exact_size(vec2(22.0, 30.0), Sense::hover());
            icon.paint(ui.painter(), rect.center(), 18.0, color);
        }
        // Room for the buttons, so a long text wraps instead.
        let buttons = match (&self.saved, self.can_undo) {
            (Some(_), _) => 250.0,
            (_, true) => 130.0,
            _ => 44.0,
        };
        let most = (ui.available_width() - buttons).max(120.0);
        ui.vertical(|ui| {
            ui.set_max_width(most);
            ui.add(Label::new(
                RichText::new(&self.title)
                    .font(strong(14.0))
                    .color(colors().text),
            ));
            if !self.text.is_empty() {
                let text = RichText::new(&self.text).size(13.0).color(colors().weak);
                let label = Label::new(text);
                ui.add(if self.saved.is_some() {
                    label.truncate()
                } else {
                    label.wrap()
                });
            }
        });
        ui.spacing_mut().item_spacing.x = 4.0;
        if self.can_undo && ui.add(Tool::new(Icon::Undo, "Undo")).clicked() {
            replies.push(Reply::Undo);
            *keep = false;
        }
        if let Some((saved, _)) = &self.saved {
            let path = &saved.paths[0];
            if ui.add(Tool::text("Open")).clicked() {
                replies.push(Reply::Open(path.clone()));
            }
            if ui
                .add(Tool::icon(Icon::Folder).hint("Show in folder", ""))
                .clicked()
            {
                replies.push(Reply::ShowInFolder(path.clone()));
            }
            if ui
                .add(Tool::icon(Icon::Copy).hint("Copy the picture", ""))
                .clicked()
            {
                replies.push(Reply::Copy(saved.image.clone()));
            }
        }
        if ui.add(Tool::icon(Icon::Close).hint("Close", "")).clicked() {
            *keep = false;
        }
    }
}

/// Only the newest message shows, so they never pile up over the picture.
#[derive(Default)]
pub struct Toasts {
    toast: Option<Toast>,
    area: Option<Rect>,
}

impl Toasts {
    pub fn add(&mut self, toast: Toast) {
        self.toast = Some(toast);
    }

    /// Whether a message is in the way there.
    pub fn covers(&self, rect: Rect) -> bool {
        self.area.is_some_and(|area| area.intersects(rect))
    }

    pub fn clear(&mut self) {
        self.toast = None;
    }

    pub fn show(&mut self, ctx: &Context, area: Rect) -> Vec<Reply> {
        let mut replies = Vec::new();
        if let Some(toast) = &mut self.toast
            && !toast.show(ctx, area, &mut replies)
        {
            self.toast = None;
        }
        self.area = self
            .toast
            .as_ref()
            .and_then(|t| ctx.memory(|m| m.area_rect(t.id)));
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

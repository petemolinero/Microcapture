//! Measuring on the pictures, and how large things really are.
use std::time::Instant;

use eframe::egui::{
    Align, Align2, Key, Painter, PointerButton, Pos2, Rect, Response, RichText, Sense, Separator,
    TextEdit, Ui, pos2, vec2,
};

use crate::{
    app::{App, GAP, Mode},
    caption,
    picture::{Orientation, fit},
    theme::{self, HEIGHT, LETTERS, Tool, colors},
    toast::{Kind, Reply, Toast},
    view,
};

/// A picture as it lies on the screen.
pub struct Sheet<'a> {
    pub slot: usize,
    /// Where it is visible.
    pub area: Rect,
    pub orientation: Orientation,
    /// From a position on the picture (0..1) to the screen, and back.
    pub place: &'a dyn Fn(Pos2) -> Pos2,
    pub unplace: &'a dyn Fn(Pos2) -> Pos2,
}

impl Sheet<'_> {
    /// Lines are kept in the camera image, so they stay on their object.
    fn on_screen(&self, q: Pos2) -> Pos2 {
        (self.place)(self.orientation.shown(q))
    }

    fn on_image(&self, screen: Pos2) -> Pos2 {
        let p = (self.unplace)(screen).clamp(Pos2::ZERO, pos2(1.0, 1.0));
        self.orientation.source(p)
    }
}

impl App {
    /// What one pixel of the camera image shows, in millimeters.
    pub fn mm_per_pixel(&self, slot: usize) -> Option<f32> {
        let link = self.settings.slots[slot].as_ref()?;
        let wide = self.settings.scopes.get(link)?.wide_mm?;
        Some(wide / self.feeds[slot].image.as_ref()?.size[0] as f32)
    }

    /// What one pixel of A shows in Compare, by the scale of one microscope.
    pub fn mm_on_a(&self, slot: usize) -> Option<f32> {
        let mm = self.mm_per_pixel(slot)?;
        if slot == 0 {
            return Some(mm);
        }
        let (a, b) = self.sizes();
        Some(mm / (self.settings.alignment.scale * fit(b, a)))
    }

    /// Draws and changes the measured lines. The front picture comes first.
    pub fn measure(&mut self, painter: &Painter, response: &Response, sheets: &[Sheet]) {
        if self.mode != Mode::Measure {
            return;
        }
        let shown = || sheets.iter().filter(|s| s.area.is_positive());
        let primary = PointerButton::Primary;
        if response.drag_started_by(primary)
            && let Some(from) = response.ctx.input(|i| i.pointer.press_origin())
        {
            // Take hold of an end that is close, or start a new line.
            let near = shown().find_map(|sheet| {
                let line = self.rulers[sheet.slot]?;
                let end = (0..2).find(|i| (sheet.on_screen(line[*i]) - from).length() < 14.0)?;
                Some((sheet.slot, [line[1 - end], line[end]]))
            });
            let new = || {
                let sheet = shown().find(|s| s.area.contains(from))?;
                Some((sheet.slot, [sheet.on_image(from); 2]))
            };
            if let Some((slot, line)) = near.or_else(new) {
                self.measured = slot;
                self.rulers[slot] = Some(line);
            }
        }
        if response.dragged_by(primary)
            && let Some(pointer) = response.interact_pointer_pos()
            && let Some(sheet) = shown().find(|s| s.slot == self.measured)
            && let Some(line) = &mut self.rulers[sheet.slot]
        {
            line[1] = sheet.on_image(pointer);
        }
        for sheet in shown() {
            if let (Some(line), Some(text)) =
                (self.rulers[sheet.slot], self.measurement(sheet.slot))
            {
                view::ruler(painter, line.map(|q| sheet.on_screen(q)), &text, sheet.slot);
            }
        }
    }

    /// The measured length in pixels.
    fn length(&self, slot: usize) -> Option<f32> {
        let [from, to] = self.rulers[slot]?;
        let [w, h] = self.feeds[slot].image.as_ref()?.size;
        Some(((to - from) * vec2(w as f32, h as f32)).length())
    }

    /// The same in words, as a real length if the scale is known.
    pub fn measurement(&self, slot: usize) -> Option<String> {
        let pixels = self.length(slot)?;
        Some(match self.mm_per_pixel(slot) {
            Some(mm) => caption::length_text(mm * pixels),
            None => format!("{pixels:.0} px"),
        })
    }

    pub fn measure_panel(&mut self, ui: &mut Ui) {
        let slot = self.measured;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let (Some(pixels), Some(text), Some(device)) = (
                self.length(slot),
                self.measurement(slot),
                self.feeds[slot].device.clone(),
            ) else {
                ui.label("Drag across something to measure it");
                ui.add_space(GAP);
                if ui.add(Tool::text("Done")).clicked() {
                    self.set_mode(Mode::Look);
                }
                return;
            };
            let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            theme::badge(ui.painter(), rect, slot);
            // As wide as most lengths, so that the rest stays in place.
            let (font, color) = (theme::strong(14.0), colors().bold);
            let galley = ui.painter().layout_no_wrap(text, font, color);
            let wide = galley.size().x.max(52.0);
            let (rect, _) = ui.allocate_exact_size(vec2(wide, HEIGHT), Sense::hover());
            let y = (rect.center().y - galley.size().y / 2.0).floor();
            ui.painter().galley(pos2(rect.min.x, y), galley, color);
            ui.add_space(12.0 - GAP);
            ui.add(Separator::default().spacing(1.0));
            ui.add_space(12.0 - GAP);
            ui.label(RichText::new("Real length").color(colors().weak));
            let field = TextEdit::singleline(&mut self.known)
                .hint_text("e.g. 1 mm")
                .background_color(colors().raised)
                .margin(vec2(8.0, 5.0))
                .vertical_align(Align::Center)
                .desired_width(72.0);
            let field = ui.add(field);
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let known = caption::parse_length(&self.known).filter(|_| pixels >= 5.0);
            let about = "Use this known length as the scale. It holds until the \
                         magnification of the microscope changes";
            let mut set = Tool::text("Set scale").hint(about, "Enter");
            if known.is_some() {
                set = set.primary();
            }
            if (ui.add_enabled(known.is_some(), set).clicked() || entered)
                && let Some(known) = known
                && let Some(image) = &self.feeds[slot].image
            {
                let wide = known / pixels * image.size[0] as f32;
                self.settings.scope(&device).wide_mm = Some(wide);
                self.known.clear();
                self.scale_since = Some(Instant::now());
                let mut toast = Toast::new(
                    Kind::Good,
                    format!("Scale set for {}", LETTERS[slot]),
                    "Set it again after changing the magnification.",
                );
                let other = self.feeds[1 - slot].device.as_ref();
                if other.is_some_and(|d| d.is_microscope()) {
                    toast = toast.offer("Use for both", Reply::ScaleBoth(wide));
                }
                self.tell(toast);
            }
            if ui.add(Tool::text("Done")).clicked() {
                self.set_mode(Mode::Look);
            }
        });
    }

    /// `mm` is what one point on the screen shows.
    pub fn scale_bar(&self, painter: &Painter, area: Rect, corner: Align2, mm: Option<f32>) {
        let Some(mm) = mm else { return };
        let grown = self
            .scale_since
            .map_or(1.0, |t| theme::ease(t.elapsed().as_secs_f32() / 0.35));
        if grown < 1.0 {
            painter.ctx().request_repaint();
        }
        view::scale_bar(painter, area, corner, mm, grown);
    }
}

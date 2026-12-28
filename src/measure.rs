//! Measuring on the pictures, and how large things really are.
use std::time::Instant;

use eframe::egui::{
    Align, Align2, Context, Event, Id, Key, Painter, PointerButton, Pos2, Rect, Response, RichText,
    Sense, Separator, TextEdit, Ui, pos2, vec2,
};

use crate::{
    app::{App, GAP, Mode},
    camera::Device,
    caption,
    picture::{Orientation, fit},
    theme::{self, HEIGHT, Icon, LETTERS, Tool, colors},
    toast::{Kind, Toast},
    view,
};

/// A measured line, in positions on the camera image, so it stays on its object.
pub type Ruler = [Pos2; 2];

/// The field for the real length.
fn field_id() -> Id {
    Id::new("real length")
}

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

    pub fn lines(&self, slot: usize) -> &[Ruler] {
        let link = self.settings.slots[slot].as_ref();
        link.and_then(|l| self.lines.get(l))
            .map_or(&[], Vec::as_slice)
    }

    fn lines_mut(&mut self, slot: usize) -> Option<&mut Vec<Ruler>> {
        let link = self.settings.slots[slot].clone()?;
        Some(self.lines.entry(link).or_default())
    }

    /// The line that the panel is about.
    fn chosen(&self) -> Option<(usize, usize)> {
        self.chosen.filter(|(slot, i)| *i < self.lines(*slot).len())
    }

    /// Whether lines are on the pictures, and will be on saved ones.
    pub fn shows_lines(&self) -> bool {
        self.mode == Mode::Measure || self.keeps_lines
    }

    pub fn remove_chosen(&mut self) {
        if let Some((slot, i)) = self.chosen()
            && let Some(lines) = self.lines_mut(slot)
        {
            lines.remove(i);
            // Go on with the one before it.
            self.chosen = i.checked_sub(1).map(|i| (slot, i));
        }
    }

    /// Once a line is there, a number is its real length. Returns whether
    /// one was typed.
    pub fn typed_length(&self, ctx: &Context) -> bool {
        let wants = |slot: usize| self.mm_per_pixel(slot).is_none();
        if self.mode != Mode::Measure || !self.chosen().is_some_and(|(slot, _)| wants(slot)) {
            return false;
        }
        let digit =
            |e: &Event| matches!(e, Event::Text(t) if t.starts_with(|c: char| c.is_ascii_digit()));
        let typed = ctx.input(|i| i.events.iter().any(digit));
        if typed {
            ctx.memory_mut(|m| m.request_focus(field_id()));
        }
        typed
    }

    /// Draws and changes the measured lines. The front picture comes first.
    pub fn measure(&mut self, painter: &Painter, response: &Response, sheets: &[Sheet]) {
        if !self.shows_lines() {
            return;
        }
        let shown = || sheets.iter().filter(|s| s.area.is_positive());
        let measuring = self.mode == Mode::Measure;
        let primary = PointerButton::Primary;
        if measuring
            && response.drag_started_by(primary)
            && let Some(from) = response.ctx.input(|i| i.pointer.press_origin())
        {
            // Take hold of an end that is close, or start a new line.
            let near = shown().find_map(|sheet| {
                let ends = self.lines(sheet.slot).iter().enumerate();
                let mut ends = ends.flat_map(|(i, line)| [(i, 0, line), (i, 1, line)]);
                let near = |q: Pos2| (sheet.on_screen(q) - from).length() < 14.0;
                let (i, end, line) = ends.find(|(_, end, line)| near(line[*end]))?;
                Some((sheet.slot, Some(i), [line[1 - end], line[end]]))
            });
            let new = || {
                let sheet = shown().find(|s| s.area.contains(from))?;
                Some((sheet.slot, None, [sheet.on_image(from); 2]))
            };
            if let Some((slot, held, line)) = near.or_else(new)
                && let Some(lines) = self.lines_mut(slot)
            {
                let i = held.unwrap_or(lines.len());
                match held {
                    Some(i) => lines[i] = line,
                    None => lines.push(line),
                }
                self.chosen = Some((slot, i));
                self.draws = true;
            }
        }
        // In the live view this runs for each picture on its own.
        let here = |slot: usize| sheets.iter().any(|s| s.slot == slot);
        if !response.dragged_by(primary) {
            if self.chosen.is_none_or(|(slot, _)| here(slot)) {
                self.draws = false;
            }
        } else if self.draws
            && let Some(pointer) = response.interact_pointer_pos()
            && let Some((slot, i)) = self.chosen()
            && let Some(sheet) = shown().find(|s| s.slot == slot)
        {
            let end = sheet.on_image(pointer);
            if let Some(lines) = self.lines_mut(slot) {
                lines[i][1] = end;
            }
        }
        let clicked = response
            .interact_pointer_pos()
            .filter(|_| measuring && response.clicked_by(primary));
        let mut lines = Vec::new();
        for sheet in shown() {
            for (i, line) in self.lines(sheet.slot).iter().enumerate() {
                if let Some(text) = self.measurement(sheet.slot, *line) {
                    let ends = line.map(|q| sheet.on_screen(q));
                    view::ruler(painter, ends, sheet.slot);
                    lines.push((sheet.slot, i, ends, text));
                }
            }
        }
        let ends: Vec<_> = lines.iter().map(|l| l.2).collect();
        let (mut labels, mut removes) = (Vec::new(), false);
        for (slot, i, line, text) in lines {
            let this = Some((slot, i));
            let chosen = measuring && self.chosen == this;
            let placed = view::length(painter, line, &text, chosen, &ends, &labels);
            let Some([label, cross]) = placed else {
                continue;
            };
            labels.push(label);
            if clicked.is_some_and(|p| label.contains(p)) {
                removes = chosen && clicked.is_some_and(|p| cross.contains(p));
                self.chosen = this;
            }
        }
        if removes {
            self.remove_chosen();
        }
    }

    /// The length of a line in pixels of the camera image.
    fn length(&self, slot: usize, [from, to]: Ruler) -> Option<f32> {
        let [w, h] = self.feeds[slot].image.as_ref()?.size;
        Some(((to - from) * vec2(w as f32, h as f32)).length())
    }

    /// The same in words, as a real length if the scale is known.
    pub fn measurement(&self, slot: usize, line: Ruler) -> Option<String> {
        let pixels = self.length(slot, line)?;
        Some(match self.mm_per_pixel(slot) {
            Some(mm) => caption::length_text(mm * pixels),
            // Next to real lengths, say why this one is not.
            None if self.mm_per_pixel(1 - slot).is_some() => format!("{pixels:.0} px, no scale"),
            None => format!("{pixels:.0} px"),
        })
    }

    pub fn measure_panel(&mut self, ui: &mut Ui) {
        let line = self.chosen().and_then(|(slot, i)| {
            let line = self.lines(slot)[i];
            let device = self.feeds[slot].device.clone()?;
            let (pixels, text) = (self.length(slot, line)?, self.measurement(slot, line)?);
            Some((slot, device, pixels, text))
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            match line {
                None => {
                    ui.label("Drag across something to measure it");
                }
                Some((slot, device, pixels, text)) => {
                    let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                    theme::badge(ui.painter(), rect, slot);
                    // As wide as most lengths, so that the rest stays in place.
                    let (font, color) = (theme::strong(14.0), colors().bold);
                    let galley = ui.painter().layout_no_wrap(text, font, color);
                    let wide = galley.size().x.max(52.0);
                    let (rect, _) = ui.allocate_exact_size(vec2(wide, HEIGHT), Sense::hover());
                    let y = (rect.center().y - galley.size().y / 2.0).floor();
                    ui.painter().galley(pos2(rect.min.x, y), galley, color);
                    separator(ui);
                    self.scale_field(ui, slot, device, pixels);
                }
            }
            separator(ui);
            ui.spacing_mut().item_spacing.x = 4.0;
            let keep = Tool::icon(Icon::Blink).selected(self.keeps_lines).hint(
                "Keep the lines in view, and on saved pictures, when done",
                "",
            );
            if ui.add(keep).clicked() {
                self.keeps_lines = !self.keeps_lines;
            }
            let any = (0..2).any(|slot| !self.lines(slot).is_empty());
            let clear = Tool::icon(Icon::Trash)
                .hint("Remove all lines. For only the chosen one, press", "Delete");
            if ui.add_enabled(any, clear).clicked() {
                for slot in 0..2 {
                    if let Some(lines) = self.lines_mut(slot) {
                        lines.clear();
                    }
                }
            }
            ui.add_space(4.0);
            if ui.add(Tool::text("Done")).clicked() {
                self.set_mode(Mode::Look);
            }
        });
    }

    /// Where the real length goes, which sets the scale of a microscope.
    fn scale_field(&mut self, ui: &mut Ui, slot: usize, device: Device, pixels: f32) {
        ui.label(RichText::new("Real length").color(colors().weak));
        let field = TextEdit::singleline(&mut self.known)
            .id(field_id())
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
            self.tell(Toast::new(
                Kind::Good,
                format!("Scale set for {}", LETTERS[slot]),
                "Set it again after changing the magnification.",
            ));
        }
        // The same magnification on both needs measuring only once.
        let wide = |slot: usize| {
            let link = self.settings.slots[slot].as_ref()?;
            self.settings.scopes.get(link)?.wide_mm
        };
        let live = self.feeds.iter().all(|f| !f.still && f.device.is_some());
        if live && let Some(mm) = wide(slot).filter(|mm| wide(1 - slot) != Some(*mm)) {
            let both = Tool::text("Use for both")
                .hint("Both microscopes are set to the same magnification", "");
            if ui.add(both).clicked() {
                self.scale_both(mm);
            }
        }
    }

    /// `mm` is what one point on the screen shows. Keeps clear of what is
    /// `taken`, and returns where the bar is.
    pub fn scale_bar(
        &self,
        painter: &Painter,
        area: Rect,
        mm: Option<f32>,
        taken: &[Rect],
    ) -> Option<Rect> {
        let mm = mm?;
        let grown = self
            .scale_since
            .map_or(1.0, |t| theme::ease(t.elapsed().as_secs_f32() / 0.35));
        if grown < 1.0 {
            painter.ctx().request_repaint();
        }
        view::scale_bar(painter, area, Align2::RIGHT_BOTTOM, mm, grown, taken)
    }
}

fn separator(ui: &mut Ui) {
    ui.add_space(12.0 - GAP);
    ui.add(Separator::default().spacing(1.0));
    ui.add_space(12.0 - GAP);
}

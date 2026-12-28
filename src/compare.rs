//! One picture over the other: revealing, lining up and picking colors.
use eframe::egui::{
    self, Align, Align2, Color32, Context, CursorIcon, DragValue, Key, Layout, Mesh, Modifiers,
    Painter, PointerButton, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};

use crate::{
    align,
    app::{Action, App, GAP, GROUP, MARGIN, Mode},
    header,
    picture::{Alignment, Mix},
    settings::Reveal,
    theme::{self, COLORS, HEIGHT, Icon, Tool, badge, colors, hint, segmented, strong},
    toast,
    view::{self, INSET, WHOLE},
};

/// What a drag on B changes.
#[derive(Clone, Copy, PartialEq)]
pub enum Grip {
    Move,
    Resize,
    Turn,
}

/// Marks what auto-align would go by; nothing under a microscope looks so.
const MATCH: Color32 = Color32::from_rgb(255, 64, 200);
const LOUPE: f32 = 46.0;

/// Where things are on screen in this frame.
#[derive(Clone, Copy)]
struct Place {
    viewport: Rect,
    /// All of A, which may be larger than the view.
    canvas: Rect,
    a: Vec2,
    b: Vec2,
    alignment: Alignment,
}

impl Place {
    fn on_a(self, screen: Pos2) -> Pos2 {
        ((screen - self.canvas.min) / self.canvas.size()).to_pos2()
    }

    fn b_on_screen(self, p: Pos2) -> Pos2 {
        let p = self.alignment.place(p, self.b, self.a);
        self.canvas.min + p.to_vec2() * self.canvas.size()
    }

    fn b_outline(self) -> [Pos2; 4] {
        view::corners(WHOLE, |p| p).map(|(_, p)| self.b_on_screen(p))
    }

    /// The handles for resizing at the corners of B, and the one for turning.
    fn grips(self) -> ([Pos2; 4], Pos2) {
        let center = self.b_on_screen(pos2(0.5, 0.5));
        // They stay in reach when B is larger than the view.
        let reach = self.viewport.shrink(20.0);
        let inward = |p: Pos2, by: f32| reach.clamp(p + (center - p).normalized() * by);
        let outline = self.b_outline();
        let top = outline[0] + (outline[1] - outline[0]) / 2.0;
        (outline.map(|p| inward(p, 20.0)), inward(top, 30.0))
    }

    fn grip_at(self, pointer: Pos2) -> Grip {
        let (corners, turn) = self.grips();
        let near = |p: Pos2| (p - pointer).length() < 16.0;
        if near(turn) {
            Grip::Turn
        } else if corners.into_iter().any(near) {
            Grip::Resize
        } else {
            Grip::Move
        }
    }
}

impl App {
    pub fn compare_shortcuts(&mut self, ctx: &Context) {
        let pressed = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if pressed(Key::A) {
            self.auto_align(ctx);
        }
        if pressed(Key::O) && self.splits() {
            self.toggle_onion();
        }
        if pressed(Key::C) {
            self.toggle_mode(Mode::PickColor);
        }
        if pressed(Key::D) {
            self.toggle_mode(Mode::Adjust);
        }
        if pressed(Key::B) {
            self.settings.reveal = match self.settings.reveal {
                Reveal::Blink => Reveal::LeftRight,
                _ => Reveal::Blink,
            };
        }
        // Counts repeats, so holding a key keeps moving.
        let count = |key| {
            ctx.input_mut(|i| {
                i.count_and_consume_key(Modifiers::NONE, key) as f32
                    + 10.0 * i.count_and_consume_key(Modifiers::SHIFT, key) as f32
            })
        };
        let x = count(Key::ArrowRight) - count(Key::ArrowLeft);
        let y = count(Key::ArrowDown) - count(Key::ArrowUp);
        if self.mode == Mode::Adjust {
            // One pixel of A at a time.
            let step = 1.0 / self.sizes().0.x;
            self.settings.alignment.offset[0] += x * step;
            self.settings.alignment.offset[1] += y * step;
        } else if x + y != 0.0 {
            self.settings.split = (self.settings.split + (x + y) * 0.01).clamp(0.0, 1.0);
        }
    }

    fn splits(&self) -> bool {
        matches!(self.settings.reveal, Reveal::LeftRight | Reveal::TopBottom)
    }

    // --- Controls -----------------------------------------------------------------

    pub fn compare_controls(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = vec2(GAP, 10.0);
        self.reveal_slider(ui);
        let width = ui.available_width();
        let row = vec2(width, HEIGHT + 2.0);
        ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
            self.reveal_choice(ui, width < 1180.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.align_buttons(ui, width < 1000.0);
            });
        });
    }

    fn reveal_slider(&mut self, ui: &mut Ui) {
        let row = vec2(ui.available_width(), 24.0);
        ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
            let mark = |ui: &mut Ui, slot: usize| {
                let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                badge(ui.painter(), rect, slot);
            };
            if self.settings.reveal == Reveal::Blink {
                mark(ui, 0);
                mark(ui, 1);
                ui.add_space(GAP);
                ui.label(RichText::new("Switch every").color(colors().weak));
                let blink = &mut self.settings.blink;
                theme::slider(ui, blink, [0.2, 2.0], false, 220.0);
                *blink = (*blink * 10.0).round() / 10.0;
                ui.label(format!("{blink:.1} s"));
                return;
            }
            let [first, last] = self.order();
            mark(ui, first);
            let blends = self.settings.reveal == Reveal::Blend;
            let taken = if blends { 38.0 + 52.0 } else { 30.0 };
            let width = ui.available_width() - taken;
            let split = &mut self.settings.split;
            let slider = view::split_slider(ui, split, width, [first, last]);
            hint(
                slider,
                if blends {
                    "How much of B is mixed in"
                } else {
                    "Where one picture ends and the other begins"
                },
                "← →",
            );
            mark(ui, last);
            if blends {
                let text = format!("{:.0}% B", self.settings.split * 100.0);
                let right = Layout::right_to_left(Align::Center);
                ui.with_layout(right, |ui| ui.label(text));
            }
        });
    }

    fn reveal_choice(&mut self, ui: &mut Ui, compact: bool) {
        segmented(
            ui,
            &mut self.settings.reveal,
            &[
                (
                    Reveal::LeftRight,
                    Some(Icon::LeftRight),
                    "Left / right",
                    "A on the left, B on the right",
                    "",
                ),
                (
                    Reveal::TopBottom,
                    Some(Icon::TopBottom),
                    "Top / bottom",
                    "A above, B below",
                    "",
                ),
                (
                    Reveal::Blend,
                    Some(Icon::Blend),
                    "Blend",
                    "Both pictures mixed together",
                    "",
                ),
                (
                    Reveal::Blink,
                    Some(Icon::Blink),
                    "Blink",
                    "Switch back and forth. Differences seem to jump",
                    "B",
                ),
            ],
            compact,
        );
        let centered = self.settings.split == 0.5 || self.settings.reveal == Reveal::Blink;
        let center = Tool::icon(Icon::Center).hint("Back to the middle", "");
        if ui.add_enabled(!centered, center).clicked() {
            self.settings.split = 0.5;
        }
        ui.add_space(GROUP - GAP);
        let splits = self.splits();
        let about = if splits {
            "Show the hidden picture through the other one"
        } else {
            "Only for left / right and top / bottom"
        };
        let onion = Tool::new(Icon::Layers, "Onion skin")
            .selected(self.settings.onion && splits)
            .hint(about, "O");
        if ui.add_enabled(splits, onion).clicked() {
            self.toggle_onion();
        }
        if self.settings.onion && splits {
            let width = if compact { 84.0 } else { 120.0 };
            let mut percent = self.settings.onion_strength * 100.0;
            let slider = theme::slider(ui, &mut percent, [0.0, 100.0], false, width);
            let value = DragValue::new(&mut percent)
                .range(0.0..=100.0)
                .max_decimals(0)
                .suffix("%");
            if ui.add(value).changed() || slider.changed() {
                self.settings.onion_strength = percent / 100.0;
            }
            hint(
                slider,
                "How strongly the hidden picture shows. 50% is an even mix",
                "",
            );
        }
    }

    /// Laid out from the right.
    fn align_buttons(&mut self, ui: &mut Ui, compact: bool) {
        let auto = Tool::new(Icon::Align, "Auto-align")
            .primary()
            .hint("Line B up with A. Takes a few seconds", "A");
        if ui.add_enabled(self.can_align(), auto).clicked() {
            self.auto_align(ui.ctx());
        }
        let picking = self.mode == Mode::PickColor;
        if let Some(color) = self.settings.align_color {
            let any = Tool::icon(Icon::Close).hint("Align by everything, not by one color", "");
            if ui.add(any).clicked() {
                self.settings.align_color = None;
                self.set_mode(Mode::Look);
            }
            if swatch(ui, color, picking).clicked() {
                self.toggle_mode(Mode::PickColor);
            }
            if !compact {
                ui.label(RichText::new("By color").color(colors().weak));
            }
        } else {
            let about = "Align by one color only, such as the ink and not the lines \
                         on the paper. Then click that color in either picture";
            let tool = Tool::new(Icon::Eyedropper, "Pick color");
            if ui.add(tool.selected(picking).hint(about, "C")).clicked() {
                self.toggle_mode(Mode::PickColor);
            }
        }
        let tool = Tool::new(Icon::Hand, "Adjust by hand");
        let adjusting = self.mode == Mode::Adjust;
        let tool = tool
            .selected(adjusting)
            .hint("Move, resize and turn B yourself", "D");
        if ui.add(tool).clicked() {
            self.toggle_mode(Mode::Adjust);
        }
    }

    pub fn adjust_panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let alignment = &mut self.settings.alignment;
            let label =
                |ui: &mut Ui, text: &str| ui.label(RichText::new(text).color(colors().weak));
            for (value, text) in alignment.offset.iter_mut().zip(["Across", "Down"]) {
                let mut percent = *value * 100.0;
                label(ui, text);
                let drag = DragValue::new(&mut percent).speed(0.05).suffix("%");
                if ui.add(drag.range(-200.0..=200.0).max_decimals(2)).changed() {
                    *value = percent / 100.0;
                }
            }
            let mut percent = alignment.scale * 100.0;
            label(ui, "Size");
            let drag = DragValue::new(&mut percent).speed(0.1).suffix("%");
            if ui.add(drag.range(5.0..=2000.0).max_decimals(1)).changed() {
                alignment.scale = percent / 100.0;
            }
            label(ui, "Turn");
            ui.add(
                DragValue::new(&mut alignment.degrees)
                    .speed(0.05)
                    .range(-180.0..=180.0)
                    .max_decimals(2)
                    .suffix("°"),
            );
            ui.add_space(GAP);
            let moved = self.is_aligned();
            let reset = Tool::text("Reset").hint("Center B on A again", "");
            if ui.add_enabled(moved, reset).clicked() {
                self.glide_to(Alignment::default());
            }
            if ui.add(Tool::text("Done").primary().hint("", "")).clicked() {
                self.set_mode(Mode::Look);
            }
        });
    }

    // --- The picture ----------------------------------------------------------------

    /// The color under the pointer in one picture, `on_a` being relative to A.
    fn color_under(&self, slot: usize, on_a: Pos2, place: Place) -> Option<[u8; 3]> {
        let image = self.feeds[slot].image.as_ref()?;
        let p = match slot {
            0 => on_a,
            _ => place.alignment.unplace(on_a, place.b, place.a),
        };
        WHOLE
            .contains(p)
            .then(|| align::color_at(image, self.orientation(slot).source(p)))
    }

    /// The one picture that covers everything at the moment, if any.
    fn only(&self, ctx: &Context, reveal: Reveal) -> Option<usize> {
        if !ctx.wants_keyboard_input() && self.mode != Mode::PickColor {
            let held = |key| ctx.input(|i| i.modifiers.is_none() && i.key_down(key));
            if held(Key::Q) {
                return Some(0);
            }
            if held(Key::W) {
                return Some(1);
            }
        }
        if reveal != Reveal::Blink {
            return None;
        }
        let every = self.settings.blink.max(0.1) as f64;
        let turn = ctx.input(|i| i.time) / every;
        ctx.request_repaint_after_secs(((1.0 - turn.fract()) * every) as f32 + 0.002);
        Some(turn as usize % 2)
    }

    pub fn compare(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.spacing_mut().item_spacing.y = GAP;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0 * GROUP;
            ui.columns(2, |columns| {
                for (slot, ui) in columns.iter_mut().enumerate() {
                    header::show(self, ui, slot, actions);
                }
            });
        });
        let (viewport, response, painter) = view::viewport(ui, None);
        let both = self.feeds.iter().all(|f| f.texture.is_some());
        let picking = self.mode == Mode::PickColor;
        let reveal = match self.settings.reveal {
            Reveal::Blend if picking => Reveal::LeftRight,
            Reveal::Blink if picking || !both => Reveal::LeftRight,
            reveal => reveal,
        };
        let (a, b) = self.sizes();
        let slides = matches!(reveal, Reveal::LeftRight | Reveal::TopBottom);
        let pans = self.mode == Mode::Look && !slides;
        let adjusts = self.mode == Mode::Adjust;
        let modified = ui.input(|i| i.modifiers.command || i.modifiers.shift);
        self.compare_zoom
            .interact(&response, viewport, a, pans, !(adjusts && modified));
        let canvas = self.compare_zoom.canvas(viewport, a);
        // The slider spans what is visible, so it stays in reach when zoomed.
        let visible = canvas.intersect(viewport);
        let mut place = Place {
            viewport,
            canvas,
            a,
            b,
            alignment: self.shown_alignment(),
        };
        if adjusts {
            self.adjust(&response, place);
            place.alignment = self.shown_alignment();
        }
        if self.mode == Mode::Look && slides {
            self.slide(&response, visible, reveal);
        }
        let split = self.settings.split;
        let line = visible.lerp_inside(vec2(split, split));
        let on_canvas = (line - canvas.min) / canvas.size();
        self.mix = match reveal {
            Reveal::LeftRight => Mix::LeftRight(on_canvas.x),
            Reveal::TopBottom => Mix::TopBottom(on_canvas.y),
            Reveal::Blend => Mix::Blend(split),
            Reveal::Blink => Mix::Blend(0.5),
        };
        let only = self.only(ui.ctx(), reveal);
        // Which part of an area shows A and which shows B.
        let areas = {
            let (mut area, mut other) = (visible, visible);
            match (only, reveal) {
                (Some(0), _) => other = Rect::NOTHING,
                (Some(_), _) => area = Rect::NOTHING,
                (_, Reveal::LeftRight) => (area.max.x, other.min.x) = (line.x, line.x),
                (_, Reveal::TopBottom) => (area.max.y, other.min.y) = (line.y, line.y),
                _ => {}
            }
            [area, other]
        };
        // Seeing through needs both pictures; one alone is drawn normally.
        let onion = if both && only.is_none() {
            self.onion()
        } else {
            0.0
        };
        let blends = reveal == Reveal::Blend && only.is_none();
        self.draw_pictures(&painter, place, visible, areas, onion, blends);
        let picked = response
            .hover_pos()
            .filter(|_| picking)
            .and_then(|p| self.color_at_pointer(place, areas, p));
        if let Some((_, color)) = picked {
            self.show_matches(ui.ctx(), &painter, place, areas, color);
        }
        for slot in 0..2 {
            if self.feeds[slot].texture.is_none() && areas[slot].is_positive() {
                let mut area = areas[slot];
                if blends {
                    area = area.split_left_right_at_fraction(0.5).0;
                    area = area.translate(vec2(area.width() * slot as f32, 0.0));
                }
                header::placeholder(self, &painter.with_clip_rect(area), area, slot);
            }
        }
        if only.is_none() && slides {
            view::divider(&painter, visible, line, reveal, self.order());
        }
        self.labels(&painter, visible, reveal, only, areas);

        if self.search.is_some() {
            self.show_search(ui.ctx(), &painter, viewport, visible);
        }
        if adjusts {
            show_grips(&painter, place, &response);
        } else {
            self.show_pulse(ui.ctx(), &painter, place);
        }
        if self.feeds[0].texture.is_some() {
            self.scale_bar(&painter, viewport, Align2::RIGHT_BOTTOM, 0, canvas);
            self.measure(&painter, &response, 0, canvas);
        }
        if let (Some((slot, color)), Some(pointer)) = (picked, response.hover_pos()) {
            self.loupe(&painter, place, slot, pointer, color);
            if response.clicked() {
                self.settings.align_color = Some(color);
                self.set_mode(Mode::Look);
                self.auto_align(ui.ctx());
            }
        }
        if let Some(since) = self.flash
            && toast::flash(&painter, visible, since)
        {
            ui.ctx().request_repaint();
        }
        if self.is_aligned() && !adjusts && self.search.is_none() {
            self.alignment_chip(ui, viewport);
        }
        if self.compare_zoom.factor > 1.01 {
            let text = format!("{:.1}×", self.compare_zoom.factor);
            let at = viewport.center_top() + vec2(0.0, INSET);
            view::pill(&painter, at, Align2::CENTER_TOP, &text);
        }
        let grip = self.grip.or(response.hover_pos().map(|p| place.grip_at(p)));
        response.on_hover_cursor(match (self.mode, reveal) {
            (Mode::PickColor | Mode::Measure, _) => CursorIcon::Crosshair,
            (Mode::Adjust, _) => match grip {
                Some(Grip::Resize) => CursorIcon::ResizeNwSe,
                Some(Grip::Turn) => CursorIcon::Alias,
                _ => CursorIcon::Move,
            },
            (_, Reveal::LeftRight) => CursorIcon::ResizeHorizontal,
            (_, Reveal::TopBottom) => CursorIcon::ResizeVertical,
            _ if self.compare_zoom.factor > 1.01 => CursorIcon::Grab,
            _ => CursorIcon::Default,
        });
    }

    fn slide(&mut self, response: &Response, visible: Rect, reveal: Reveal) {
        let Some(pointer) = response.interact_pointer_pos() else {
            return;
        };
        if response.double_clicked() {
            // Meant for the zoom, so take back what its first click did.
            self.settings.split = self.split_before;
            return;
        }
        let clicked = response.clicked();
        if clicked || response.dragged_by(PointerButton::Primary) {
            if clicked {
                self.split_before = self.settings.split;
            }
            let at = (pointer - visible.min) / visible.size();
            let at = if reveal == Reveal::TopBottom {
                at.y
            } else {
                at.x
            };
            self.settings.split = at.clamp(0.0, 1.0);
        }
    }

    fn adjust(&mut self, response: &Response, place: Place) {
        let ctx = &response.ctx;
        let width = place.canvas.width();
        if response.drag_started_by(PointerButton::Primary)
            && let Some(from) = ctx.input(|i| i.pointer.press_origin())
        {
            self.grip = Some(place.grip_at(from));
        }
        let alignment = &mut self.settings.alignment;
        if response.dragged_by(PointerButton::Primary)
            && let Some(now) = response.interact_pointer_pos()
        {
            let center = place.b_on_screen(pos2(0.5, 0.5));
            let (now, moved) = (now - center, response.drag_delta());
            let before = now - moved;
            let middle = Vec2::from(alignment.offset);
            match self.grip {
                Some(Grip::Resize) => {
                    let by = now.length().max(4.0) / before.length().max(4.0);
                    *alignment = alignment.about(middle, by, 0.0);
                }
                Some(Grip::Turn) => {
                    let turned = (now.angle() - before.angle()).to_degrees();
                    *alignment = alignment.about(middle, 1.0, turned);
                }
                _ => alignment.offset = (middle + moved / width).into(),
            }
        } else {
            self.grip = None;
        }
        if let Some(pointer) = response.hover_pos() {
            let (zoom, scroll, shift) =
                ctx.input(|i| (i.zoom_delta(), i.smooth_scroll_delta, i.modifiers.shift));
            let point = (pointer - place.canvas.center()) / width;
            if zoom != 1.0 {
                *alignment = alignment.about(point, zoom.powf(0.4), 0.0);
            }
            if shift && scroll != Vec2::ZERO {
                *alignment = alignment.about(point, 1.0, (scroll.x + scroll.y) / 25.0);
            }
        }
    }

    fn draw_pictures(
        &self,
        painter: &Painter,
        place: Place,
        visible: Rect,
        areas: [Rect; 2],
        onion: f32,
        blends: bool,
    ) {
        let [a_area, b_area] = areas;
        let [a, b] = self.feeds.each_ref().map(|f| f.texture.as_ref());
        if let Some(texture) = a {
            let corners = view::corners(place.canvas, |p| p);
            let area = if onion > 0.0 { visible } else { a_area };
            let painter = painter.with_clip_rect(area);
            view::draw(&painter, texture, corners, self.orientation(0), 1.0);
        }
        if let Some(texture) = b {
            let corners =
                view::corners(place.canvas, |p| place.alignment.place(p, place.b, place.a));
            let opacity = if blends {
                self.settings.split
            } else {
                1.0 - onion
            };
            let mut layers = vec![(b_area, opacity)];
            if onion > 0.0 {
                layers.push((a_area, onion));
            }
            for (area, opacity) in layers {
                let painter = painter.with_clip_rect(area);
                view::draw(&painter, texture, corners, self.orientation(1), opacity);
            }
        }
    }

    /// Letters in the corners of the pictures, each hidden along with its own.
    /// One picture alone also shows its name.
    fn labels(
        &self,
        painter: &Painter,
        visible: Rect,
        reveal: Reveal,
        only: Option<usize>,
        areas: [Rect; 2],
    ) {
        if let Some(slot) = only {
            view::tag(painter, visible, Align2::LEFT_TOP, slot, &self.name(slot));
            return;
        }
        let end = match reveal {
            Reveal::TopBottom => Align2::LEFT_BOTTOM,
            _ => Align2::RIGHT_TOP,
        };
        let [first, last] = self.order();
        let letter = |area: Rect, corner, slot| {
            view::letter(&painter.with_clip_rect(area), visible, corner, slot);
        };
        letter(areas[0], Align2::LEFT_TOP, first);
        letter(areas[1], end, last);
    }

    /// Says how B sits on A, and clears it.
    fn alignment_chip(&mut self, ui: &mut Ui, viewport: Rect) {
        let alignment = self.settings.alignment;
        let text = format!(
            "B on A   {:.1}%   {}",
            alignment.scale * 100.0,
            view::degrees(alignment.degrees)
        );
        let font = egui::FontId::proportional(13.0);
        let galley = ui.painter().layout_no_wrap(text, font, Color32::WHITE);
        let size = vec2(galley.size().x + 44.0, 28.0);
        let rect = Align2::LEFT_BOTTOM.align_size_within_rect(size, viewport.shrink(INSET));
        // In a small window, a message goes first.
        if self.toasts.covers(rect) {
            return;
        }
        let painter = ui.painter_at(viewport);
        painter.rect_filled(rect, 6.0, Color32::from_black_alpha(175));
        let at = pos2(rect.min.x + 10.0, rect.center().y - galley.size().y / 2.0);
        painter.galley(at, galley, Color32::WHITE);
        let cross = Rect::from_min_max(pos2(rect.max.x - 30.0, rect.min.y), rect.max);
        let clear = ui.interact(cross, ui.id().with("clear"), Sense::click());
        clear.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Clear alignment")
        });
        if clear.hovered() {
            painter.rect_filled(cross, 6.0, Color32::from_white_alpha(28));
        }
        Icon::Close.paint(&painter, cross.center(), 10.0, Color32::WHITE);
        let clear = clear.on_hover_cursor(CursorIcon::PointingHand);
        if hint(clear, "Clear the alignment", "").clicked() {
            self.glide_to(Alignment::default());
        }
    }

    fn show_search(&mut self, ctx: &Context, painter: &Painter, viewport: Rect, visible: Rect) {
        let Some(search) = &self.search else { return };
        let seconds = search.since.elapsed().as_secs_f32();
        let done = search.progress.done().clamp(0.0, 1.0);
        ctx.request_repaint();
        // A soft band of light passes over the pictures.
        let x = egui::lerp(visible.x_range(), (seconds / 2.2).fract() * 1.3 - 0.15);
        let wide = visible.width() * 0.12;
        let mut band = Mesh::default();
        for (i, (dx, alpha)) in [(-wide, 0), (0.0, 46), (wide * 0.15, 0)].iter().enumerate() {
            let color = theme::colors().accent.gamma_multiply(*alpha as f32 / 100.0);
            band.colored_vertex(pos2(x + dx, visible.min.y), color);
            band.colored_vertex(pos2(x + dx, visible.max.y), color);
            if i > 0 {
                let at = 2 * i as u32;
                band.add_triangle(at - 2, at - 1, at);
                band.add_triangle(at - 1, at, at + 1);
            }
        }
        painter.with_clip_rect(visible).add(Shape::mesh(band));
        let text = match done {
            d if d < 0.15 => "Reading both pictures",
            d if d < 0.85 => "Looking for matching detail",
            _ => "Fitting them together",
        };
        let cancel = egui::Area::new("search".into())
            .order(egui::Order::Middle)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(viewport.center_bottom() - vec2(0.0, MARGIN))
            .show(ctx, |ui| {
                let row = |ui: &mut Ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                    ring(ui.painter(), rect.center(), 9.0, done);
                    let (rect, _) = ui.allocate_exact_size(vec2(190.0, HEIGHT), Sense::hover());
                    ui.painter().text(
                        rect.left_center(),
                        Align2::LEFT_CENTER,
                        text,
                        strong(14.0),
                        theme::colors().text,
                    );
                    ui.add(Tool::text("Cancel").hint("Leave B where it is", "Esc"))
                        .clicked()
                };
                theme::floating()
                    .show(ui, |ui| ui.horizontal(row).inner)
                    .inner
            });
        if cancel.inner {
            self.cancel_search();
        }
    }

    /// Outlines B for a moment once it has found its place.
    fn show_pulse(&mut self, ctx: &Context, painter: &Painter, place: Place) {
        let Some(since) = self.pulse else { return };
        let t = since.elapsed().as_secs_f32() / 1.5;
        if t >= 1.0 {
            self.pulse = None;
            return;
        }
        ctx.request_repaint();
        let strength = (t * std::f32::consts::PI).sin();
        for (width, strength) in [(7.0_f32, 0.25 * strength), (2.0, strength)] {
            let stroke = Stroke::new(width, COLORS[1].gamma_multiply(strength));
            painter.add(Shape::closed_line(place.b_outline().to_vec(), stroke));
        }
    }

    // --- Picking a color ------------------------------------------------------------

    /// Which picture is under the pointer, and its color there.
    fn color_at_pointer(
        &self,
        place: Place,
        areas: [Rect; 2],
        pointer: Pos2,
    ) -> Option<(usize, [u8; 3])> {
        let slot = areas[1].contains(pointer) as usize;
        Some((slot, self.color_under(slot, place.on_a(pointer), place)?))
    }

    /// Marks everything of about the color under the pointer.
    fn show_matches(
        &mut self,
        ctx: &Context,
        painter: &Painter,
        place: Place,
        areas: [Rect; 2],
        color: [u8; 3],
    ) {
        if self.matches.as_ref().is_none_or(|m| m.0 != color) {
            let masks = self.feeds.each_ref().map(|feed| {
                let mask = align::matches(feed.image.as_ref()?, color, MATCH);
                Some(ctx.load_texture("matches", mask, egui::TextureOptions::LINEAR))
            });
            self.matches = Some((color, masks));
        }
        let Some((_, masks)) = &self.matches else {
            return;
        };
        for (slot, mask) in masks.iter().enumerate() {
            let Some(mask) = mask else { continue };
            let corners = view::corners(place.canvas, |p| match slot {
                0 => p,
                _ => place.alignment.place(p, place.b, place.a),
            });
            let painter = painter.with_clip_rect(areas[slot]);
            view::draw(&painter, mask, corners, self.orientation(slot), 0.5);
        }
    }

    /// The pixels around the pointer, enlarged, in a ring of the color.
    fn loupe(
        &self,
        painter: &Painter,
        place: Place,
        slot: usize,
        pointer: Pos2,
        [r, g, b]: [u8; 3],
    ) {
        let Some(texture) = &self.feeds[slot].texture else {
            return;
        };
        // Up and to the right, unless it would stick out there.
        let (area, room) = (place.viewport, LOUPE * 2.6);
        let side = vec2(
            if pointer.x + room < area.max.x {
                1.0
            } else {
                -1.0
            },
            if pointer.y - room > area.min.y {
                -1.0
            } else {
                1.0
            },
        );
        let center = pointer + side * (LOUPE * 1.25);
        let orientation = self.orientation(slot);
        // Shows a tenth of the size around it, or less when already zoomed in.
        let enlarge = 5.0;
        let source = |d: Vec2| {
            let p = place.on_a(pointer + d / enlarge);
            orientation.source(match slot {
                0 => p,
                _ => place.alignment.unplace(p, place.b, place.a),
            })
        };
        let mut lens = Mesh::with_texture(texture.id());
        let mut vertex = |d: Vec2| {
            lens.vertices.push(egui::epaint::Vertex {
                pos: center + d,
                uv: source(d),
                color: Color32::WHITE,
            });
        };
        vertex(Vec2::ZERO);
        const STEPS: u32 = 48;
        for i in 0..STEPS {
            let angle = i as f32 / STEPS as f32 * std::f32::consts::TAU;
            vertex(Vec2::angled(angle) * LOUPE);
        }
        for i in 0..STEPS {
            lens.add_triangle(0, 1 + i, 1 + (i + 1) % STEPS);
        }
        painter.circle_filled(center, LOUPE + 9.0, Color32::from_black_alpha(150));
        painter.add(Shape::mesh(lens));
        let ring = Stroke::new(7.0_f32, Color32::from_rgb(r, g, b));
        painter.circle_stroke(center, LOUPE - 0.5, ring);
        let edge = Stroke::new(1.5_f32, Color32::WHITE);
        painter.circle_stroke(center, LOUPE + 6.0, edge);
        let target = Rect::from_center_size(center, Vec2::splat(12.0));
        let dark = Stroke::new(3.0_f32, Color32::from_black_alpha(140));
        painter.rect_stroke(target, 2.0, dark, StrokeKind::Middle);
        painter.rect_stroke(target, 2.0, edge, StrokeKind::Middle);
    }
}

fn ring(painter: &Painter, center: Pos2, radius: f32, done: f32) {
    painter.circle_stroke(center, radius, Stroke::new(3.0_f32, theme::colors().line));
    let steps = (done * 48.0).ceil() as usize;
    let points = (0..=steps)
        .map(|i| {
            let part = done * i as f32 / steps.max(1) as f32;
            center + Vec2::angled((part - 0.25) * std::f32::consts::TAU) * radius
        })
        .collect();
    painter.add(Shape::line(points, Stroke::new(3.0_f32, COLORS[1])));
}

fn swatch(ui: &mut Ui, [r, g, b]: [u8; 3], selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(HEIGHT + 6.0, HEIGHT), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            true,
            selected,
            "Pick another color",
        )
    });
    let line = match (selected, response.hovered() || response.has_focus()) {
        (true, _) => Stroke::new(2.0_f32, theme::colors().accent),
        (_, true) => Stroke::new(1.0_f32, theme::colors().bold),
        _ => Stroke::new(1.0_f32, theme::colors().line),
    };
    let color = Color32::from_rgb(r, g, b);
    let painter = ui.painter();
    painter.rect(
        rect,
        theme::RADIUS,
        theme::colors().raised,
        line,
        StrokeKind::Inside,
    );
    painter.rect_filled(rect.shrink(5.0), 3.0, color);
    hint(
        response,
        "Auto-align goes by this color. Click to pick another",
        "C",
    )
}

fn show_grips(painter: &Painter, place: Place, response: &Response) {
    let stroke = Stroke::new(1.5_f32, COLORS[1]);
    painter.add(Shape::closed_line(place.b_outline().to_vec(), stroke));
    let (corners, turn) = place.grips();
    let pointer = response.hover_pos();
    let size = |p: Pos2| match pointer {
        Some(pointer) if (p - pointer).length() < 16.0 => 9.0,
        _ => 7.0,
    };
    let edge = Stroke::new(2.0_f32, COLORS[1]);
    for p in corners {
        let square = Rect::from_center_size(p, Vec2::splat(2.0 * size(p)));
        painter.rect(square, 3.0, Color32::WHITE, edge, StrokeKind::Inside);
    }
    painter.circle(turn, size(turn) + 4.0, Color32::WHITE, edge);
    Icon::Rotate.paint(painter, turn, size(turn) + 5.0, theme::INK);
}

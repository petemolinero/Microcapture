//! One picture over the other: revealing, lining up and picking colors.
use eframe::egui::{
    self, Align, Align2, Color32, Context, CursorIcon, DragValue, Key, Layout, Mesh, Modifiers,
    Painter, PointerButton, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind,
    TextureHandle, Ui, Vec2, pos2, vec2,
};

use crate::{
    align,
    app::{Action, App, GAP, GROUP, Mode},
    header,
    measure::Sheet,
    picture::{Alignment, Mix},
    settings::Reveal,
    theme::{
        self, COLORS, HEIGHT, Icon, Tool, badge, colors, hint, hint_at_pointer, segmented, strong,
    },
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
    /// The divider, for the handles to keep off.
    divider: Option<(Reveal, Pos2)>,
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
    /// Where a corner is out of sight, a smaller one marks the edge that leads
    /// to it.
    fn grips(self) -> (Vec<(Pos2, bool)>, Pos2) {
        let view = self.viewport.shrink(9.0);
        let outline = self.b_outline();
        let corner = |i: usize| {
            let p = outline[i];
            if self.viewport.expand(1.0).contains(p) {
                return Some((view.clamp(p), true));
            }
            let edges = [outline[(i + 1) % 4], outline[(i + 3) % 4]];
            edges
                .into_iter()
                .filter_map(|other| Some((view::clip_line([p, other], view)?[0], false)))
                .min_by(|x, y| (x.0 - p).length().total_cmp(&(y.0 - p).length()))
        };
        let corners = (0..4).filter_map(corner).collect();

        // Inside of the middle of what shows of the upper edge.
        let center = self.b_on_screen(pos2(0.5, 0.5));
        let edge = view::clip_line([outline[0], outline[1]], view);
        let [from, to] = edge.unwrap_or([view.clamp(outline[0]), view.clamp(outline[1])]);
        let along = (outline[1] - outline[0]).normalized();
        let mut inward = along.rot90();
        if inward.dot(center - outline[0]) < 0.0 {
            inward = -inward;
        }
        let mut turn = view
            .shrink(12.0)
            .clamp(from + (to - from) / 2.0 + inward * 28.0);
        match self.divider {
            Some((Reveal::LeftRight, at)) if (turn.x - at.x).abs() < 32.0 => {
                turn += along * (at.x + 48.0 - turn.x) * along.x.signum();
            }
            Some((Reveal::TopBottom, at)) if (turn.y - at.y).abs() < 32.0 => {
                turn.y = at.y + 40.0;
            }
            _ => {}
        }
        (corners, turn)
    }

    fn grip_at(self, pointer: Pos2) -> Grip {
        let (corners, turn) = self.grips();
        let near = |p: Pos2| (p - pointer).length() < 16.0;
        if near(turn) {
            Grip::Turn
        } else if corners.into_iter().any(|(p, _)| near(p)) {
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
                Reveal::Blink => self.before_blink,
                _ => Reveal::Blink,
            };
        }
        // Counts repeats, so holding a key keeps moving. A key without
        // modifiers also matches with Shift, so that comes first.
        let count = |key| {
            ctx.input_mut(|i| {
                let far = i.count_and_consume_key(Modifiers::SHIFT, key);
                10.0 * far as f32 + i.count_and_consume_key(Modifiers::NONE, key) as f32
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
            let split = self.position();
            *split = (*split + (x + y) * 0.01).clamp(0.0, 1.0);
        }
    }

    /// Where the slider is. A blend has a position of its own.
    fn position(&mut self) -> &mut f32 {
        match self.settings.reveal {
            Reveal::Blend => &mut self.settings.blend,
            _ => &mut self.settings.split,
        }
    }

    fn splits(&self) -> bool {
        matches!(self.settings.reveal, Reveal::LeftRight | Reveal::TopBottom)
    }

    // --- Controls -----------------------------------------------------------------

    pub fn compare_controls(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = vec2(GAP, 10.0);
        let width = ui.available_width();
        let row = vec2(width, HEIGHT + 2.0);
        let left = Layout::left_to_right(Align::Center);
        if self.short {
            // One line leaves more room for the picture.
            ui.allocate_ui_with_layout(row, left, |ui| {
                self.reveal_choice(ui, true);
                ui.add_space(GROUP - GAP);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.align_buttons(ui, true);
                    ui.add_space(GROUP - GAP);
                    ui.with_layout(left, |ui| self.reveal_slider(ui));
                });
            });
        } else {
            self.reveal_slider(ui);
            // Labels go once they no longer fit, the least needed ones first.
            // There is always room for the onion skin, so nothing jumps.
            let wide = |tools: &[(Icon, &str)]| {
                let widths = tools
                    .iter()
                    .map(|(i, t)| Tool::new(*i, t).primary().width(ui));
                widths.map(|w| w + GAP).sum::<f32>()
            };
            let modes = wide(&[
                (Icon::LeftRight, "Left / right"),
                (Icon::TopBottom, "Top / bottom"),
                (Icon::Blend, "Blend"),
                (Icon::Blink, "Blink"),
            ]);
            let onion = 40.0 + GROUP + wide(&[(Icon::Layers, "Onion skin")]) + 84.0 + 70.0;
            let auto = wide(&[(Icon::Align, "Auto-align")]);
            let tools = wide(&[(Icon::Hand, "Adjust"), (Icon::Eyedropper, "Pick color")]);
            let full = modes + onion + auto + tools;
            let brief = modes + onion + auto + 80.0;
            ui.allocate_ui_with_layout(row, left, |ui| {
                self.reveal_choice(ui, width < brief);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.align_buttons(ui, width < full);
                });
            });
        }
        if self.settings.reveal != Reveal::Blink {
            self.before_blink = self.settings.reveal;
        }
    }

    fn reveal_slider(&mut self, ui: &mut Ui) {
        let row = vec2(ui.available_width(), 24.0);
        ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
            let mark = |ui: &mut Ui, slot: usize| {
                let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                badge(ui.painter(), rect, slot);
            };
            if self.settings.reveal == Reveal::Blink {
                if !self.short {
                    mark(ui, 0);
                    mark(ui, 1);
                    ui.add_space(GAP);
                }
                ui.label(RichText::new("Switch every").color(colors().weak));
                let blink = &mut self.settings.blink;
                let width = (ui.available_width() - 60.0).clamp(60.0, 220.0);
                theme::slider(ui, blink, [0.2, 2.0], false, width);
                *blink = (*blink * 10.0).round() / 10.0;
                ui.label(format!("{blink:.1} s"));
                return;
            }
            let [first, last] = self.order();
            mark(ui, first);
            let blends = self.settings.reveal == Reveal::Blend;
            let taken = if blends { 38.0 + 52.0 } else { 30.0 };
            let width = ui.available_width() - taken;
            let shown = self.swept;
            let split = self.position();
            let slider = view::split_slider(ui, split, shown, width, [first, last]);
            hint_at_pointer(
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
                let text = format!("{:.0}% B", self.settings.blend * 100.0);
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
        let centered = *self.position() == 0.5 || self.settings.reveal == Reveal::Blink;
        let center = Tool::icon(Icon::Center).hint("Back to the middle", "");
        if ui.add_enabled(!centered, center).clicked() {
            *self.position() = 0.5;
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
            let roomy = ui.ctx().screen_rect().width() > 1200.0;
            let width = if roomy && !compact { 120.0 } else { 84.0 };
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
            let tool = match compact {
                true => Tool::icon(Icon::Eyedropper),
                false => Tool::new(Icon::Eyedropper, "Pick color"),
            };
            if ui.add(tool.selected(picking).hint(about, "C")).clicked() {
                self.toggle_mode(Mode::PickColor);
            }
        }
        let tool = match compact {
            true => Tool::icon(Icon::Hand),
            false => Tool::new(Icon::Hand, "Adjust"),
        };
        let adjusting = self.mode == Mode::Adjust;
        let tool = tool
            .selected(adjusting)
            .hint("Move, resize and turn B by hand", "D");
        if ui.add(tool).clicked() {
            self.toggle_mode(Mode::Adjust);
        }
    }

    pub fn adjust_panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            // Each label next to its own value, which keeps its width.
            ui.spacing_mut().item_spacing.x = 6.0;
            let field = |ui: &mut Ui, text: &str, value: &mut f32, unit: &str, digits: usize| {
                ui.label(RichText::new(text).color(colors().weak));
                let limit = match text {
                    "Size" => 5.0..=2000.0,
                    "Turn" => -180.0..=180.0,
                    _ => -200.0..=200.0,
                };
                let drag = DragValue::new(value)
                    .speed(if text == "Size" { 0.1 } else { 0.05 })
                    .range(limit)
                    .custom_formatter(|v, _| format!("{v:.digits$}").replace('-', "−"))
                    .suffix(unit);
                let changed = ui.add_sized([76.0, HEIGHT], drag).changed();
                ui.add_space(GROUP - 6.0);
                changed
            };
            let alignment = &mut self.settings.alignment;
            for (value, text) in alignment.offset.iter_mut().zip(["Across", "Down"]) {
                let mut percent = *value * 100.0;
                if field(ui, text, &mut percent, "%", 2) {
                    *value = percent / 100.0;
                }
            }
            let mut percent = alignment.scale * 100.0;
            if field(ui, "Size", &mut percent, "%", 1) {
                alignment.scale = percent / 100.0;
            }
            field(ui, "Turn", &mut alignment.degrees, "°", 2);
            let reset = Tool::text("Reset").hint("Center B on A again", "");
            if ui.add_enabled(self.is_aligned(), reset).clicked() {
                self.glide_to(Alignment::default());
            }
            if ui.add(Tool::text("Done").primary()).clicked() {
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
            ui.spacing_mut().item_spacing.x = GROUP;
            ui.columns(2, |columns| {
                for (slot, ui) in columns.iter_mut().enumerate() {
                    let by = self.crossing(ui, slot);
                    ui.with_visual_transform(by, |ui| {
                        header::show(self, ui, slot, actions);
                    });
                }
            });
        });
        let (viewport, response, painter) = view::viewport(ui);
        let picking = self.mode == Mode::PickColor;
        let reveal = self.reveal();
        let both = self.feeds.iter().all(|f| f.texture.is_some());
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
        (self.viewport, self.covered) = (viewport, visible);
        let mut place = Place {
            viewport,
            canvas,
            a,
            b,
            alignment: self.shown_alignment(),
            divider: slides.then(|| {
                let split = self.settings.split;
                (reveal, visible.lerp_inside(vec2(split, split)))
            }),
        };
        if adjusts {
            self.adjust(&response, place);
            place.alignment = self.shown_alignment();
        }
        if self.mode == Mode::Look && slides {
            self.slide(&response, visible, reveal);
        }
        let mut split = match reveal {
            Reveal::Blend => self.settings.blend,
            _ => self.settings.split,
        };
        // The slider follows the divider on its tour.
        self.swept = self.sweeping(ui.ctx(), slides);
        if let Some(swept) = &mut self.swept {
            *swept = (split + *swept).clamp(0.02, 0.98);
            split = *swept;
        }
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
        // What A does not cover is worth seeing while looking at B alone.
        let around = match only {
            Some(1) if reveal != Reveal::Blink => 1.0,
            _ if adjusts => 0.4,
            _ => 0.0,
        };
        if around > 0.0
            && let Some((texture, _)) = self.picture(1)
        {
            let corners = view::corners(canvas, |p| place.alignment.place(p, b, a));
            view::draw(&painter, texture, corners, self.orientation(1), around);
        }
        self.draw_pictures(&painter, place, visible, areas, onion, blends);
        let picked = response
            .hover_pos()
            .filter(|_| picking)
            .and_then(|p| self.color_at_pointer(place, areas, p));
        if let Some((_, color)) = picked {
            self.show_matches(ui.ctx(), &painter, place, areas, color, 0.5);
        }
        self.show_proof(ui.ctx(), &painter, place, visible);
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
        // Clear of the handles in the corners of B.
        let inside = if adjusts {
            visible.shrink(20.0)
        } else {
            visible
        };
        // Whatever floats over the pictures keeps clear of what came before it.
        let mut taken: Vec<Rect> = self.panel.into_iter().collect();
        if only.is_none() && slides {
            taken.push(Rect::from_center_size(
                match reveal {
                    Reveal::LeftRight => pos2(line.x, visible.center().y),
                    _ => pos2(visible.center().x, line.y),
                },
                Vec2::splat(40.0),
            ));
        }
        taken.extend(self.labels(&painter, inside, reveal, only, areas, place));
        if picking {
            let at = viewport.center_top() + vec2(0.0, INSET);
            let text = "Click the color to align by   ·   Esc to cancel";
            taken.push(view::pill(&painter, at, Align2::CENTER_TOP, text));
        }
        if self.compare_zoom.factor > 1.01 {
            // After the first letter, or across from a name that comes and goes.
            let text = format!("{:.1}×", self.compare_zoom.factor);
            let corner = match only {
                None => Align2::LEFT_TOP,
                Some(_) => Align2::RIGHT_TOP,
            };
            let size = view::pill_size(&painter, &text);
            // In line with the letters, which are a little higher.
            let area = inside.shrink(INSET).translate(vec2(0.0, 0.5));
            if let Some(rect) = view::free_spot(size, area, corner, &taken) {
                let at = rect.center();
                taken.push(view::pill(&painter, at, Align2::CENTER_CENTER, &text));
            }
        }

        if self.search.is_some() {
            self.show_sweep(ui.ctx(), &painter, visible);
        }
        if adjusts {
            show_grips(&painter, place, &response);
        } else {
            self.show_pulse(ui.ctx(), &painter, place);
        }
        let mm = match only {
            Some(1) => self.mm_on_a(1).or(self.mm_on_a(0)),
            _ => self.mm_on_a(0).or(self.mm_on_a(1)),
        };
        let mm = mm.map(|mm| mm * a.x / canvas.width());
        if !adjusts {
            taken.extend(self.scale_bar(&painter, visible, mm, &taken));
        }
        let mut sheets = [0, 1].map(|slot| (slot, areas[self.order()[slot]]));
        if blends && split > 0.5 {
            sheets.reverse();
        }
        let on_a = |p: Pos2| canvas.min + p.to_vec2() * canvas.size();
        let on_b = |p: Pos2| place.b_on_screen(p);
        let from_a = |p: Pos2| place.on_a(p);
        let from_b = |p: Pos2| place.alignment.unplace(place.on_a(p), b, a);
        let sheets = sheets.map(|(slot, area)| Sheet {
            slot,
            area: if self.feeds[slot].texture.is_some() {
                area
            } else {
                Rect::NOTHING
            },
            orientation: self.orientation(slot),
            place: if slot == 0 { &on_a } else { &on_b },
            unplace: if slot == 0 { &from_a } else { &from_b },
        });
        self.measure(&painter, &response, &sheets);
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
        if self.is_aligned() && self.mode == Mode::Look && self.search.is_none() {
            if only.is_none() && slides {
                taken.push(match reveal {
                    Reveal::LeftRight => Rect::from_x_y_ranges(line.x..=line.x, visible.y_range()),
                    _ => Rect::from_x_y_ranges(visible.x_range(), line.y..=line.y),
                });
            }
            self.alignment_chip(ui, visible, &taken);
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

    /// After a match, the divider passes over it once. Returns how far it is
    /// from its place.
    fn sweeping(&mut self, ctx: &Context, slides: bool) -> Option<f32> {
        let t = (self.sweep?.elapsed().as_secs_f32() - 0.6) / 1.1;
        let touched = ctx.input(|i| {
            i.pointer.any_down() || i.smooth_scroll_delta != Vec2::ZERO || !i.keys_down.is_empty()
        });
        if t >= 1.0 || touched || !slides || self.onion() > 0.0 {
            self.sweep = None;
            return None;
        }
        ctx.request_repaint();
        Some(0.32 * (theme::ease(t) * std::f32::consts::TAU).sin())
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

    /// What to show of a microscope: its picture, or faintly the last one if
    /// it is lost, so it is clear what is missing.
    pub fn picture(&self, slot: usize) -> Option<(&TextureHandle, f32)> {
        let feed = &self.feeds[slot];
        let lost = feed.lost.as_ref().map(|t| (t, 0.25));
        feed.texture.as_ref().map(|t| (t, 1.0)).or(lost)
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
        if let Some((texture, seen)) = self.picture(0) {
            let corners = view::corners(place.canvas, |p| p);
            let area = if onion > 0.0 { visible } else { a_area };
            let painter = painter.with_clip_rect(area);
            view::draw(&painter, texture, corners, self.orientation(0), seen);
        }
        if let Some((texture, seen)) = self.picture(1) {
            let corners =
                view::corners(place.canvas, |p| place.alignment.place(p, place.b, place.a));
            let opacity = if blends {
                self.settings.blend
            } else {
                1.0 - onion
            };
            let mut layers = vec![(b_area, opacity)];
            if onion > 0.0 {
                layers.push((a_area, onion));
            }
            for (area, opacity) in layers {
                let painter = painter.with_clip_rect(area);
                let opacity = opacity * seen;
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
        place: Place,
    ) -> Vec<Rect> {
        if let Some(slot) = only {
            let mut name = self.name(slot);
            if let Some(frozen) = self.frozen_note(slot) {
                name += &format!("   ·   {frozen}");
            }
            return vec![view::tag(painter, visible, Align2::LEFT_TOP, slot, &name)];
        }
        let (corners, turn) = place.grips();
        let adjusts = self.mode == Mode::Adjust;
        let on_grip = |p: Pos2| {
            let near = |grip: Pos2| (grip - p).abs().max_elem() < 19.0;
            adjusts && (near(turn) || corners.iter().any(|(grip, _)| near(*grip)))
        };
        let end = match reveal {
            Reveal::TopBottom => Align2::LEFT_BOTTOM,
            _ => Align2::RIGHT_TOP,
        };
        let [first, last] = self.order();
        // Where only one picture shows, the letter is on that picture.
        let alone = reveal != Reveal::Blend && self.onion() == 0.0;
        let mut placed = Vec::new();
        let mut letter = |area: Rect, corner, slot| {
            let missing = |p: Pos2| {
                let on_b = place.alignment.unplace(place.on_a(p), place.b, place.a);
                on_grip(p) || (alone && slot == 1 && !WHOLE.contains(on_b))
            };
            let painter = painter.with_clip_rect(area);
            let Some(rect) = view::letter(&painter, visible, corner, slot, missing) else {
                return;
            };
            placed.push(rect.expand(2.0));
            // Next to it, on the side away from the edge.
            if let Some(frozen) = self.frozen_note(slot) {
                let (at, anchor) = if corner == Align2::RIGHT_TOP {
                    (
                        rect.left_center() - vec2(GAP + 2.0, 0.0),
                        Align2::RIGHT_CENTER,
                    )
                } else {
                    (
                        rect.right_center() + vec2(GAP + 2.0, 0.0),
                        Align2::LEFT_CENTER,
                    )
                };
                placed.push(view::pill(&painter, at, anchor, frozen));
            }
        };
        letter(areas[0], Align2::LEFT_TOP, first);
        letter(areas[1], end, last);
        placed
    }

    /// What to write on a picture that stands still.
    pub fn frozen_note(&self, slot: usize) -> Option<&'static str> {
        let feed = &self.feeds[slot];
        match (feed.frozen && !feed.still, feed.error.is_some()) {
            (false, _) => None,
            (_, true) => Some("Frozen, unplugged"),
            _ => Some("Frozen"),
        }
    }

    /// Says how B sits on A, and clears it.
    fn alignment_chip(&mut self, ui: &mut Ui, visible: Rect, taken: &[Rect]) {
        let alignment = self.settings.alignment;
        let mut text = "B moved".to_owned();
        if (alignment.scale - 1.0).abs() >= 0.0005 {
            text += &format!("   {:.1}%", alignment.scale * 100.0);
        }
        if alignment.degrees.abs() >= 0.05 {
            text += &format!("   {}", view::degrees(alignment.degrees));
        }
        let font = egui::FontId::proportional(13.0);
        let galley = ui.painter().layout_no_wrap(text, font, Color32::WHITE);
        let size = vec2(galley.size().x + 44.0, 28.0);
        let area = visible.shrink(INSET);
        let Some(rect) = view::free_spot(size, area, Align2::LEFT_BOTTOM, taken) else {
            return;
        };
        let painter = ui.painter_at(visible);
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

    /// A soft band of light passes over the pictures during a search.
    fn show_sweep(&self, ctx: &Context, painter: &Painter, visible: Rect) {
        let Some(search) = &self.search else { return };
        let seconds = search.since.elapsed().as_secs_f32();
        ctx.request_repaint();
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
    }

    pub fn search_panel(&mut self, ui: &mut Ui) {
        let Some(search) = &self.search else { return };
        let done = search.progress.done().clamp(0.0, 1.0);
        ui.ctx().request_repaint_after_secs(0.05);
        let text = match done {
            d if d < 0.15 => "Reading both pictures",
            d if d < 0.85 => "Looking for matching detail",
            _ => "Fitting them together",
        };
        let row = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (rect, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
            ring(ui.painter(), rect.center(), 8.5, done);
            let (rect, _) = ui.allocate_exact_size(vec2(190.0, HEIGHT), Sense::hover());
            let (font, color) = (strong(14.0), colors().bold);
            let at = rect.left_center();
            ui.painter()
                .text(at, Align2::LEFT_CENTER, text, font, color);
            ui.add(Tool::text("Cancel").hint("Leave B where it is", "Esc"))
                .clicked()
        };
        if ui.horizontal(row).inner {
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
        opacity: f32,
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
            view::draw(&painter, mask, corners, self.orientation(slot), opacity);
        }
    }

    /// After aligning by a color, shows for a moment where both have it.
    fn show_proof(&mut self, ctx: &Context, painter: &Painter, place: Place, visible: Rect) {
        let (Some(since), Some(color)) = (self.proof, self.settings.align_color) else {
            return;
        };
        let t = (since.elapsed().as_secs_f32() - 0.4) / 1.6;
        if t >= 1.0 || self.mode != Mode::Look {
            (self.proof, self.matches) = (None, None);
            return;
        }
        ctx.request_repaint();
        if t > 0.0 {
            let strength = (t * std::f32::consts::PI).sin().sqrt() * 0.55;
            self.show_matches(ctx, painter, place, [visible; 2], color, strength);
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
        Some(pointer) if (p - pointer).length() < 16.0 => 8.5,
        _ => 7.0,
    };
    let edge = Stroke::new(2.0_f32, COLORS[1]);
    for (p, whole) in corners {
        let size = if whole { size(p) } else { size(p) * 0.7 };
        let square = Rect::from_center_size(p, Vec2::splat(2.0 * size));
        painter.rect(square, 3.0, Color32::WHITE, edge, StrokeKind::Inside);
    }
    painter.circle(turn, size(turn) + 4.0, Color32::WHITE, edge);
    Icon::Rotate.paint(painter, turn, size(turn) + 5.0, theme::INK);
}

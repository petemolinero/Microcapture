//! The window: both tabs and the controls they share.
use std::{
    process::Command,
    sync::{
        Arc,
        mpsc::{Receiver, Sender, TryRecvError, channel},
    },
    thread,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align, Align2, Button, CentralPanel, Color32, ColorImage, ComboBox, Context, CursorIcon,
    DragValue, FontData, FontDefinitions, FontFamily, FontId, Frame, Key, Label, Layout, Mesh,
    Painter, PointerButton, Pos2, Rect, Response, RichText, Sense, Slider, Stroke, TextEdit,
    TextureHandle, Theme, TopBottomPanel, Ui, Vec2, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};

use crate::{
    align::{self, Found, Quality},
    camera::Device,
    feed::{Feed, Watcher},
    picture::{self, Alignment, Mix, Orientation},
    settings::{Reveal, Settings, Tab, assign},
};

const LETTERS: [&str; 2] = ["A", "B"];
const COLORS: [Color32; 2] = [
    Color32::from_rgb(245, 165, 36),
    Color32::from_rgb(56, 189, 248),
];
const WARNING: Color32 = Color32::from_rgb(255, 120, 110);
const BACKDROP: Color32 = Color32::from_rgb(12, 13, 15);
const WHOLE: Rect = Rect {
    min: Pos2::ZERO,
    max: pos2(1.0, 1.0),
};

/// Magnification of the picture on screen; does not change what is saved.
#[derive(Clone, Copy)]
struct Zoom {
    factor: f32,
    /// Which point of the picture is centered, relative to its middle.
    pan: Vec2,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            factor: 1.0,
            pan: Vec2::ZERO,
        }
    }
}

impl Zoom {
    fn canvas(self, viewport: Rect, picture: Vec2) -> Rect {
        let size = picture * picture::fit(picture, viewport.size()) * self.factor;
        Rect::from_center_size(viewport.center() - self.pan * size, size)
    }

    fn zoom_at(&mut self, by: f32, pointer: Pos2, viewport: Rect, picture: Vec2) {
        let before = self.canvas(viewport, picture).size();
        self.factor = (self.factor * by).clamp(1.0, 20.0);
        let after = self.canvas(viewport, picture).size();
        let from_center = pointer - viewport.center();
        self.pan += from_center / before - from_center / after;
        self.limit();
    }

    fn limit(&mut self) {
        let most = Vec2::splat(0.5 * (1.0 - 1.0 / self.factor));
        self.pan = self.pan.clamp(-most, most);
    }

    fn interact(&mut self, response: &Response, viewport: Rect, picture: Vec2, primary: bool) {
        if let Some(pointer) = response.hover_pos() {
            let by = response
                .ctx
                .input(|i| i.zoom_delta() * (i.smooth_scroll_delta.y / 250.0).exp());
            if by != 1.0 {
                self.zoom_at(by, pointer, viewport, picture);
            }
        }
        if response.dragged_by(PointerButton::Secondary)
            || response.dragged_by(PointerButton::Middle)
            || (primary && response.dragged_by(PointerButton::Primary))
        {
            self.pan -= response.drag_delta() / self.canvas(viewport, picture).size();
            self.limit();
        }
        if response.double_clicked() {
            *self = Self::default();
        }
    }
}

/// Text for the footer, as good or bad news.
type Outcome = Result<String, String>;

enum Action {
    Choose(usize, Device),
    Resize(usize, Option<[usize; 2]>),
    Snapshot(usize),
}

/// Which cameras are A and B and how they are turned. An alignment only makes
/// sense for the arrangement it was made for.
type Arrangement = ([Option<String>; 2], [Orientation; 2]);

pub struct App {
    settings: Settings,
    saved: Settings,
    last_save: Instant,
    watcher: Watcher,
    devices: Vec<Device>,
    feeds: [Feed; 2],
    zooms: [Zoom; 2],
    compare_zoom: Zoom,
    aligning: bool,
    /// The next click on a picture chooses the color to align by.
    picking: bool,
    /// An automatic alignment that is still being worked out.
    search: Option<(Receiver<Option<Found>>, Arrangement)>,
    /// The alignment to go back to after an automatic one.
    undo: Option<(Alignment, Arrangement)>,
    mix: Mix,
    message: Option<(Outcome, Instant)>,
    results: (Sender<Outcome>, Receiver<Outcome>),
}

impl App {
    pub fn new(ctx: &Context) -> Self {
        ctx.set_theme(Theme::Dark);
        // The Windows font covers more languages in microscope names.
        if let Ok(font) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
            let mut fonts = FontDefinitions::default();
            fonts
                .font_data
                .insert("segoe".into(), Arc::new(FontData::from_owned(font)));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "segoe".into());
            ctx.set_fonts(fonts);
        }
        ctx.all_styles_mut(|style| {
            style.visuals.widgets.noninteractive.fg_stroke.color = Color32::from_gray(200);
            style.spacing.button_padding = vec2(9.0, 5.0);
            style.spacing.interact_size.y = 28.0;
            style.spacing.item_spacing = vec2(8.0, 7.0);
            for font in style.text_styles.values_mut() {
                font.size *= 1.1;
            }
        });
        let settings = Settings::load();
        Self {
            saved: settings.clone(),
            settings,
            last_save: Instant::now(),
            watcher: Watcher::start(ctx),
            devices: Vec::new(),
            feeds: Default::default(),
            zooms: Default::default(),
            compare_zoom: Zoom::default(),
            aligning: false,
            picking: false,
            search: None,
            undo: None,
            mix: Mix::LeftRight(0.5),
            message: None,
            results: channel(),
        }
    }

    fn name(&self, slot: usize) -> String {
        let name = self.settings.slots[slot]
            .as_ref()
            .and_then(|link| self.settings.scopes.get(link))
            .map(|s| s.name.trim())
            .unwrap_or_default();
        if name.is_empty() {
            format!("Microscope {}", LETTERS[slot])
        } else {
            name.into()
        }
    }

    fn orientation(&self, slot: usize) -> Orientation {
        self.settings.slots[slot]
            .as_ref()
            .and_then(|link| self.settings.scopes.get(link))
            .map(|s| s.orientation)
            .unwrap_or_default()
    }

    /// The size of a picture as displayed, or a stand-in until one arrives.
    fn size(&self, slot: usize) -> Option<Vec2> {
        let image = self.feeds[slot].image.as_ref()?;
        Some(self.orientation(slot).size(image.size))
    }

    fn open(&mut self, slot: usize, device: Device, ctx: &Context) {
        let size = self.settings.scope(&device).size;
        self.settings.slots[slot] = Some(device.link.clone());
        self.feeds[slot].open(device, size, ctx);
    }

    fn swap(&mut self) {
        let a = self.size(0).or(self.size(1)).unwrap_or(vec2(4.0, 3.0));
        let b = self.size(1).unwrap_or(a);
        self.settings.alignment = self.settings.alignment.swapped(b, a);
        self.settings.slots.swap(0, 1);
        self.feeds.swap(0, 1);
        self.zooms.swap(0, 1);
    }

    fn apply(&mut self, action: Action, ctx: &Context) {
        match action {
            Action::Choose(slot, device) => {
                if self.feeds[1 - slot].device.as_ref() == Some(&device) {
                    self.swap();
                } else {
                    self.open(slot, device, ctx);
                }
            }
            Action::Resize(slot, size) => {
                if let Some(device) = self.feeds[slot].device.clone() {
                    self.settings.scope(&device).size = size;
                    self.open(slot, device, ctx);
                }
            }
            Action::Snapshot(slot) => {
                if let Some(image) = self.feeds[slot].image.clone() {
                    let orientation = self.orientation(slot);
                    let label = format!("{}_{}", LETTERS[slot], self.name(slot));
                    let contrast = self.settings.contrast;
                    self.save(label, ctx, move || {
                        let image = picture::with_contrast(&image, contrast);
                        picture::oriented(&image, orientation)
                    });
                }
            }
        }
    }

    fn arrangement(&self) -> Arrangement {
        let orientations = [self.orientation(0), self.orientation(1)];
        (self.settings.slots.clone(), orientations)
    }

    /// Works out the alignment from the current pictures, in the background.
    fn auto_align(&mut self, ctx: &Context) {
        if self.search.is_some() {
            return;
        }
        if let [Some(a), Some(b)] = self.feeds.each_ref().map(|f| f.image.clone()) {
            let (a_turn, b_turn) = (self.orientation(0), self.orientation(1));
            let start = self.settings.alignment;
            let color = self.settings.align_color;
            let (sender, receiver) = channel();
            let ctx = ctx.clone();
            thread::spawn(move || {
                let _ = sender.send(align::align((&a, a_turn), (&b, b_turn), start, color));
                ctx.request_repaint();
            });
            self.search = Some((receiver, self.arrangement()));
        }
    }

    fn finish_auto_align(&mut self) {
        let Some((receiver, arrangement)) = &self.search else {
            return;
        };
        let found = match receiver.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(found) => found,
            Err(TryRecvError::Disconnected) => {
                self.search = None;
                self.notify(Err("Auto-align stopped unexpectedly".into()));
                return;
            }
        };
        let current = self.arrangement();
        let changed = *arrangement != current;
        self.search = None;
        let message = match found {
            _ if changed => Err("The view changed during auto-align, so try it again".into()),
            None if self.settings.align_color.is_some() => Err(
                "Auto-align found nothing of that color that lines up, so B was not moved. \
                 Try another color, or any color"
                    .into(),
            ),
            None => Err(
                "Auto-align found nothing that lines up, so B was not moved. \
                 Try moving B close by hand first"
                    .into(),
            ),
            Some(found) => {
                self.undo = Some((self.settings.alignment, current));
                self.settings.alignment = found.alignment;
                let how = format!(
                    "size {:.1}%, turn {:.1}°",
                    found.alignment.scale * 100.0,
                    found.alignment.degrees
                );
                Ok(match found.quality {
                    Quality::Detail => format!("Aligned B to A on fine detail ({how})"),
                    Quality::Shape => format!(
                        "Lined up similar shapes ({how}). They are not identical, \
                         so check it by eye"
                    ),
                    Quality::Pattern => format!(
                        "Rough alignment only ({how}). The general pattern lines up, \
                         but the fine detail only partly, so check it by eye"
                    ),
                })
            }
        };
        self.notify(message);
    }

    /// How much of the hidden microscope shows through the split.
    fn onion(&self) -> f32 {
        // Colors are picked from one picture, so show them unmixed.
        if self.settings.onion && self.settings.reveal != Reveal::Blend && !self.picking {
            self.settings.onion_strength.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Which microscope is the more visible one before and after the divider.
    /// A strong onion skin shows mostly the picture from the other side.
    fn order(&self) -> [usize; 2] {
        let both = self.feeds.iter().all(|f| f.texture.is_some());
        if both && self.onion() > 0.5 {
            [1, 0]
        } else {
            [0, 1]
        }
    }

    fn save_comparison(&self, ctx: &Context) {
        if let [Some(a), Some(b)] = self.feeds.each_ref().map(|f| f.image.clone()) {
            let (a_turn, b_turn) = (self.orientation(0), self.orientation(1));
            let (alignment, mix, onion) = (self.settings.alignment, self.mix, self.onion());
            let label = format!("Compare_{}_{}", self.name(0), self.name(1));
            let contrast = self.settings.contrast;
            self.save(label, ctx, move || {
                let [a, b] = [a, b].map(|image| picture::with_contrast(&image, contrast));
                picture::combined((&a, a_turn), (&b, b_turn), alignment, mix, onion)
            });
        }
    }

    fn save(
        &self,
        label: String,
        ctx: &Context,
        render: impl FnOnce() -> ColorImage + Send + 'static,
    ) {
        let path = picture::folder().join(picture::file_name(&label));
        let sender = self.results.0.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = picture::save(&render(), &path)
                .map(|()| format!("Saved {}", path.display()))
                .map_err(|e| format!("Could not save the picture: {e:#}"));
            let _ = sender.send(result);
            ctx.request_repaint();
        });
    }

    fn snapshot(&mut self, ctx: &Context) {
        match self.settings.tab {
            Tab::Live => (0..2).for_each(|i| self.apply(Action::Snapshot(i), ctx)),
            Tab::Compare => self.save_comparison(ctx),
        }
    }

    fn freeze(&mut self) {
        let frozen = !self.feeds.iter().all(|f| f.frozen);
        for feed in &mut self.feeds {
            feed.frozen = frozen;
        }
    }

    fn refresh(&mut self, ctx: &Context) {
        match self.watcher.changed() {
            Some(Ok(devices)) => {
                let wanted = assign(&self.settings.slots, &devices);
                self.devices = devices;
                for (slot, device) in wanted.into_iter().enumerate() {
                    if let Some(device) = device
                        && self.feeds[slot].device.as_ref() != Some(&device)
                    {
                        self.open(slot, device, ctx);
                    }
                }
            }
            Some(Err(e)) => self.notify(Err(format!("Could not look for cameras: {e}"))),
            None => {}
        }
        for feed in &mut self.feeds {
            feed.update(ctx, self.settings.contrast);
        }
        self.finish_auto_align();
        while let Ok(result) = self.results.1.try_recv() {
            self.notify(result);
        }
        if self.settings != self.saved && self.last_save.elapsed() > Duration::from_secs(2) {
            self.store();
        }
        // Notice stalled cameras and expiring messages without new pictures.
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn notify(&mut self, message: Outcome) {
        self.message = Some((message, Instant::now()));
    }

    fn store(&mut self) {
        self.last_save = Instant::now();
        match self.settings.save() {
            Ok(()) => self.saved = self.settings.clone(),
            Err(e) => self.notify(Err(format!("Could not save settings: {e:#}"))),
        }
    }

    fn shortcuts(&mut self, ctx: &Context) {
        if ctx.wants_keyboard_input() || ctx.memory(|m| m.any_popup_open()) {
            return;
        }
        let pressed = |key| ctx.input(|i| i.modifiers.is_none() && i.key_pressed(key));
        if pressed(Key::Num1) {
            self.settings.tab = Tab::Live;
        }
        if pressed(Key::Num2) {
            self.settings.tab = Tab::Compare;
        }
        if pressed(Key::Space) {
            self.freeze();
        }
        if pressed(Key::X) {
            self.swap();
        }
        if pressed(Key::S) {
            self.snapshot(ctx);
        }
        if self.settings.tab == Tab::Compare {
            if pressed(Key::A) {
                self.auto_align(ctx);
            }
            if pressed(Key::C) {
                self.picking = !self.picking;
            }
            if pressed(Key::Escape) {
                self.picking = false;
            }
            if pressed(Key::O) && self.settings.reveal != Reveal::Blend {
                self.settings.onion = !self.settings.onion;
            }
            let step = |less, more| pressed(more) as i8 as f32 - pressed(less) as i8 as f32;
            let step = vec2(
                step(Key::ArrowLeft, Key::ArrowRight),
                step(Key::ArrowUp, Key::ArrowDown),
            );
            if self.aligning {
                // One pixel of A at a time.
                let width = self.size(0).map_or(1000.0, |s| s.x);
                self.settings.alignment.offset[0] += step.x / width;
                self.settings.alignment.offset[1] += step.y / width;
            } else {
                self.settings.split =
                    (self.settings.split + (step.x + step.y) * 0.01).clamp(0.0, 1.0);
            }
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for (tab, text) in [(Tab::Live, "Live feeds"), (Tab::Compare, "Compare")] {
                let selected = self.settings.tab == tab;
                let button = Button::new(RichText::new(text).size(17.0)).selected(selected);
                if ui.add(button.min_size(vec2(120.0, 34.0))).clicked() {
                    self.settings.tab = tab;
                }
            }
            ui.add_space(8.0);
            let reset = Button::new("Contrast").frame(false);
            if ui.add(reset).on_hover_text("Click to reset").clicked() {
                self.settings.contrast = 1.0;
            }
            ui.spacing_mut().slider_width = (ui.available_width() - 520.0).clamp(70.0, 160.0);
            let mut percent = self.settings.contrast * 100.0;
            let slider = Slider::new(&mut percent, 25.0..=400.0)
                .logarithmic(true)
                .fixed_decimals(0)
                .suffix("%");
            if ui.add(slider).changed() {
                self.settings.contrast = percent / 100.0;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Open pictures").clicked() {
                    let folder = picture::folder();
                    let opened = std::fs::create_dir_all(&folder)
                        .and_then(|()| Command::new("explorer").arg(folder).spawn());
                    if let Err(e) = opened {
                        self.notify(Err(format!("Could not open the folder: {e}")));
                    }
                }
                let (text, ready) = match self.settings.tab {
                    Tab::Live => ("Save both", self.feeds.iter().any(|f| f.image.is_some())),
                    Tab::Compare => (
                        "Save comparison",
                        self.feeds.iter().all(|f| f.image.is_some()),
                    ),
                };
                if ui
                    .add_enabled(ready, Button::new(text))
                    .on_hover_text("S")
                    .clicked()
                {
                    self.snapshot(ui.ctx());
                }
                let frozen = self.feeds.iter().all(|f| f.frozen);
                let text = if frozen { "Resume both" } else { "Freeze both" };
                if ui.button(text).on_hover_text("Space").clicked() {
                    self.freeze();
                }
                if ui.button("Swap A and B").on_hover_text("X").clicked() {
                    self.swap();
                }
            });
        });
    }

    fn footer(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            match &self.message {
                Some((message, at)) if at.elapsed() < Duration::from_secs(8) => {
                    let text = match message {
                        Ok(text) => RichText::new(text),
                        Err(text) => RichText::new(text).color(WARNING),
                    };
                    ui.add(Label::new(text).truncate());
                }
                _ => {
                    let drag = match self.settings.tab {
                        Tab::Live => "Drag to pan",
                        Tab::Compare if self.picking => {
                            "Click the color to align by in either picture, Esc to cancel"
                        }
                        Tab::Compare if self.aligning => {
                            "Drag or use arrow keys to move B, right-drag to pan"
                        }
                        Tab::Compare => "Drag to reveal, right-drag to pan",
                    };
                    let onion = match self.settings.tab {
                        Tab::Live => "",
                        Tab::Compare => ", O onion skin, A auto-align, C color",
                    };
                    ui.add(Label::new(RichText::new(format!(
                        "Scroll to zoom, double-click to reset.  {drag}.  Keys: 1 / 2 tabs, Space freeze, S save, X swap{onion}"
                    )).weak())
                    .truncate(),
                    );
                }
            };
        });
    }

    /// The identity and controls of one microscope, the same in both tabs.
    fn header(&mut self, ui: &mut Ui, slot: usize, actions: &mut Vec<Action>) {
        let device = self.feeds[slot].device.clone();
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
            badge(ui.painter(), rect, slot);
            if let Some(device) = &device {
                let name = &mut self.settings.scope(device).name;
                ui.add(
                    TextEdit::singleline(name)
                        .id_salt(("name", slot))
                        .hint_text("Name this microscope")
                        .margin(vec2(8.0, 6.0))
                        .desired_width((ui.available_width() * 0.45).min(260.0)),
                );
            }
            let label = device
                .as_ref()
                .map_or("Choose a camera".into(), Device::label);
            ComboBox::from_id_salt(("device", slot))
                .selected_text(label)
                .width(ui.available_width())
                .truncate()
                .show_ui(ui, |ui| {
                    if self.devices.is_empty() {
                        ui.weak("No cameras found");
                    }
                    for other in &self.devices {
                        let selected = device.as_ref() == Some(other);
                        if ui.selectable_label(selected, other.label()).clicked() && !selected {
                            actions.push(Action::Choose(slot, other.clone()));
                        }
                    }
                });
        });
        ui.horizontal(|ui| {
            let Some(device) = &device else {
                ui.weak("Not connected");
                return;
            };
            let feed = &mut self.feeds[slot];
            let scope = self.settings.scope(device);
            let text = |size: Option<[usize; 2]>| match size {
                None => "Auto".to_owned(),
                Some([w, h]) => format!("{w} × {h}"),
            };
            ComboBox::from_id_salt(("size", slot))
                .selected_text(text(scope.size))
                .width(105.0)
                .show_ui(ui, |ui| {
                    let sizes = feed.modes.iter().map(|m| (Some(m.size), m.fps));
                    for (size, fps) in std::iter::once((None, 0)).chain(sizes) {
                        let label = match size {
                            None => "Auto (smooth)".into(),
                            _ => format!("{}, {fps} fps", text(size)),
                        };
                        let selected = scope.size == size;
                        if ui.selectable_label(selected, label).clicked() && !selected {
                            actions.push(Action::Resize(slot, size));
                        }
                    }
                })
                .response
                .on_hover_text("Camera resolution");
            if ui.button("Rotate").clicked() {
                scope.orientation.rotate();
            }
            ui.toggle_value(&mut scope.orientation.mirror, "Mirror");
            ui.toggle_value(&mut feed.frozen, "Freeze");
            if ui
                .add_enabled(feed.image.is_some(), Button::new("Save"))
                .clicked()
            {
                actions.push(Action::Snapshot(slot));
            }
            let status = match (&feed.error, feed.frozen, &feed.image) {
                (Some(_), _, _) => RichText::new("Reconnecting").color(WARNING),
                (_, true, _) => RichText::new("Frozen").color(COLORS[slot]),
                (_, _, None) => RichText::new("Connecting").weak(),
                (_, _, Some(image)) => {
                    let [w, h] = image.size;
                    let rate = if feed.fps > 0.0 {
                        format!(", {:.0} fps", feed.fps)
                    } else {
                        String::new()
                    };
                    RichText::new(format!("Live {w} × {h}{rate}")).weak()
                }
            };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let shown = ui.add(Label::new(status).truncate());
                if let Some(error) = &feed.error {
                    shown.on_hover_text(error);
                }
            });
        });
    }

    fn placeholder(&self, painter: &Painter, area: Rect, slot: usize) {
        let feed = &self.feeds[slot];
        let text = match (&feed.device, &feed.error) {
            (None, _) => format!(
                "Microscope {} is not connected.\nPlug it in, or choose a camera above.",
                LETTERS[slot]
            ),
            (_, Some(e)) => format!("Trying to reconnect to {}.\n{e}", self.name(slot)),
            _ => format!("Connecting to {}", self.name(slot)),
        };
        let galley = painter.layout(
            text,
            FontId::proportional(16.0),
            Color32::GRAY,
            (area.width() - 32.0).max(80.0),
        );
        painter.galley(
            area.center() - galley.size() / 2.0,
            galley,
            Color32::PLACEHOLDER,
        );
    }

    fn live(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        // A wider gap keeps the two sets of controls visibly apart.
        let spacing = std::mem::replace(&mut ui.spacing_mut().item_spacing.x, 20.0);
        ui.columns(2, |columns| {
            for (slot, ui) in columns.iter_mut().enumerate() {
                ui.spacing_mut().item_spacing.x = spacing;
                self.header(ui, slot, actions);
                let (viewport, response) =
                    ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
                let painter = ui.painter_at(viewport);
                painter.rect_filled(viewport, 0.0, BACKDROP);
                if let (Some(size), Some(texture)) = (self.size(slot), &self.feeds[slot].texture) {
                    self.zooms[slot].interact(&response, viewport, size, true);
                    let canvas = self.zooms[slot].canvas(viewport, size);
                    let corners = corners(canvas, |p| p);
                    draw(&painter, texture, corners, self.orientation(slot), 1.0);
                    if self.zooms[slot].factor > 1.0 {
                        response.on_hover_cursor(CursorIcon::Grab);
                    }
                } else {
                    self.placeholder(&painter, viewport, slot);
                }
                tag(&painter, viewport, Align2::LEFT_TOP, slot, &self.name(slot));
            }
        });
    }

    fn compare_controls(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
            let [first, last] = self.order();
            badge(ui.painter(), rect, first);
            ui.spacing_mut().slider_width = ui.available_width() - 36.0;
            ui.add(Slider::new(&mut self.settings.split, 0.0..=1.0).show_value(false));
            let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
            badge(ui.painter(), rect, last);
        });
        // Wraps in a narrow window once the alignment controls are open.
        ui.horizontal_wrapped(|ui| {
            for (reveal, text) in [
                (Reveal::LeftRight, "Left / right"),
                (Reveal::TopBottom, "Top / bottom"),
                (Reveal::Blend, "Blend"),
            ] {
                ui.selectable_value(&mut self.settings.reveal, reveal, text);
            }
            if ui.button("Center").clicked() {
                self.settings.split = 0.5;
            }
            ui.separator();
            // A blend already shows both microscopes everywhere.
            ui.add_enabled_ui(self.settings.reveal != Reveal::Blend, |ui| {
                ui.toggle_value(&mut self.settings.onion, "Onion skin")
                    .on_hover_text("Show the hidden microscope faintly through the other (O)")
                    .on_disabled_hover_text("Blend already shows both microscopes");
            });
            if self.settings.onion && self.settings.reveal != Reveal::Blend {
                ui.spacing_mut().slider_width = 110.0;
                let mut percent = self.settings.onion_strength * 100.0;
                let slider = Slider::new(&mut percent, 0.0..=100.0)
                    .fixed_decimals(0)
                    .suffix("%");
                let slider = ui.add(slider).on_hover_text(
                    "How strongly the hidden microscope shows. 50% is an even mix; \
                     beyond that it is the stronger one",
                );
                if slider.changed() {
                    self.settings.onion_strength = percent / 100.0;
                }
            }
            ui.separator();
            let ready = self.search.is_none() && self.feeds.iter().all(|f| f.image.is_some());
            let text = if self.search.is_some() {
                "Aligning…"
            } else {
                "Auto-align"
            };
            if ui
                .add_enabled(ready, Button::new(text))
                .on_hover_text("Line B up with A by itself (A). Takes a few seconds")
                .clicked()
            {
                self.auto_align(ui.ctx());
            }
            self.color_choice(ui);
            if let Some((before, arrangement)) = self.undo.clone()
                && arrangement == self.arrangement()
                && ui
                    .button("Undo")
                    .on_hover_text("Go back to the alignment before auto-align")
                    .clicked()
            {
                self.settings.alignment = before;
                self.undo = None;
            }
            ui.toggle_value(&mut self.aligning, "Align B")
                .on_hover_text("Move, resize and turn B until it lines up with A");
            if self.aligning {
                let alignment = &mut self.settings.alignment;
                for (value, label) in alignment.offset.iter_mut().zip(["X", "Y"]) {
                    let mut percent = *value * 100.0;
                    ui.label(label);
                    let drag = DragValue::new(&mut percent).speed(0.05).suffix("%");
                    if ui.add(drag.range(-100.0..=100.0).max_decimals(2)).changed() {
                        *value = percent / 100.0;
                    }
                }
                let mut percent = alignment.scale * 100.0;
                ui.label("Size");
                let drag = DragValue::new(&mut percent).speed(0.1).suffix("%");
                if ui.add(drag.range(10.0..=1000.0).max_decimals(1)).changed() {
                    alignment.scale = percent / 100.0;
                }
                ui.label("Turn");
                ui.add(
                    DragValue::new(&mut alignment.degrees)
                        .speed(0.05)
                        .range(-180.0..=180.0)
                        .max_decimals(2)
                        .suffix("°"),
                );
                if ui.button("Reset").clicked() {
                    *alignment = Alignment::default();
                }
            }
        });
    }

    /// Shows and changes which color auto-align goes by.
    fn color_choice(&mut self, ui: &mut Ui) {
        let hint = "Align only what has a certain color, such as the ink and not the \
                    lines on the paper. Click here, then click that color in either picture (C)";
        let Some([r, g, b]) = self.settings.align_color else {
            ui.toggle_value(&mut self.picking, "Pick color")
                .on_hover_text(hint);
            return;
        };
        let swatch = Button::new("    ")
            .fill(Color32::from_rgb(r, g, b))
            .stroke((
                2.0,
                if self.picking {
                    Color32::WHITE
                } else {
                    Color32::GRAY
                },
            ));
        if ui
            .add(swatch)
            .on_hover_text("Auto-align goes by this color. Click to pick another (C)")
            .clicked()
        {
            self.picking = !self.picking;
        }
        if ui
            .button("Any color")
            .on_hover_text("Let auto-align use everything again")
            .clicked()
        {
            self.settings.align_color = None;
            self.picking = false;
        }
    }

    /// The color under the pointer in one picture. `on_a` is relative to A.
    fn color_under(&self, slot: usize, on_a: Pos2) -> Option<[u8; 3]> {
        let image = self.feeds[slot].image.as_ref()?;
        let p = match slot {
            0 => on_a,
            _ => {
                let a_size = self.size(0).or(self.size(1))?;
                let alignment = self.settings.alignment;
                alignment.unplace(on_a, self.size(1)?, a_size)
            }
        };
        WHOLE
            .contains(p)
            .then(|| align::color_at(image, self.orientation(slot).source(p)))
    }

    fn compare(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        // A wider gap keeps the two sets of controls visibly apart.
        let spacing = std::mem::replace(&mut ui.spacing_mut().item_spacing.x, 20.0);
        ui.columns(2, |columns| {
            for (slot, ui) in columns.iter_mut().enumerate() {
                ui.spacing_mut().item_spacing.x = spacing;
                self.header(ui, slot, actions);
            }
        });
        let (viewport, response) =
            ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let painter = ui.painter_at(viewport);
        painter.rect_filled(viewport, 0.0, BACKDROP);

        let a_size = self.size(0).or(self.size(1)).unwrap_or(vec2(4.0, 3.0));
        let b_size = self.size(1).unwrap_or(a_size);
        let mut reveal = self.settings.reveal;
        if self.picking && reveal == Reveal::Blend {
            reveal = Reveal::LeftRight;
        }
        let pans = reveal == Reveal::Blend && !self.aligning;
        self.compare_zoom
            .interact(&response, viewport, a_size, pans);
        let canvas = self.compare_zoom.canvas(viewport, a_size);
        // The slider spans what is visible, so it stays in reach when zoomed.
        let visible = canvas.intersect(viewport);
        if self.picking {
            // Handled below, once it is known which picture is where.
        } else if self.aligning {
            if response.dragged_by(PointerButton::Primary) {
                let moved = response.drag_delta() / canvas.width();
                self.settings.alignment.offset[0] += moved.x;
                self.settings.alignment.offset[1] += moved.y;
            }
        } else if (response.dragged_by(PointerButton::Primary) || response.clicked())
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let at = (pointer - visible.min) / visible.size();
            match reveal {
                Reveal::LeftRight => self.settings.split = at.x.clamp(0.0, 1.0),
                Reveal::TopBottom => self.settings.split = at.y.clamp(0.0, 1.0),
                Reveal::Blend => {}
            }
        }

        let split = self.settings.split;
        let line = visible.lerp_inside(vec2(split, split));
        let on_canvas = (line - canvas.min) / canvas.size();
        let (mut a_area, mut b_area) = (visible, visible);
        self.mix = match reveal {
            Reveal::LeftRight => {
                a_area.max.x = line.x;
                b_area.min.x = line.x;
                Mix::LeftRight(on_canvas.x)
            }
            Reveal::TopBottom => {
                a_area.max.y = line.y;
                b_area.min.y = line.y;
                Mix::TopBottom(on_canvas.y)
            }
            Reveal::Blend => Mix::Blend(split),
        };

        let alignment = self.settings.alignment;
        let blending = reveal == Reveal::Blend;
        let [a, b] = self.feeds.each_ref().map(|f| f.texture.as_ref());
        // Seeing through needs both pictures; one alone is drawn normally.
        let onion = if a.is_some() && b.is_some() {
            self.onion()
        } else {
            0.0
        };
        if let Some(texture) = a {
            let corners = corners(canvas, |p| p);
            let area = if onion > 0.0 { visible } else { a_area };
            let painter = painter.with_clip_rect(area);
            draw(&painter, texture, corners, self.orientation(0), 1.0);
        }
        if let Some(texture) = b {
            let corners = corners(canvas, |p| alignment.place(p, b_size, a_size));
            let opacity = if blending { split } else { 1.0 - onion };
            let mut layers = vec![(b_area, opacity)];
            if onion > 0.0 {
                layers.push((a_area, onion));
            }
            for (area, opacity) in layers {
                let painter = painter.with_clip_rect(area);
                draw(&painter, texture, corners, self.orientation(1), opacity);
            }
        }
        for (slot, missing) in [a.is_none(), b.is_none()].into_iter().enumerate() {
            if missing {
                let mut area = [a_area, b_area][slot];
                if blending {
                    area = area.split_left_right_at_fraction(0.5).0;
                    area = area.translate(vec2(area.width() * slot as f32, 0.0));
                }
                self.placeholder(&painter.with_clip_rect(area), area, slot);
            }
        }

        if self.picking
            && let Some(pointer) = response.hover_pos()
        {
            let slot = b_area.contains(pointer) as usize;
            let on_a = ((pointer - canvas.min) / canvas.size()).to_pos2();
            if let Some(color) = self.color_under(slot, on_a) {
                let [r, g, b] = color;
                let at = pointer + vec2(26.0, -26.0);
                painter.circle(at, 16.0, Color32::from_rgb(r, g, b), (3.0, Color32::WHITE));
                if response.clicked() {
                    self.settings.align_color = Some(color);
                    self.picking = false;
                    self.auto_align(ui.ctx());
                }
            }
        }

        let b_corner = match reveal {
            Reveal::TopBottom => Align2::LEFT_BOTTOM,
            _ => Align2::RIGHT_TOP,
        };
        // Labels use the corners of the whole view, so they stay apart even
        // over a narrow picture. Each is hidden along with its picture.
        let (mut a_side, mut b_side) = (viewport, viewport);
        match reveal {
            Reveal::LeftRight => (a_side.max.x, b_side.min.x) = (line.x, line.x),
            Reveal::TopBottom => (a_side.max.y, b_side.min.y) = (line.y, line.y),
            Reveal::Blend => {}
        }
        let names = [self.name(0), self.name(1)];
        let label = |area: Rect, corner, slot: usize| {
            let painter = painter.with_clip_rect(area);
            tag(&painter, viewport, corner, slot, &names[slot]);
        };
        let [first, last] = self.order();
        label(a_side, Align2::LEFT_TOP, first);
        label(b_side, b_corner, last);

        if !blending {
            divider(&painter, visible, line, reveal, self.order());
        }
        response.on_hover_cursor(match reveal {
            _ if self.picking => CursorIcon::Crosshair,
            _ if self.aligning => CursorIcon::Move,
            Reveal::LeftRight => CursorIcon::ResizeHorizontal,
            Reveal::TopBottom => CursorIcon::ResizeVertical,
            Reveal::Blend => CursorIcon::Default,
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.refresh(ctx);
        self.shortcuts(ctx);
        let mut actions = Vec::new();
        let bar = Frame::side_top_panel(&ctx.style()).inner_margin(vec2(12.0, 8.0));
        TopBottomPanel::top("tabs")
            .frame(bar)
            .show(ctx, |ui| self.top_bar(ui));
        TopBottomPanel::bottom("footer")
            .frame(bar.inner_margin(vec2(12.0, 4.0)))
            .show(ctx, |ui| self.footer(ui));
        if self.settings.tab == Tab::Compare {
            TopBottomPanel::bottom("compare")
                .frame(bar)
                .show(ctx, |ui| self.compare_controls(ui));
        }
        CentralPanel::default().show(ctx, |ui| match self.settings.tab {
            Tab::Live => self.live(ui, &mut actions),
            Tab::Compare => self.compare(ui, &mut actions),
        });
        for action in actions {
            self.apply(action, ctx);
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.store();
    }
}

fn corners(canvas: Rect, place: impl Fn(Pos2) -> Pos2) -> [(Pos2, Pos2); 4] {
    [
        WHOLE.left_top(),
        WHOLE.right_top(),
        WHOLE.right_bottom(),
        WHOLE.left_bottom(),
    ]
    .map(|p| (canvas.min + place(p).to_vec2() * canvas.size(), p))
}

fn draw(
    painter: &Painter,
    texture: &TextureHandle,
    corners: [(Pos2, Pos2); 4],
    orientation: Orientation,
    opacity: f32,
) {
    let mut mesh = Mesh::with_texture(texture.id());
    // from_white_alpha would gamma-encode the color and brighten the blend.
    let alpha = (opacity * 255.0).round() as u8;
    let tint = Color32::from_rgba_premultiplied(alpha, alpha, alpha, alpha);
    for (pos, p) in corners {
        mesh.vertices.push(egui::epaint::Vertex {
            pos,
            uv: orientation.source(p),
            color: tint,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

fn badge(painter: &Painter, rect: Rect, slot: usize) {
    painter.rect_filled(rect, 5.0, COLORS[slot]);
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        LETTERS[slot],
        FontId::proportional(17.0),
        Color32::BLACK,
    );
}

/// The microscope's letter and name in a corner of its picture.
fn tag(painter: &Painter, area: Rect, corner: Align2, slot: usize, name: &str) {
    let mut job =
        LayoutJob::simple_singleline(name.into(), FontId::proportional(15.0), Color32::WHITE);
    job.wrap = TextWrapping::truncate_at_width((area.width() / 2.0 - 70.0).max(40.0));
    let galley = painter.layout_job(job);
    let size = vec2(galley.size().x + 44.0, 32.0);
    let rect = corner.align_size_within_rect(size, area.shrink(10.0));
    painter.rect_filled(rect, 7.0, Color32::from_black_alpha(170));
    let letter = Rect::from_min_size(rect.min + vec2(5.0, 5.0), vec2(22.0, 22.0));
    badge(painter, letter, slot);
    let y = rect.center().y - galley.size().y / 2.0;
    painter.galley(pos2(letter.max.x + 8.0, y), galley, Color32::WHITE);
}

fn divider(painter: &Painter, visible: Rect, at: Pos2, reveal: Reveal, order: [usize; 2]) {
    let along_x = reveal == Reveal::LeftRight;
    let shadow = Stroke::new(5.0_f32, Color32::from_black_alpha(110));
    let line = Stroke::new(2.0_f32, Color32::WHITE);
    for stroke in [shadow, line] {
        if along_x {
            painter.vline(at.x, visible.y_range(), stroke);
        } else {
            painter.hline(visible.x_range(), at.y, stroke);
        }
    }
    let (center, axis) = if along_x {
        (pos2(at.x, visible.center().y), Vec2::X)
    } else {
        (pos2(visible.center().x, at.y), Vec2::Y)
    };
    painter.circle(
        center,
        17.0,
        Color32::WHITE,
        Stroke::new(1.0_f32, Color32::from_black_alpha(110)),
    );
    for (slot, side) in order.into_iter().zip([-1.0, 1.0]) {
        let tip = center + axis * side * 12.0;
        let base = center + axis * side * 5.0;
        let half = axis.rot90() * 5.0;
        painter.add(egui::Shape::convex_polygon(
            vec![tip, base + half, base - half],
            COLORS[slot],
            Stroke::NONE,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let viewport = Rect::from_min_size(pos2(50.0, 20.0), vec2(800.0, 500.0));
        let picture = vec2(1280.0, 960.0);
        let pointer = pos2(400.0, 300.0);
        let mut zoom = Zoom::default();
        let point = |zoom: Zoom| {
            let canvas = zoom.canvas(viewport, picture);
            (pointer - canvas.min) / canvas.size()
        };
        let before = point(zoom);
        zoom.zoom_at(3.0, pointer, viewport, picture);
        assert!((point(zoom) - before).length() < 1e-4);
        // Zooming all the way out always recenters the picture.
        zoom.zoom_at(0.01, pointer, viewport, picture);
        assert_eq!(zoom.canvas(viewport, picture).center(), viewport.center());
    }
}

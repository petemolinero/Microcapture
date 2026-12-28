//! The line above each picture: which microscope it is, and its controls.
use eframe::egui::{
    self, Align, Align2, Color32, Layout, Painter, Rect, Sense, Stroke, TextEdit, Ui, pos2, vec2,
};

use crate::{
    app::{Action, App, GAP, What, menu, menu_item},
    settings::is_file,
    theme::{COLORS, HEIGHT, Icon, LETTERS, Tool, badge, colors, strong},
};

/// How a microscope is doing, in a word.
fn status(app: &App, slot: usize) -> (&'static str, Color32) {
    let feed = &app.feeds[slot];
    if feed.device.is_none() {
        ("Not connected", colors().weak)
    } else if feed.still {
        ("Saved picture", COLORS[slot])
    } else if feed.frozen {
        ("Frozen", COLORS[slot])
    } else if feed.error.is_some() {
        ("Reconnecting", colors().warning)
    } else if feed.image.is_none() {
        ("Connecting", colors().weak)
    } else {
        ("Live", colors().good)
    }
}

pub fn show(app: &mut App, ui: &mut Ui, slot: usize, actions: &mut Vec<Action>) {
    let row = vec2(ui.available_width(), HEIGHT);
    let layout = Layout::left_to_right(Align::Center);
    ui.allocate_ui_with_layout(row, layout, |ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        let (rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
        badge(ui.painter(), rect, slot);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            controls(app, ui, slot, actions);
            ui.add_space(GAP);
            show_status(app, ui, slot);
            ui.add_space(GAP);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                name(app, ui, slot);
            });
        });
    });
}

fn name(app: &mut App, ui: &mut Ui, slot: usize) {
    let Some(device) = app.feeds[slot].device.clone() else {
        ui.label(egui::RichText::new(format!("Microscope {}", LETTERS[slot])).color(colors().weak));
        return;
    };
    // Looks like a title until it is pointed at.
    let visuals = ui.visuals_mut();
    visuals.extreme_bg_color = Color32::TRANSPARENT;
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    let hint = format!("Microscope {}", LETTERS[slot]);
    let width = ui.available_width().min(320.0);
    ui.add(
        TextEdit::singleline(&mut app.settings.scope(&device).name)
            .id_salt(("name", slot))
            .hint_text(hint)
            .font(strong(15.0))
            .text_color(colors().bold)
            .margin(vec2(6.0, 5.0))
            .desired_width(width - 12.0),
    )
    .on_hover_text("Click to rename");
}

fn show_status(app: &App, ui: &mut Ui, slot: usize) {
    let (text, color) = status(app, slot);
    let feed = &app.feeds[slot];
    let font = egui::FontId::proportional(13.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.into(), font, colors().weak);
    let size = vec2(galley.size().x + 14.0, HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let middle = rect.center().y;
    let dot = pos2(rect.min.x + 4.0, middle);
    ui.painter().circle_filled(dot, 4.0, color);
    let at = pos2(rect.min.x + 14.0, middle - galley.size().y / 2.0);
    ui.painter().galley(at, galley, colors().weak);
    let about = match (&feed.error, &feed.image) {
        (Some(error), _) if !feed.frozen => error.clone(),
        (_, Some(image)) => {
            let [w, h] = image.size;
            let rate = match feed.fps {
                fps if fps > 0.0 && !feed.still => format!(", {fps:.0} pictures per second"),
                _ => String::new(),
            };
            format!("{w} × {h}{rate}")
        }
        _ => return,
    };
    response.on_hover_text(about);
}

fn controls(app: &mut App, ui: &mut Ui, slot: usize, actions: &mut Vec<Action>) {
    let feed = &app.feeds[slot];
    let ready = feed.image.is_some();
    let more = ui.add(Tool::icon(Icon::More).hint("Camera, resolution and scale", ""));
    more_menu(app, ui, slot, &more, actions);
    let feed = &mut app.feeds[slot];
    let save = Tool::icon(Icon::Camera).hint("Save only this picture", "");
    if ui.add_enabled(ready, save).clicked() {
        actions.push(Action::Save(What::One(slot), false));
    }
    let (icon, about) = if feed.frozen {
        (Icon::Play, "Go back to the live picture")
    } else {
        (Icon::Pause, "Hold this picture still")
    };
    let freeze = Tool::icon(icon).selected(feed.frozen).hint(about, "");
    if ui.add_enabled(ready && !feed.still, freeze).clicked() {
        feed.frozen = !feed.frozen;
    }
    let connected = feed.device.is_some();
    let mirrored = app.orientation(slot).mirror;
    let mirror = Tool::icon(Icon::Mirror)
        .selected(mirrored)
        .hint("Mirror left and right", "");
    if ui.add_enabled(connected, mirror).clicked() {
        actions.push(Action::Mirror(slot));
    }
    let rotate = Tool::icon(Icon::Rotate).hint("Rotate a quarter turn", "");
    if ui.add_enabled(connected, rotate).clicked() {
        actions.push(Action::Rotate(slot));
    }
}

fn more_menu(app: &App, ui: &Ui, slot: usize, button: &egui::Response, actions: &mut Vec<Action>) {
    let device = app.feeds[slot].device.clone();
    let title = |ui: &mut Ui, text: &str| {
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(text)
                .font(strong(12.0))
                .color(colors().weak),
        );
    };
    menu(ui, "more", button, 260.0, |ui| {
        let mut chosen = None;
        title(ui, "Show");
        if app.devices.is_empty() {
            menu_item(ui, "No cameras found", "", false, false);
        }
        for other in &app.devices {
            let ticked = device.as_ref() == Some(other);
            if menu_item(ui, &other.label(), "", ticked, true).clicked() {
                chosen = Some((!ticked).then(|| Action::Choose(slot, other.clone())));
            }
        }
        let still = device.as_ref().is_some_and(|d| is_file(&d.link));
        if menu_item(ui, "A saved picture…", "", still, true).clicked() {
            chosen = Some(Some(Action::OpenFile(slot)));
        }
        if let Some(device) = &device
            && !still
        {
            ui.separator();
            title(ui, "Resolution");
            let size = app.settings.scopes.get(&device.link).and_then(|s| s.size);
            let modes = app.feeds[slot].modes.iter().map(|m| (Some(m.size), m.fps));
            for (option, fps) in std::iter::once((None, 0)).chain(modes) {
                let (text, rate) = match option {
                    None => ("Automatic".to_owned(), "smooth".to_owned()),
                    Some([w, h]) => (format!("{w} × {h}"), format!("{fps} fps")),
                };
                if menu_item(ui, &text, &rate, size == option, true).clicked() {
                    chosen = Some((size != option).then_some(Action::Resize(slot, option)));
                }
            }
        }
        let scope = device.and_then(|d| app.settings.scopes.get(&d.link));
        if scope.is_some_and(|s| s.wide_mm.is_some()) {
            ui.separator();
            title(ui, "Scale");
            if menu_item(ui, "Remove the scale bar", "", false, true).clicked() {
                chosen = Some(Some(Action::ForgetScale(slot)));
            }
        }
        if let Some(action) = chosen {
            actions.extend(action);
            ui.memory_mut(|m| m.close_popup());
        }
    });
}

/// What to say where there is no picture.
pub fn placeholder(app: &App, painter: &Painter, area: Rect, slot: usize) {
    let feed = &app.feeds[slot];
    let (icon, title, text) = match (&feed.device, &feed.error) {
        (None, _) => (
            Icon::Unplugged,
            format!("Microscope {} is not connected", LETTERS[slot]),
            "Plug it in and it appears here by itself.\n\
             Or choose a camera or a saved picture in the ··· menu.",
        ),
        (_, Some(_)) => (
            Icon::Unplugged,
            format!("Lost {}", app.name(slot)),
            "Check its cable. The picture returns by itself.",
        ),
        _ => (
            Icon::Camera,
            format!("Starting {}", app.name(slot)),
            "This takes a moment.",
        ),
    };
    let center = area.center();
    let width = (area.width() - 32.0).clamp(80.0, 420.0);
    let title = painter.layout(title, strong(15.0), colors().text, width);
    let text = painter.layout(
        text.into(),
        egui::FontId::proportional(13.0),
        colors().weak,
        width,
    );
    icon.paint(painter, center - vec2(0.0, 44.0), 30.0, COLORS[slot]);
    let put = |galley: std::sync::Arc<egui::Galley>, y: f32| {
        let rect = Align2::CENTER_TOP.anchor_size(pos2(center.x, y), galley.size());
        let below = rect.max.y;
        painter.galley(rect.min, galley, colors().text);
        below
    };
    let below = put(title, center.y - 14.0);
    put(text, below + 6.0);
}

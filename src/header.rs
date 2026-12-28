//! The line above each picture: which microscope it is, and its controls.
use eframe::egui::{
    self, Align, Color32, Layout, Painter, Rect, Sense, Stroke, StrokeKind, TextEdit, Ui,
    WidgetInfo, WidgetType, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};

use crate::{
    app::{Action, App, GAP, What, menu, menu_item},
    settings::is_file,
    theme::{self, COLORS, HEIGHT, Icon, LETTERS, RADIUS, Tool, badge, colors, strong},
    view,
};

/// How a microscope is doing, in a word. A pause symbol stands for the dot.
fn status(app: &App, slot: usize) -> (&'static str, Color32, bool) {
    let c = colors();
    let feed = &app.feeds[slot];
    if feed.device.is_none() {
        ("Not connected", c.weak, false)
    } else if feed.still {
        ("Saved picture", c.weak, false)
    } else if feed.frozen && feed.error.is_some() {
        ("Frozen, unplugged", c.warning, true)
    } else if feed.frozen {
        ("Frozen", c.text, true)
    } else if feed.error.is_some() {
        ("Reconnecting", c.warning, false)
    } else if feed.image.is_none() {
        ("Connecting", c.weak, false)
    } else {
        ("Live", c.good, false)
    }
}

pub fn show(app: &mut App, ui: &mut Ui, slot: usize, actions: &mut Vec<Action>) {
    theme::row(ui, HEIGHT, |ui| {
        // Hides the other one while they pass each other.
        let behind = ui.max_rect().expand2(vec2(0.0, GAP));
        ui.painter().rect_filled(behind, 0.0, colors().panel);
        ui.spacing_mut().item_spacing.x = GAP;
        let (rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
        badge(ui.painter(), rect, slot);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            controls(app, ui, slot, actions);
            ui.add_space(GAP);
            // The name matters more than the word when both do not fit.
            let wide = |text: String, font| {
                let line = ui.painter().layout_no_wrap(text, font, Color32::WHITE);
                line.size().x
            };
            let status = wide(status(app, slot).0.into(), egui::FontId::proportional(13.0));
            let name_width = wide(app.name(slot), strong(15.0));
            let word = ui.available_width() >= name_width + 12.0 + GAP + 14.0 + status;
            show_status(app, ui, slot, word);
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
    let id = ui.id().with(("name", slot));
    let before = id.with("before");
    let width = ui.available_width();
    let ctx = ui.ctx().clone();
    if ctx.memory(|m| m.has_focus(id)) || ctx.data(|d| d.get_temp::<String>(before).is_some()) {
        let field = TextEdit::singleline(&mut app.settings.scope(&device).name)
            .id(id)
            .hint_text(format!("Microscope {}", LETTERS[slot]))
            .font(strong(15.0))
            .text_color(colors().bold)
            .margin(vec2(6.0, 5.0))
            .desired_width(width.min(420.0) - 12.0);
        let field = ui.add(field);
        if field.lost_focus() {
            let old = ctx.data_mut(|d| d.remove_temp::<String>(before));
            if ui.input(|i| i.key_pressed(egui::Key::Escape))
                && let Some(old) = old
            {
                app.settings.scope(&device).name = old;
            }
        }
        return;
    }
    // Looks like a title until it is clicked.
    let name = app.name(slot);
    let mut job = LayoutJob::simple_singleline(name.clone(), strong(15.0), colors().bold);
    job.wrap = TextWrapping::truncate_at_width(width - 12.0);
    let galley = ui.painter().layout_job(job);
    let size = vec2(galley.size().x + 12.0, HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &name));
    if response.hovered() || response.has_focus() {
        let line = Stroke::new(1.0_f32, colors().line);
        let fill = colors().raised;
        ui.painter()
            .rect(rect, RADIUS, fill, line, StrokeKind::Inside);
    }
    let at = pos2(
        rect.min.x + 6.0,
        (rect.center().y - galley.size().y / 2.0).floor(),
    );
    let cut = galley.elided;
    ui.painter().galley(at, galley, colors().bold);
    if response.clicked() {
        let end = egui::text::CCursor::new(name.chars().count());
        let mut state = egui::text_edit::TextEditState::default();
        let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), end);
        state.cursor.set_char_range(Some(all));
        state.store(&ctx, id);
        ctx.data_mut(|d| d.insert_temp(before, app.settings.scope(&device).name.clone()));
        ctx.memory_mut(|m| m.request_focus(id));
    }
    let response = response.on_hover_cursor(egui::CursorIcon::Text);
    if cut {
        response.on_hover_text(format!("{name}\nClick to rename"));
    } else {
        response.on_hover_text("Click to rename");
    }
}

fn show_status(app: &App, ui: &mut Ui, slot: usize, word: bool) {
    let (told, color, paused) = status(app, slot);
    let text = if word { told } else { "" };
    let feed = &app.feeds[slot];
    let font = egui::FontId::proportional(13.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.into(), font, colors().weak);
    let wide = if word { galley.size().x + 14.0 } else { 10.0 };
    let size = vec2(wide, HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let middle = rect.center().y;
    let dot = pos2(rect.min.x + 4.0, middle);
    if paused {
        Icon::Pause.paint(ui.painter(), dot, 11.0, color);
    } else {
        ui.painter().circle_filled(dot, 4.0, color);
    }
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
        _ if word => return,
        _ => String::new(),
    };
    let about = match (word, about.is_empty()) {
        (true, _) => about,
        (false, true) => told.to_owned(),
        (false, false) => format!("{told}\n{about}"),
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
    if feed.still {
        let live = Tool::icon(Icon::Play).hint("Go back to the live microscope", "");
        if ui.add(live).clicked() {
            actions.push(Action::GoLive(slot));
        }
    } else {
        let about = if feed.frozen {
            "Go back to the live picture"
        } else {
            "Hold this picture still"
        };
        let freeze = Tool::icon(Icon::Pause)
            .selected(feed.frozen)
            .hint(about, "");
        if ui.add_enabled(ready, freeze).clicked() {
            feed.frozen = !feed.frozen;
        }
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
    menu(ui, "more", button, 280.0, |ui| {
        let mut chosen = None;
        title(ui, "Show");
        if app.devices.is_empty() {
            menu_item(ui, "No cameras found", "", false, false);
        }
        for other in &app.devices {
            let ticked = device.as_ref() == Some(other);
            let port = match &other.port {
                Some(port) => format!("USB port {port}"),
                None => String::new(),
            };
            // Twins only differ by the name that was given to them.
            let scope = app.settings.scopes.get(&other.link);
            let name = scope.map(|s| s.name.trim()).filter(|n| !n.is_empty());
            let name = name.unwrap_or(&other.name);
            let taken = app.feeds[1 - slot].device.as_ref() == Some(other);
            let told = port.strip_prefix("USB ").unwrap_or(&port);
            let key = match (taken, name.ends_with(told)) {
                (true, _) => format!("now {}", LETTERS[1 - slot]),
                (_, true) => String::new(),
                _ => port,
            };
            if menu_item(ui, name, &key, ticked, true).clicked() {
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
    // The last picture, faintly, so it is clear what is missing.
    if let Some(lost) = &feed.lost {
        let size = app.orientation(slot).size(lost.size());
        let size = size * crate::picture::fit(size, area.size());
        let corners = view::corners(Rect::from_center_size(area.center(), size), |p| p);
        view::draw(painter, lost, corners, app.orientation(slot), 0.25);
    }
    // A card over that picture, or just the words on the empty backdrop.
    const PAD: egui::Vec2 = vec2(24.0, 20.0);
    const ICON: f32 = 30.0;
    let width = (area.width() - 24.0 - PAD.x * 2.0).clamp(80.0, 420.0);
    let centered = |text: String, font, color| {
        let mut job = LayoutJob::simple(text, font, color, width);
        job.halign = Align::Center;
        painter.layout_job(job)
    };
    let title = centered(title, strong(15.0), colors().text);
    let text = centered(text.into(), egui::FontId::proportional(13.0), colors().weak);
    let wide = title.size().x.max(text.size().x);
    let high = ICON + 14.0 + title.size().y + 6.0 + text.size().y;
    let card = Rect::from_center_size(area.center(), vec2(wide, high) + PAD * 2.0);
    if feed.lost.is_some() {
        painter.rect_filled(card, 9.0, colors().panel);
    }
    let middle = card.center().x.round();
    let mut y = card.min.y + PAD.y;
    icon.paint(painter, pos2(middle, y + ICON / 2.0), ICON, COLORS[slot]);
    y += ICON + 14.0;
    let below = title.size().y + 6.0;
    painter.galley(pos2(middle, y.round()), title, colors().text);
    painter.galley(pos2(middle, (y + below).round()), text, colors().text);
}

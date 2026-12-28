//! Colors, fonts, icons and the few controls the whole window shares.
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use eframe::egui::{
    self, Align2, Color32, ColorImage, Context, CornerRadius, FontData, FontDefinitions,
    FontFamily, FontId, FontTweak, Galley, IconData, Painter, Pos2, Rect, Response, Sense, Shadow,
    Shape, Stroke, StrokeKind, TextStyle, Theme, Ui, Vec2, Widget, WidgetInfo, WidgetType, pos2,
    vec2,
};

pub const LETTERS: [&str; 2] = ["A", "B"];
/// A is amber and B is blue, everywhere.
pub const COLORS: [Color32; 2] = [
    Color32::from_rgb(245, 165, 36),
    Color32::from_rgb(56, 189, 248),
];
/// Every color but those two, which depends on the light or dark look.
pub struct Colors {
    pub accent: Color32,
    accent_hover: Color32,
    /// The background, edge and text of what is switched on.
    selected: Color32,
    selected_line: Color32,
    selected_text: Color32,
    /// The same for the current choice in a row.
    chosen: Color32,
    chosen_line: Color32,
    pub good: Color32,
    pub caution: Color32,
    pub warning: Color32,
    /// Behind the pictures.
    pub backdrop: Color32,
    pub panel: Color32,
    /// Buttons, and the same when pointed at.
    pub raised: Color32,
    hover: Color32,
    /// Recesses, such as the track of a row of choices.
    well: Color32,
    /// What floats above everything.
    pub floating: Color32,
    pub line: Color32,
    faint: Color32,
    pub text: Color32,
    pub weak: Color32,
    pub bold: Color32,
    shadow: u8,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

const LIGHT: Colors = Colors {
    accent: rgb(98, 76, 228),
    accent_hover: rgb(82, 60, 206),
    selected: rgb(231, 227, 255),
    selected_line: rgb(154, 139, 242),
    selected_text: rgb(68, 46, 184),
    chosen: Color32::WHITE,
    chosen_line: rgb(196, 188, 240),
    good: rgb(22, 152, 88),
    caution: rgb(186, 116, 0),
    warning: rgb(204, 54, 44),
    backdrop: rgb(224, 227, 233),
    panel: rgb(247, 248, 250),
    raised: rgb(255, 255, 255),
    hover: rgb(234, 236, 242),
    well: rgb(233, 235, 241),
    floating: rgb(255, 255, 255),
    line: rgb(207, 211, 220),
    faint: rgb(158, 164, 178),
    text: rgb(33, 36, 45),
    weak: rgb(90, 96, 110),
    bold: rgb(14, 16, 22),
    shadow: 46,
};

const DARK: Colors = Colors {
    accent: rgb(112, 92, 240),
    accent_hover: rgb(130, 112, 250),
    selected: rgb(62, 54, 118),
    selected_line: rgb(134, 118, 248),
    selected_text: Color32::WHITE,
    chosen: rgb(62, 54, 118),
    chosen_line: rgb(80, 71, 146),
    good: rgb(74, 208, 138),
    caution: rgb(250, 190, 80),
    warning: rgb(255, 118, 108),
    backdrop: rgb(11, 12, 14),
    panel: rgb(24, 26, 31),
    raised: rgb(38, 41, 49),
    hover: rgb(50, 54, 65),
    well: rgb(16, 17, 21),
    floating: rgb(31, 33, 40),
    line: rgb(58, 62, 74),
    faint: rgb(92, 97, 110),
    text: rgb(228, 230, 236),
    weak: rgb(160, 166, 180),
    bold: Color32::WHITE,
    shadow: 125,
};

/// Saving draws on other threads, which follow the same look.
static IS_DARK: AtomicBool = AtomicBool::new(false);

pub fn colors() -> &'static Colors {
    if IS_DARK.load(Ordering::Relaxed) {
        &DARK
    } else {
        &LIGHT
    }
}

/// Changes to the light or dark look.
pub fn set_dark(ctx: &Context, dark: bool) {
    IS_DARK.store(dark, Ordering::Relaxed);
    let (theme, bar) = if dark {
        (Theme::Dark, egui::SystemTheme::Dark)
    } else {
        (Theme::Light, egui::SystemTheme::Light)
    };
    ctx.set_theme(theme);
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(bar));
}

/// Dark letters on the bright colors of A and B.
pub const INK: Color32 = rgb(18, 18, 22);

pub const RADIUS: u8 = 6;
/// The height of every control.
pub const HEIGHT: f32 = 30.0;

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("strong".into()))
}

pub fn install(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let mut add = |family: FontFamily, files: &[&str]| {
        let mut names = fallback.clone();
        // Segoe sits a little low in its line, icons do not.
        let drop = if files[0].starts_with("Segoe") {
            0.0
        } else {
            -0.045
        };
        for file in files {
            if let Ok(font) = std::fs::read(format!(r"C:\Windows\Fonts\{file}")) {
                fonts.font_data.insert(
                    (*file).into(),
                    Arc::new(FontData::from_owned(font).tweak(FontTweak {
                        y_offset_factor: drop,
                        ..Default::default()
                    })),
                );
                names.insert(0, (*file).into());
                break;
            }
        }
        fonts.families.insert(family, names);
    };
    // The Windows fonts cover more languages in microscope names.
    add(FontFamily::Proportional, &["segoeui.ttf"]);
    add(
        FontFamily::Name("strong".into()),
        &["seguisb.ttf", "segoeui.ttf"],
    );
    // Windows 11 and 10 have the same symbols in different fonts.
    add(
        FontFamily::Name("icons".into()),
        &["SegoeIcons.ttf", "segmdl2.ttf"],
    );
    ctx.set_fonts(fonts);

    for (theme, colors) in [(Theme::Light, &LIGHT), (Theme::Dark, &DARK)] {
        ctx.style_mut_of(theme, |style| set_style(style, colors));
    }
}

fn set_style(style: &mut egui::Style, c: &Colors) {
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(12.0)),
        (TextStyle::Body, FontId::proportional(14.0)),
        (TextStyle::Button, FontId::proportional(14.0)),
        (TextStyle::Heading, strong(17.0)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
    ]
    .into();
    style.spacing.button_padding = vec2(9.0, 5.0);
    style.spacing.interact_size = vec2(40.0, HEIGHT);
    style.spacing.item_spacing = vec2(6.0, 6.0);
    style.spacing.menu_margin = egui::Margin::same(8);
    style.interaction.tooltip_delay = 0.35;
    style.interaction.selectable_labels = false;
    style.animation_time = 0.12;
    let v = &mut style.visuals;
    v.panel_fill = c.panel;
    v.window_fill = c.floating;
    v.window_stroke = Stroke::new(1.0_f32, c.line);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 20,
        spread: 0,
        color: Color32::from_black_alpha(c.shadow),
    };
    v.window_shadow = v.popup_shadow;
    v.extreme_bg_color = c.well;
    v.selection.bg_fill = c.selected;
    v.selection.stroke = Stroke::new(1.0_f32, c.selected_text);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, c.line.gamma_multiply(0.7));
    // What is switched off fades into this.
    v.widgets.noninteractive.weak_bg_fill = c.panel;
    v.widgets.noninteractive.fg_stroke.color = c.text;
    for (w, fill, line) in [
        (&mut v.widgets.inactive, c.raised, c.line),
        (&mut v.widgets.hovered, c.hover, c.faint),
        (&mut v.widgets.active, c.hover, c.selected_line),
        (&mut v.widgets.open, c.hover, c.faint),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0_f32, line);
        w.fg_stroke = Stroke::new(1.2_f32, c.text);
        w.corner_radius = CornerRadius::same(RADIUS);
        w.expansion = 0.0;
    }
}

// --- Icons --------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Sun,
    Moon,
    Rotate,
    Mirror,
    Pause,
    Play,
    Camera,
    Save,
    Folder,
    Swap,
    More,
    Undo,
    Redo,
    Eyedropper,
    Link,
    Help,
    Ruler,
    Contrast,
    Close,
    Check,
    Warning,
    Info,
    Hand,
    Align,
    Copy,
    Layers,
    LeftRight,
    TopBottom,
    Blend,
    Blink,
    Center,
    Down,
    Unplugged,
    Trash,
}

impl Icon {
    /// The symbol in the Windows icon font, for those not drawn here.
    fn symbol(self) -> Option<char> {
        Some(match self {
            Icon::Sun => '\u{E706}',
            Icon::Moon => '\u{E708}',
            Icon::Rotate => '\u{E7AD}',
            Icon::Pause => '\u{E769}',
            Icon::Play => '\u{E768}',
            Icon::Camera => '\u{E722}',
            Icon::Save => '\u{E74E}',
            Icon::Folder => '\u{E838}',
            Icon::Swap => '\u{E8AB}',
            Icon::More => '\u{E712}',
            Icon::Undo => '\u{E7A7}',
            Icon::Redo => '\u{E7A6}',
            Icon::Eyedropper => '\u{EF3C}',
            Icon::Link => '\u{E71B}',
            Icon::Help => '\u{E897}',
            Icon::Ruler => '\u{ED5E}',
            Icon::Contrast => '\u{E7A1}',
            Icon::Close => '\u{E711}',
            Icon::Check => '\u{E73E}',
            Icon::Warning => '\u{E7BA}',
            Icon::Info => '\u{E946}',
            Icon::Hand => '\u{E7C2}',
            Icon::Copy => '\u{E8C8}',
            Icon::Layers => '\u{E81E}',
            Icon::Blink => '\u{E7B3}',
            Icon::Down => '\u{E70D}',
            Icon::Trash => '\u{E74D}',
            Icon::Unplugged => '\u{EB55}',
            _ => return None,
        })
    }

    pub fn paint(self, painter: &Painter, center: Pos2, size: f32, color: Color32) {
        if let Some(symbol) = self.symbol() {
            let font = FontId::new(size, FontFamily::Name("icons".into()));
            painter.text(center, Align2::CENTER_CENTER, symbol, font, color);
            return;
        }
        let r = size / 2.0;
        let at = |x: f32, y: f32| center + vec2(x, y) * r;
        let stroke = Stroke::new(1.25_f32, color);
        let frame = Rect::from_center_size(center, vec2(size, size * 0.8));
        let half = |rect: Rect| {
            painter.rect_filled(rect, 1.0, color.gamma_multiply(0.75));
        };
        match self {
            Icon::Mirror => {
                painter.add(Shape::dashed_line(
                    &[at(0.0, -1.0), at(0.0, 1.0)],
                    stroke,
                    2.0,
                    2.0,
                ));
                for side in [-1.0, 1.0] {
                    let points = vec![
                        at(side * 0.3, -0.65),
                        at(side * 1.0, 0.65),
                        at(side * 0.3, 0.65),
                    ];
                    painter.add(if side < 0.0 {
                        Shape::convex_polygon(points, color, stroke)
                    } else {
                        Shape::closed_line(points, stroke)
                    });
                }
            }
            Icon::LeftRight => {
                painter.rect_stroke(frame, 2.0, stroke, StrokeKind::Middle);
                half(frame.split_left_right_at_fraction(0.5).0);
            }
            Icon::TopBottom => {
                painter.rect_stroke(frame, 2.0, stroke, StrokeKind::Middle);
                half(frame.split_top_bottom_at_fraction(0.5).0);
            }
            Icon::Blend => {
                painter.circle_filled(at(-0.35, 0.0), r * 0.62, color.gamma_multiply(0.55));
                painter.circle_stroke(at(0.35, 0.0), r * 0.62, stroke);
            }
            Icon::Center => {
                painter.line_segment([at(0.0, -0.9), at(0.0, 0.9)], stroke);
                for side in [-1.0, 1.0] {
                    painter.line_segment([at(side, 0.0), at(side * 0.3, 0.0)], stroke);
                    for up in [-1.0, 1.0] {
                        let tip = at(side * 0.3, 0.0);
                        painter.line_segment([tip, at(side * 0.62, up * 0.32)], stroke);
                    }
                }
            }
            // Two frames, one turned onto the other.
            Icon::Align => {
                let square = |turn: f32| {
                    (0..4)
                        .map(|i| {
                            let angle = turn + (i as f32 + 0.5) * std::f32::consts::FRAC_PI_2;
                            center + Vec2::angled(angle) * r * 1.05
                        })
                        .collect::<Vec<_>>()
                };
                painter.add(Shape::closed_line(square(0.0), stroke));
                let faint = Stroke::new(1.25_f32, color.gamma_multiply(0.6));
                painter.add(Shape::closed_line(square(0.45), faint));
            }
            _ => {}
        }
    }
}

/// The program's own icon: a lens showing A on one side and B on the other.
pub fn app_icon(size: usize) -> ColorImage {
    let n = 4;
    let mut image = ColorImage::new([size, size], Color32::TRANSPARENT);
    for (i, pixel) in image.pixels.iter_mut().enumerate() {
        let mut sum = [0.0; 4];
        for k in 0..n * n {
            let sub = vec2((k % n) as f32 + 0.5, (k / n) as f32 + 0.5) / n as f32;
            let p =
                (vec2((i % size) as f32, (i / size) as f32) + sub) / size as f32 - Vec2::splat(0.5);
            // A rounded square around a ring around the two halves.
            let edge = (p.abs() - Vec2::splat(0.28)).max(Vec2::ZERO).length();
            let far = p.length();
            let color = if edge > 0.2 {
                continue;
            } else if p.x.abs() < 0.024 && far < 0.36 || (0.31..0.36).contains(&far) {
                [255.0, 255.0, 255.0]
            } else if far < 0.31 {
                let c = COLORS[(p.x > 0.0) as usize];
                [c.r() as f32, c.g() as f32, c.b() as f32]
            } else {
                [38.0, 34.0, 66.0]
            };
            for (sum, c) in sum.iter_mut().zip(color) {
                *sum += c;
            }
            sum[3] += 1.0;
        }
        if sum[3] > 0.0 {
            let [r, g, b] = [0, 1, 2].map(|c| (sum[c] / sum[3]) as u8);
            let alpha = (sum[3] / (n * n) as f32 * 255.0) as u8;
            *pixel = Color32::from_rgba_unmultiplied(r, g, b, alpha);
        }
    }
    image
}

pub fn window_icon() -> IconData {
    let image = app_icon(64);
    IconData {
        rgba: image
            .pixels
            .iter()
            .flat_map(|p| p.to_srgba_unmultiplied())
            .collect(),
        width: 64,
        height: 64,
    }
}

// --- Controls -----------------------------------------------------------------

/// A button with an icon, a label or both.
pub struct Tool<'a> {
    icon: Option<Icon>,
    text: &'a str,
    look: Look,
    selected: bool,
    hint: &'a str,
    key: &'a str,
    at_least: f32,
    /// Whether it joins another button on its left, and on its right.
    joined: [bool; 2],
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    /// A visible button.
    Normal,
    /// The main action in its area.
    Primary,
    /// Only shows a frame when pointed at or selected.
    Quiet,
}

impl<'a> Tool<'a> {
    pub fn new(icon: Icon, text: &'a str) -> Self {
        Self {
            icon: Some(icon),
            text,
            look: Look::Normal,
            selected: false,
            hint: "",
            key: "",
            at_least: 0.0,
            joined: [false; 2],
        }
    }

    pub fn icon(icon: Icon) -> Self {
        Self::new(icon, "").quiet()
    }

    pub fn text(text: &'a str) -> Self {
        Self {
            icon: None,
            ..Self::new(Icon::Info, text)
        }
    }

    pub fn quiet(mut self) -> Self {
        self.look = Look::Quiet;
        self
    }

    pub fn primary(mut self) -> Self {
        self.look = Look::Primary;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Looks like one button together with the one on its left or right.
    pub fn joined(mut self, left: bool, right: bool) -> Self {
        self.joined = [left, right];
        self
    }

    /// Keeps its width when the text changes.
    pub fn at_least(mut self, width: f32) -> Self {
        self.at_least = width;
        self
    }

    pub fn width(&self, ui: &Ui) -> f32 {
        let text = ui
            .painter()
            .layout_no_wrap(self.text.into(), self.font(), Color32::WHITE);
        let width = match (self.icon.is_some(), self.text.is_empty()) {
            (true, true) => HEIGHT + 2.0,
            (true, false) => text.size().x + 43.0,
            _ => text.size().x + 24.0,
        };
        width.ceil().max(self.at_least)
    }

    fn font(&self) -> FontId {
        match self.look {
            Look::Primary => strong(14.0),
            _ => FontId::proportional(14.0),
        }
    }

    /// What it does, and the key that does the same.
    pub fn hint(mut self, hint: &'a str, key: &'a str) -> Self {
        (self.hint, self.key) = (hint, key);
        self
    }
}

impl Widget for Tool<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let galley = (!self.text.is_empty()).then(|| {
            ui.painter()
                .layout_no_wrap(self.text.into(), self.font(), Color32::PLACEHOLDER)
        });
        let width = self.width(ui);
        let (rect, response) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::click());
        let name = if self.text.is_empty() {
            self.hint
        } else {
            self.text
        };
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::Button, ui.is_enabled(), self.selected, name)
        });
        let hover = ui.ctx().animate_bool(response.id, response.hovered());
        let (mut fill, mut line, mut color) = match self.look {
            Look::Normal => (
                colors().raised.lerp_to_gamma(colors().hover, hover),
                colors().line,
                colors().text,
            ),
            Look::Primary => (
                colors().accent.lerp_to_gamma(colors().accent_hover, hover),
                Color32::TRANSPARENT,
                Color32::WHITE,
            ),
            Look::Quiet => (
                colors().hover.gamma_multiply(hover),
                Color32::TRANSPARENT,
                colors().weak,
            ),
        };
        if self.look == Look::Quiet {
            color = colors().weak.lerp_to_gamma(colors().text, hover);
        }
        if self.selected {
            (fill, line, color) = (
                colors().selected,
                colors().selected_line,
                colors().selected_text,
            );
        }
        if response.has_focus() {
            line = colors().bold;
        }
        let pressed = response.is_pointer_button_down_on() as u8 as f32;
        let shown = rect.shrink(pressed);
        let painter = ui.painter();
        let [left, right] = self.joined.map(|j| if j { 1 } else { RADIUS });
        let corners = CornerRadius {
            nw: left,
            sw: left,
            ne: right,
            se: right,
        };
        painter.rect(
            shown,
            corners,
            fill,
            Stroke::new(1.0_f32, line),
            StrokeKind::Inside,
        );
        let used = galley.as_ref().map_or(0.0, |g| g.size().x);
        let used = used + if self.icon.is_some() { 21.0 } else { 0.0 };
        let mut x = (rect.center().x - used / 2.0).round();
        if let Some(icon) = self.icon {
            let center = if galley.is_some() {
                pos2(x + 7.0, rect.center().y)
            } else {
                rect.center()
            };
            icon.paint(painter, center, 15.0, color);
            x += 21.0;
        }
        if let Some(galley) = galley {
            let y = (rect.center().y - galley.size().y / 2.0).floor();
            painter.galley_with_override_text_color(pos2(x, y), galley, color);
        }
        hint(response, self.hint, self.key)
    }
}

/// The same as `hint`, for something wide.
pub fn hint_at_pointer(response: Response, text: &str, key: &str) -> Response {
    response.on_hover_ui_at_pointer(|ui| tip(ui, text, key))
}

fn tip(ui: &mut Ui, text: &str, key: &str) {
    ui.set_max_width(380.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(text);
        if !key.is_empty() {
            keycap(ui, key);
        }
    });
}

/// A tooltip that also teaches the shortcut.
pub fn hint(response: Response, text: &str, key: &str) -> Response {
    if text.is_empty() {
        return response;
    }
    let show = |ui: &mut Ui| tip(ui, text, key);
    response.on_hover_ui(show).on_disabled_hover_ui(show)
}

pub fn keycap(ui: &mut Ui, key: &str) {
    let galley = ui
        .painter()
        .layout_no_wrap(key.into(), FontId::proportional(12.0), colors().text);
    let size = vec2((galley.size().x + 10.0).max(20.0), 19.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(
        rect,
        4.0,
        colors().raised,
        Stroke::new(1.0_f32, colors().line),
        StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, colors().text);
}

/// One choice out of a few, as joined buttons. Returns whether it changed.
pub fn segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    value: &mut T,
    choices: &[(T, Option<Icon>, &str, &str, &str)],
    compact: bool,
) -> bool {
    let before = *value;
    let font = strong(14.0);
    let texts: Vec<_> = choices
        .iter()
        .map(|c| {
            ui.painter()
                .layout_no_wrap(c.2.into(), font.clone(), Color32::PLACEHOLDER)
        })
        .collect();
    let widths: Vec<f32> = choices
        .iter()
        .zip(&texts)
        .map(|(c, text)| match c.1 {
            Some(_) if compact => 38.0,
            Some(_) => text.size().x + 43.0,
            None => text.size().x + 32.0,
        })
        .collect();
    let size = vec2(widths.iter().sum::<f32>() + 6.0, HEIGHT + 2.0);
    let (rect, group) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter().clone();
    painter.rect(
        rect,
        RADIUS + 1,
        colors().well,
        Stroke::new(1.0_f32, colors().line),
        StrokeKind::Inside,
    );
    let mut x = rect.min.x + 3.0;
    let mut parts = Vec::new();
    for width in &widths {
        let part = Rect::from_min_size(pos2(x, rect.min.y + 3.0), vec2(*width, HEIGHT - 4.0));
        parts.push(part);
        x += width;
    }
    // The highlight slides over to a new choice.
    let index = choices.iter().position(|c| c.0 == before).unwrap_or(0);
    let left = ui
        .ctx()
        .animate_value_with_time(group.id.with("x"), parts[index].min.x, 0.14);
    let wide = ui
        .ctx()
        .animate_value_with_time(group.id.with("w"), widths[index], 0.14);
    painter.rect(
        Rect::from_min_size(pos2(left, parts[0].min.y), vec2(wide, parts[0].height())),
        RADIUS - 1,
        colors().chosen,
        Stroke::new(1.0_f32, colors().chosen_line),
        StrokeKind::Inside,
    );
    for (i, ((choice, part), text)) in choices.iter().zip(&parts).zip(texts).enumerate() {
        let response = ui.interact(*part, group.id.with(i), Sense::click());
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::RadioButton, true, i == index, choice.2)
        });
        let color = if i == index {
            colors().selected_text
        } else if response.hovered() {
            colors().text
        } else {
            colors().weak
        };
        if response.has_focus() {
            painter.rect_stroke(
                *part,
                RADIUS - 1,
                Stroke::new(1.0_f32, colors().bold),
                StrokeKind::Inside,
            );
        }
        let middle = part.center();
        let show_text = !compact || choice.1.is_none();
        if let Some(icon) = choice.1 {
            let x = if show_text {
                part.min.x + 18.0
            } else {
                middle.x
            };
            icon.paint(&painter, pos2(x, middle.y), 14.0, color);
        }
        if show_text {
            let x = match choice.1 {
                Some(_) => part.min.x + 31.0,
                None => middle.x - text.size().x / 2.0,
            };
            let at = pos2(x, (middle.y - text.size().y / 2.0).floor());
            painter.galley_with_override_text_color(at, text, color);
        }
        if response.clicked() {
            *value = choice.0;
        }
        hint(response, choice.3, choice.4);
    }
    *value != before
}

/// How far a row of icon buttons sticks out on the right, so that the last icon
/// itself and not its invisible button ends near the edge.
const OPTICAL: f32 = 5.0;

/// A line as wide as there is room, which may end in an icon button.
pub fn row<R>(ui: &mut Ui, height: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let size = vec2(ui.available_width(), height);
    let (mut rect, _) = ui.allocate_exact_size(size, Sense::hover());
    rect.max.x += OPTICAL;
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    add(&mut ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout)))
}

/// How far below the top of a text its first line stands.
pub fn baseline(galley: &Galley) -> f32 {
    let glyph = galley.rows.first().and_then(|row| row.glyphs.first());
    glyph.map_or(0.0, |g| g.pos.y)
}

pub fn badge(painter: &Painter, rect: Rect, slot: usize) {
    painter.rect_filled(rect, 5.0, COLORS[slot]);
    let size = rect.height() * 0.64;
    let letter = painter.layout_no_wrap(LETTERS[slot].into(), strong(size), INK);
    // Centers the capital itself, which has nothing below the line.
    let at = pos2(
        rect.center().x - letter.size().x / 2.0,
        (rect.center().y + 0.35 * size - baseline(&letter)).round(),
    );
    painter.galley(at, letter, INK);
}

/// A slider without its value. Works in steps of `1.0` on what it shows.
pub fn slider(
    ui: &mut Ui,
    value: &mut f32,
    range: [f32; 2],
    logarithmic: bool,
    width: f32,
) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click_and_drag());
    let track = rect.shrink2(vec2(KNOB, 10.0));
    let bend = |v: f32| if logarithmic { v.ln() } else { v };
    let [low, high] = range.map(bend);
    if let Some(pointer) = response.interact_pointer_pos() {
        let t = ((pointer.x - track.min.x) / track.width()).clamp(0.0, 1.0);
        let at = low + (high - low) * t;
        *value = if logarithmic { at.exp() } else { at };
        response.mark_changed();
    }
    response.widget_info(|| WidgetInfo::slider(ui.is_enabled(), *value as f64, ""));
    let t = ((bend(*value) - low) / (high - low)).clamp(0.0, 1.0);
    let at = pos2(track.min.x + track.width() * t, track.center().y);
    let painter = ui.painter();
    painter.rect_filled(track, 2.0, colors().line);
    painter.rect_filled(track.with_max_x(at.x), 2.0, colors().accent);
    knob(ui, &response, at);
    response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
}

const KNOB: f32 = 8.0;

/// The handle of a slider.
pub fn knob(ui: &Ui, response: &Response, at: Pos2) {
    let held = response.hovered() || response.dragged();
    let grow = ui.ctx().animate_bool(response.id, held);
    let radius = KNOB + grow;
    let painter = ui.painter();
    painter.circle_filled(at, radius + 2.5, colors().panel);
    painter.circle(
        at,
        radius,
        Color32::WHITE,
        Stroke::new(1.0_f32, colors().faint),
    );
}

/// The look of everything that floats over a picture.
pub fn floating() -> egui::Frame {
    egui::Frame::new()
        .fill(colors().floating)
        .stroke(Stroke::new(1.0_f32, colors().line))
        .corner_radius(9)
        .inner_margin(egui::Margin::symmetric(14, 10))
        .shadow(Shadow {
            offset: [0, 4],
            blur: 16,
            spread: 0,
            color: Color32::from_black_alpha(colors().shadow),
        })
}

/// Slow, fast, slow, from 0 to 1.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (t * (6.0 * t - 15.0) + 10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes the icon that the exe carries.
    #[test]
    #[ignore = "only needed after changing the icon"]
    fn write_icon_file() {
        let sizes = [16, 24, 32, 48, 64, 256];
        let pictures = sizes.map(|n| {
            let mut bytes = Vec::new();
            let mut encoder = png::Encoder::new(&mut bytes, n as u32, n as u32);
            encoder.set_color(png::ColorType::Rgba);
            let rgba: Vec<u8> = app_icon(n)
                .pixels
                .iter()
                .flat_map(|p| p.to_srgba_unmultiplied())
                .collect();
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&rgba).unwrap();
            writer.finish().unwrap();
            bytes
        });
        std::fs::create_dir_all("assets").unwrap();
        for (n, bytes) in sizes.iter().zip(&pictures) {
            std::fs::write(format!("assets/icon-{n}.png"), bytes).unwrap();
        }
    }
}

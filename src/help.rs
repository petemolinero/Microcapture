//! The sheet with every key and mouse action.
use eframe::egui::{self, Align, Context, Layout, Margin, RichText, Ui, vec2};

use crate::theme::{self, HEIGHT, Icon, Tool, colors, keycap};

type Group = (&'static str, &'static [(&'static str, &'static str)]);

const LEFT: [Group; 2] = [
    (
        "View",
        &[
            ("Scroll", "Zoom"),
            ("Right-drag", "Pan (or drag in Live feeds)"),
            ("0", "Whole picture (or double-click)"),
            ("Space", "Freeze or resume both"),
            ("X", "Swap A and B"),
            ("L", "Link zoom in Live feeds"),
        ],
    ),
    (
        "Line up",
        &[
            ("A", "Auto-align"),
            ("C", "Pick the color to align by"),
            ("D", "Adjust B"),
            ("Arrows", "Nudge B (with Shift, further)"),
            ("Ctrl+Scroll", "Resize B"),
            ("Shift+Scroll", "Turn B"),
            ("Ctrl+Z / Y", "Undo, redo"),
        ],
    ),
];

const RIGHT: [Group; 3] = [
    (
        "Compare",
        &[
            ("← →", "Move the divider"),
            ("Hold Q", "See only A"),
            ("Hold W", "See only B"),
            ("O", "Onion skin"),
            ("B", "Blink between A and B"),
        ],
    ),
    (
        "Save and measure",
        &[
            ("S", "Save"),
            ("Shift+S", "Save side by side"),
            ("Ctrl+C", "Copy the picture"),
            ("M", "Measure, set the scale"),
            ("Delete", "Remove the chosen line"),
        ],
    ),
    (
        "Window",
        &[
            ("1 / 2", "Live feeds, Compare"),
            ("T", "Light or dark"),
            ("F11", "Full screen"),
        ],
    ),
];

fn column(ui: &mut Ui, groups: &[Group]) {
    ui.spacing_mut().interact_size.y = 20.0;
    ui.spacing_mut().item_spacing.y = 6.0;
    for (i, (title, keys)) in groups.iter().enumerate() {
        if i > 0 {
            ui.add_space(16.0);
        }
        ui.label(
            RichText::new(*title)
                .font(theme::strong(14.0))
                .color(colors().bold),
        );
        for (key, text) in *keys {
            ui.horizontal(|ui| {
                let from = ui.cursor().min.x;
                keycap(ui, key);
                ui.add_space(from + 96.0 - ui.cursor().min.x);
                ui.label(RichText::new(*text).color(colors().weak));
            });
        }
    }
}

/// Returns whether it stays open.
pub fn show(ctx: &Context) -> bool {
    let modal = egui::Modal::new("help".into())
        .frame(theme::floating().inner_margin(Margin::same(24)))
        .show(ctx, |ui| {
            ui.set_width(656.0);
            let row = vec2(ui.available_width(), HEIGHT);
            let left = Layout::left_to_right(Align::Center);
            let closed = ui
                .allocate_ui_with_layout(row, left, |ui| {
                    ui.heading("Keyboard and mouse");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // The cross itself ends where the text does.
                        ui.add_space(-8.0);
                        ui.add(Tool::icon(Icon::Close).hint("Close", "Esc"))
                            .clicked()
                    })
                    .inner
                })
                .inner;
            ui.add_space(8.0);
            ui.columns(2, |columns| {
                column(&mut columns[0], &LEFT);
                column(&mut columns[1], &RIGHT);
            });
            closed
        });
    !modal.inner && !modal.should_close()
}

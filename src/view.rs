//! Drawing pictures: zoom, labels, the divider and the ruler.
use std::time::Instant;

use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Mesh, Painter, PointerButton, Pos2, Rect, Response,
    Sense, Shape, Stroke, TextureHandle, Ui, Vec2, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};

use crate::{
    caption,
    picture::{self, Orientation},
    settings::Reveal,
    theme::{COLORS, Icon, badge, colors, ease, knob, strong},
};

pub const WHOLE: Rect = Rect {
    min: Pos2::ZERO,
    max: pos2(1.0, 1.0),
};

/// Space between the edge of a picture and what floats over it.
pub const INSET: f32 = 12.0;

/// Magnification of the picture on screen; does not change what is saved.
#[derive(Clone, Copy)]
pub struct Zoom {
    pub factor: f32,
    /// Which point of the picture is centered, relative to its middle.
    pan: Vec2,
    /// On the way to another view: from and to.
    moving: Option<([(f32, Vec2); 2], Instant)>,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            factor: 1.0,
            pan: Vec2::ZERO,
            moving: None,
        }
    }
}

impl Zoom {
    pub fn canvas(self, viewport: Rect, picture: Vec2) -> Rect {
        let size = picture * picture::fit(picture, viewport.size()) * self.factor;
        Rect::from_center_size(viewport.center() - self.pan * size, size)
    }

    fn zoom_at(&mut self, by: f32, pointer: Pos2, viewport: Rect, picture: Vec2) {
        self.moving = None;
        let before = self.canvas(viewport, picture).size();
        self.factor = (self.factor * by).clamp(1.0, 20.0);
        let after = self.canvas(viewport, picture).size();
        let from_center = pointer - viewport.center();
        self.pan += from_center / before - from_center / after;
        self.limit(viewport, picture);
    }

    /// Keeps the view filled: no empty space beside a picture that is cut off.
    fn limit(&mut self, viewport: Rect, picture: Vec2) {
        let shown = viewport.size() / self.canvas(viewport, picture).size();
        let most = (Vec2::splat(0.5) - shown / 2.0).max(Vec2::ZERO);
        self.pan = self.pan.clamp(-most, most);
    }

    pub fn reset(&mut self) {
        self.go_to(Self::default());
    }

    pub fn go_to(&mut self, view: Self) {
        let to = view.moving.map_or((view.factor, view.pan), |m| m.0[1]);
        self.moving = Some(([(self.factor, self.pan), to], Instant::now()));
    }

    /// Shows a part of the picture as large as it fits, if that is any larger.
    pub fn onto(part: Rect, viewport: Rect, picture: Vec2) -> Self {
        let whole = Self::default().canvas(viewport, picture).size();
        let fits = (viewport.size() / (part.size() * whole)).min_elem() * 0.96;
        if fits < 1.15 {
            return Self::default();
        }
        let mut zoom = Self {
            factor: fits.min(4.0),
            pan: part.center() - pos2(0.5, 0.5),
            moving: None,
        };
        zoom.limit(viewport, picture);
        zoom
    }

    /// `primary` drags pan, too, and `scrolls` zoom.
    pub fn interact(
        &mut self,
        response: &Response,
        viewport: Rect,
        picture: Vec2,
        primary: bool,
        scrolls: bool,
    ) {
        if let Some(([from, to], start)) = self.moving {
            let t = start.elapsed().as_secs_f32() / 0.28;
            let part = ease(t);
            self.factor = from.0 * (to.0 / from.0).powf(part);
            self.pan = from.1 + (to.1 - from.1) * part;
            if t >= 1.0 {
                (self.factor, self.pan) = to;
                self.moving = None;
            }
            response.ctx.request_repaint();
        }
        if scrolls && let Some(pointer) = response.hover_pos() {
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
            self.moving = None;
            self.pan -= response.drag_delta() / self.canvas(viewport, picture).size();
        }
        if self.moving.is_none() {
            // Also after the window changes its size.
            self.limit(viewport, picture);
        }
        if response.double_clicked() {
            self.reset();
        }
    }
}

pub fn viewport(ui: &mut Ui) -> (Rect, Response, Painter) {
    let (outer, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
    let painter = ui.painter_at(outer);
    painter.rect_filled(outer, 0.0, colors().backdrop);
    (outer, response, painter)
}

/// A line in the microscope's color along the top.
pub fn edge(painter: &Painter, area: Rect, slot: usize) {
    let stroke = Stroke::new(2.0_f32, COLORS[slot]);
    painter.hline(area.x_range(), area.min.y + 1.0, stroke);
}

pub fn corners(canvas: Rect, place: impl Fn(Pos2) -> Pos2) -> [(Pos2, Pos2); 4] {
    [
        WHOLE.left_top(),
        WHOLE.right_top(),
        WHOLE.right_bottom(),
        WHOLE.left_bottom(),
    ]
    .map(|p| (canvas.min + place(p).to_vec2() * canvas.size(), p))
}

pub fn draw(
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

/// The place nearest to a corner that is clear of everything `taken`.
pub fn free_spot(size: Vec2, area: Rect, corner: Align2, taken: &[Rect]) -> Option<Rect> {
    const CLEAR: f32 = 8.0;
    let start = corner.align_size_within_rect(size, area);
    let inward = -corner.to_sign();
    let free = |rect: Rect| {
        area.expand(0.5).contains_rect(rect)
            && !taken.iter().any(|t| t.expand(CLEAR - 0.1).intersects(rect))
    };
    let mut best: Option<(u32, Rect)> = None;
    for y in (0..=200).step_by(2) {
        for x in (0..=400).step_by(2) {
            if best.is_some_and(|(far, _)| far <= x + y) {
                break;
            }
            let rect = start.translate(vec2(x as f32, y as f32) * inward);
            if free(rect) {
                best = Some((x + y, rect));
            }
        }
    }
    best.map(|(_, rect)| rect)
}

/// The part of a line that lies in an area.
pub fn clip_line([from, to]: [Pos2; 2], area: Rect) -> Option<[Pos2; 2]> {
    let along = to - from;
    let (mut start, mut end) = (0.0f32, 1.0f32);
    for (by, low, high) in [
        (along.x, area.min.x - from.x, area.max.x - from.x),
        (along.y, area.min.y - from.y, area.max.y - from.y),
    ] {
        if by.abs() < 1e-6 {
            if low > 0.0 || high < 0.0 {
                return None;
            }
            continue;
        }
        let (a, b) = (low / by, high / by);
        start = start.max(a.min(b));
        end = end.min(a.max(b));
    }
    (start <= end).then(|| [start, end].map(|t| from + along * t))
}

/// A place in a corner that `fits`, or the nearest one along the edges.
pub fn corner_spot(
    size: Vec2,
    inner: Rect,
    corner: Align2,
    fits: impl Fn(Rect) -> bool,
) -> Option<Rect> {
    let start = corner.align_size_within_rect(size, inner);
    let inward = -corner.to_sign();
    let steps = |length: f32, by: usize| (0..length.max(1.0) as usize).step_by(by);
    steps(inner.height() - size.y, 12)
        .flat_map(|y| steps(inner.width() - size.x, 3).map(move |x| vec2(x as f32, y as f32)))
        .map(|by| start.translate(by * inward))
        .find(|rect| fits(*rect))
}

/// Whether something is true anywhere along the outline of a small area.
pub fn touches(rect: Rect, what: impl Fn(Pos2) -> bool) -> bool {
    [0.0, 0.5, 1.0]
        .iter()
        .flat_map(|y| [0.0, 0.5, 1.0].map(|x| rect.lerp_inside(vec2(x, *y))))
        .any(what)
}

/// Only the letter, in a corner of its picture. Moves along the edge if the
/// picture is `missing` there. Returns where it is, if there is a place.
pub fn letter(
    painter: &Painter,
    area: Rect,
    corner: Align2,
    slot: usize,
    missing: impl Fn(Pos2) -> bool,
) -> Option<Rect> {
    let clip = painter.clip_rect();
    let rect = corner_spot(vec2(28.0, 28.0), area.shrink(INSET), corner, |rect| {
        clip.contains_rect(rect) && !touches(rect.expand(4.0), &missing)
    })?;
    painter.rect_filled(rect.expand(2.0), 7.0, Color32::from_black_alpha(110));
    badge(painter, rect, slot);
    Some(rect)
}

/// The microscope's letter and name in a corner of its picture.
pub fn tag(painter: &Painter, area: Rect, corner: Align2, slot: usize, name: &str) -> Rect {
    let mut job = LayoutJob::simple_singleline(name.into(), strong(14.0), Color32::WHITE);
    job.wrap = TextWrapping::truncate_at_width((area.width() - 90.0).max(40.0));
    let galley = painter.layout_job(job);
    let size = vec2(galley.size().x + 46.0, 34.0);
    let rect = corner.align_size_within_rect(size, area.shrink(INSET));
    painter.rect_filled(rect, 8.0, Color32::from_black_alpha(175));
    let letter = Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(22.0, 22.0));
    badge(painter, letter, slot);
    let y = rect.center().y - galley.size().y / 2.0;
    painter.galley(pos2(letter.max.x + 8.0, y), galley, Color32::WHITE);
    rect
}

pub fn divider(painter: &Painter, visible: Rect, at: Pos2, reveal: Reveal, order: [usize; 2]) {
    let along_x = reveal == Reveal::LeftRight;
    let shadow = Stroke::new(5.0_f32, Color32::from_black_alpha(90));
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
    painter.circle_filled(center, 20.0, Color32::from_black_alpha(70));
    painter.circle_filled(center, 17.0, Color32::WHITE);
    for (slot, side) in order.into_iter().zip([-1.0, 1.0]) {
        let tip = center + axis * side * 12.0;
        let base = center + axis * side * 5.0;
        let half = axis.rot90() * 5.0;
        painter.add(Shape::convex_polygon(
            vec![tip, base + half, base - half],
            COLORS[slot],
            Stroke::NONE,
        ));
    }
}

/// A slider in the colors of the two microscopes. It shows another value than
/// its own while the divider is on a tour.
pub fn split_slider(
    ui: &mut Ui,
    value: &mut f32,
    shown: Option<f32>,
    width: f32,
    order: [usize; 2],
) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click_and_drag());
    let track = rect.shrink2(vec2(9.0, 9.5));
    if let Some(pointer) = response.interact_pointer_pos() {
        *value = ((pointer.x - track.min.x) / track.width()).clamp(0.0, 1.0);
        response.mark_changed();
    }
    let at = pos2(
        track.min.x + track.width() * shown.unwrap_or(*value),
        track.center().y,
    );
    let painter = ui.painter();
    let parts = [
        Rect::from_min_max(track.min, pos2(at.x, track.max.y)),
        Rect::from_min_max(pos2(at.x, track.min.y), track.max),
    ];
    for (slot, part) in order.into_iter().zip(parts) {
        painter.rect_filled(part, 2.5, COLORS[slot].gamma_multiply(0.7));
    }
    knob(ui, &response, at);
    response.on_hover_cursor(CursorIcon::ResizeHorizontal)
}

/// A measured line.
pub fn ruler(painter: &Painter, [from, to]: [Pos2; 2], slot: usize) {
    let along = (to - from).normalized();
    let tick = along.rot90() * 7.0;
    for stroke in [
        Stroke::new(4.5_f32, Color32::from_black_alpha(150)),
        Stroke::new(2.0_f32, COLORS[slot]),
    ] {
        painter.line_segment([from, to], stroke);
        for end in [from, to] {
            painter.line_segment([end - tick, end + tick], stroke);
        }
    }
}

/// The length of one of the `lines`, clear of the others and of the labels in
/// `taken`. The chosen line can be removed by the cross in its label. Returns
/// where the label and the cross are, or nothing if the line is out of sight.
pub fn length(
    painter: &Painter,
    ends: [Pos2; 2],
    text: &str,
    chosen: bool,
    lines: &[[Pos2; 2]],
    taken: &[Rect],
) -> Option<[Rect; 2]> {
    let area = painter.clip_rect().shrink(4.0);
    // Next to the part that shows.
    let ends = clip_line(ends, area)?;
    let galley = painter.layout_no_wrap(text.into(), strong(14.0), Color32::WHITE);
    let cross = if chosen { 18.0 } else { 0.0 };
    let size = galley.size() + PILL + vec2(cross, 0.0);
    let place = caption::beside(ends, size, 10.0, area, lines, taken);
    painter.rect_filled(place, 6.0, Color32::from_black_alpha(185));
    let at = place.min + PILL / 2.0;
    painter.galley(at, galley, Color32::WHITE);
    let cross = Rect::from_min_max(pos2(place.max.x - cross - 6.0, place.min.y), place.max);
    if chosen {
        let hovered = painter.ctx().pointer_hover_pos();
        if hovered.is_some_and(|p| cross.contains(p)) {
            painter.rect_filled(cross, 6.0, Color32::from_white_alpha(28));
        }
        Icon::Close.paint(painter, cross.center(), 9.0, Color32::WHITE);
    }
    Some([place, cross])
}

/// The padding of a pill, on both sides together.
const PILL: Vec2 = vec2(16.0, 8.0);

pub fn pill_size(painter: &Painter, text: &str) -> Vec2 {
    let galley = painter.layout_no_wrap(text.into(), strong(14.0), Color32::WHITE);
    galley.size() + PILL
}

/// A few words over a picture.
pub fn pill(painter: &Painter, at: Pos2, anchor: Align2, text: &str) -> Rect {
    let galley = painter.layout_no_wrap(text.into(), strong(14.0), Color32::WHITE);
    let rect = anchor.anchor_size(at, galley.size() + PILL);
    painter.rect_filled(rect, 6.0, Color32::from_black_alpha(185));
    painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
    rect
}

/// An angle with a real minus sign.
pub fn degrees(angle: f32) -> String {
    format!("{angle:.1}°").replace('-', "−")
}

/// Shows how large things are. `mm` is what one point on screen shows, and
/// `grown` goes from 0 to 1 when the bar is new.
pub fn scale_bar(
    painter: &Painter,
    area: Rect,
    corner: Align2,
    mm: f32,
    grown: f32,
    taken: &[Rect],
) -> Option<Rect> {
    let (length, text) = caption::scale_bar(mm, 110.0);
    let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), Color32::WHITE);
    let width = length.max(galley.size().x);
    let size = vec2(width + 20.0, 37.0);
    let back = free_spot(size, area.shrink(INSET), corner, taken)?;
    painter.rect_filled(back, 6.0, Color32::from_black_alpha(175));
    let y = back.max.y - 11.0;
    let bar = [-0.5, 0.5].map(|end| pos2(back.center().x + end * length * grown, y));
    painter.line_segment(bar, Stroke::new(2.0_f32, Color32::WHITE));
    for end in bar {
        painter.vline(
            end.x,
            y - 3.0..=y + 3.0,
            Stroke::new(2.0_f32, Color32::WHITE),
        );
    }
    let at = pos2(back.center().x - galley.size().x / 2.0, back.min.y + 5.0);
    painter.galley(at, galley, Color32::WHITE);
    Some(back)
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

    #[test]
    fn floating_things_keep_apart() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
        let corner = Align2::RIGHT_BOTTOM;
        let first = free_spot(vec2(100.0, 30.0), area, corner, &[]).unwrap();
        assert_eq!(first.max, area.max);
        let second = free_spot(vec2(100.0, 30.0), area, corner, &[first]).unwrap();
        // Moving up is shorter than moving aside.
        assert!((first.min.y - second.max.y - 8.0).abs() <= 2.0 && second.max.x == 400.0);
        assert_eq!(free_spot(vec2(100.0, 30.0), area, corner, &[area]), None);
    }

    #[test]
    fn lines_are_cut_at_the_edge() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0));
        let cut = clip_line([pos2(-50.0, 50.0), pos2(150.0, 50.0)], area);
        assert_eq!(cut, Some([pos2(0.0, 50.0), pos2(100.0, 50.0)]));
        assert_eq!(clip_line([pos2(-9.0, 0.0), pos2(-9.0, 90.0)], area), None);
    }

    #[test]
    fn a_zoomed_picture_leaves_no_gap_beside_it() {
        let viewport = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 500.0));
        let picture = vec2(800.0, 800.0);
        let mut zoom = Zoom::default();
        // Still narrower than the view: stays in the middle.
        zoom.zoom_at(1.5, pos2(700.0, 200.0), viewport, picture);
        assert_eq!(zoom.canvas(viewport, picture).center().x, 500.0);
        // Wider than the view: covers it from edge to edge.
        zoom.zoom_at(4.0, pos2(740.0, 499.0), viewport, picture);
        let canvas = zoom.canvas(viewport, picture).expand(0.01);
        assert!(canvas.contains_rect(viewport), "{canvas:?}");
    }
}

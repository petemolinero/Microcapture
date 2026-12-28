//! Finds how to move, resize and turn B so that it lines up with A.
//!
//! The search runs from coarse to fine:
//! 1. Compare the direction of edges and ridges at every turn and a range of
//!    sizes. Directions vary smoothly, so repeating detail cannot mislead it,
//!    and they do not depend on color or brightness.
//! 2. Around the best of those, compare the fine detail itself.
//! 3. Polish the best few to a fraction of a pixel.
//!
//! Steps 1 and 2 try every shift at once with Fourier transforms.
//!
//! Ruled lines or a grid can agree in many wrong places, so a result only
//! counts if the parts that do not recur within a picture agree as well.
//! Failing that, similar shapes are lined up, such as two people's writing.
//! With a color to go by, all of it compares where that color is instead.
use std::{
    cell::RefCell,
    f32::consts::PI,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
};

use eframe::egui::{Color32, ColorImage, Pos2, Vec2, emath::Rot2, pos2, vec2};
use rustfft::{Fft, FftPlanner, num_complex::Complex32};

use crate::picture::{Alignment, Orientation, fit};

/// Longest side of A, in pixels, at each step.
const BASE: f32 = 768.0;
const FLOW: f32 = 96.0;
const DETAIL: f32 = 160.0;
const POLISH: f32 = 384.0;

/// B may be between half and twice the size of A. The search only shrinks,
/// and swaps the two pictures to cover the other half of the range.
const SMALLEST: f32 = 0.5;
const SCALE_STEP: f32 = 1.1;

/// How many rough poses to look at closely: the best overall, the best
/// however small the overlap, and in each direction the best of those where
/// both pictures look equally fine-grained.
const BEST: usize = 6;
const BEST_PATTERN: usize = 5;
const SAME_GRAIN: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Quality {
    /// Fine detail clearly coincides.
    Detail,
    /// The general pattern coincides, but the detail only partly.
    Pattern,
    /// Similar shapes coincide, such as two people's writing of one word.
    Shape,
    /// Much of the picked color stays without a counterpart.
    Partly,
}

#[derive(Clone, Copy, Debug)]
pub struct Found {
    pub alignment: Alignment,
    pub quality: Quality,
    /// Agreement of the fine detail where the pictures overlap, up to 1.
    pub detail: f32,
    /// Agreement of the edge directions, up to 1.
    pub pattern: f32,
    /// Share of the larger picture's detail that the overlap includes.
    covered: f32,
    /// `detail` and `covered` when common parts, such as ruled lines, count
    /// for less.
    unusual: (f32, f32),
}

impl Found {
    /// Whether more than the common parts coincide.
    fn is_specific(&self) -> bool {
        self.unusual.0 >= 0.6 * self.detail && self.unusual.1 >= 0.4 * self.covered
    }

    fn rank(&self) -> f32 {
        match self.quality {
            Quality::Shape => self.pattern * self.covered.sqrt(),
            _ => trust(self.detail, self.covered),
        }
    }
}

// --- Pictures ---------------------------------------------------------------

/// A grayscale picture with a weight per pixel; 0 marks glare.
struct Plane {
    w: usize,
    h: usize,
    value: Vec<f32>,
    weight: Vec<f32>,
    /// How much each part counts, at a low resolution. All the same if absent.
    rarity: Option<Arc<Plane>>,
}

/// What gets compared: a vector per pixel, and where it can be trusted.
struct Field {
    w: usize,
    h: usize,
    value: Vec<Complex32>,
    mask: Vec<f32>,
    /// The values are doubled directions, which turn with the picture.
    directions: bool,
}

fn dimensions(size: Vec2) -> (usize, usize) {
    (
        size.x.round().max(8.0) as usize,
        size.y.round().max(8.0) as usize,
    )
}

/// Averages all source pixels that fall within each new one.
fn shrink(size: Vec2, from: Vec2, read: impl Fn(Pos2) -> (f32, f32)) -> Plane {
    let (w, h) = dimensions(size);
    let n = (from.x / w as f32).ceil().max(1.0) as usize;
    let (mut value, mut weight) = (Vec::with_capacity(w * h), Vec::with_capacity(w * h));
    for y in 0..h {
        for x in 0..w {
            let (mut sum, mut total) = (0.0, 0.0);
            for j in 0..n {
                for i in 0..n {
                    let part = |at: usize, k: usize| at as f32 + (k as f32 + 0.5) / n as f32;
                    let (v, m) = read(pos2(part(x, i) / w as f32, part(y, j) / h as f32));
                    sum += v * m;
                    total += m;
                }
            }
            value.push(sum / total.max(1e-3));
            weight.push(total / (n * n) as f32);
        }
    }
    Plane {
        w,
        h,
        value,
        weight,
        rarity: None,
    }
}

/// How bright a white area would be, so that both microscopes agree on colors.
fn white(image: &ColorImage) -> [f32; 3] {
    let mut counts = [[0usize; 256]; 3];
    let pixels = image.pixels.iter().step_by(7);
    let total = pixels.len();
    for p in pixels {
        for (count, v) in counts.iter_mut().zip([p.r(), p.g(), p.b()]) {
            count[v as usize] += 1;
        }
    }
    counts.map(|count| {
        let mut seen = 0;
        let level = count.iter().position(|n| {
            seen += n;
            seen * 10 >= total * 9
        });
        level.unwrap_or(255).max(20) as f32
    })
}

/// `white` becomes this, which leaves room for brighter spots.
const WHITE: f32 = 230.0;

/// The color around a position in the camera image, corrected for its light.
pub fn color_at(image: &ColorImage, at: Pos2) -> [u8; 3] {
    let [w, h] = image.size;
    let radius = (w.max(h) / 400) as i32;
    let (x, y) = ((at.x * w as f32) as i32, (at.y * h as f32) as i32);
    let (mut sum, mut count) = ([0.0; 3], 0.0);
    for y in (y - radius).max(0)..=(y + radius).min(h as i32 - 1) {
        for x in (x - radius).max(0)..=(x + radius).min(w as i32 - 1) {
            let p = image.pixels[y as usize * w + x as usize];
            for (sum, v) in sum.iter_mut().zip([p.r(), p.g(), p.b()]) {
                *sum += v as f32;
            }
            count += 1.0;
        }
    }
    let white = white(image);
    [0, 1, 2].map(|i| (sum[i] / f32::max(count, 1.0) * WHITE / white[i]).round() as u8)
}

/// 255 on the wanted color, falling to 0 well before white.
fn likeness(color: [f32; 3], wanted: [u8; 3]) -> f32 {
    let distance = |c: [f32; 3]| {
        let d = [0, 1, 2].map(|i| (c[i] - wanted[i] as f32).powi(2));
        d.iter().sum::<f32>().sqrt()
    };
    let reach = distance([WHITE; 3]).max(60.0);
    let t = ((0.55 - distance(color) / reach) / 0.3).clamp(0.0, 1.0);
    255.0 * t * t * (3.0 - 2.0 * t)
}

impl Plane {
    fn new(image: &ColorImage, orientation: Orientation, wanted: Option<[u8; 3]>) -> Self {
        let [w, h] = image.size;
        let white = white(image);
        let from = orientation.size(image.size);
        let size = from * (BASE / from.max_elem()).min(1.0);
        let read = |skip_glare: bool| {
            shrink(size, from, |p| {
                let q = orientation.source(p);
                let x = ((q.x * w as f32) as usize).min(w - 1);
                let y = ((q.y * h as f32) as usize).min(h - 1);
                let p = image.pixels[y * w + x];
                let c = [p.r(), p.g(), p.b()].map(f32::from);
                let value = match wanted {
                    None => 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2],
                    Some(wanted) => likeness([0, 1, 2].map(|i| c[i] * WHITE / white[i]), wanted),
                };
                let glare = skip_glare && c[0].min(c[1]).min(c[2]) >= 245.0;
                (value, if glare { 0.0 } else { 1.0 })
            })
        };
        // Reflections stay with the camera, not the sample, so they would
        // mislead the search. A mostly white picture is not glare, though.
        let mut plane = read(true);
        let kept = plane.weight.iter().sum::<f32>() / plane.weight.len() as f32;
        if kept < 0.65 {
            plane = read(false);
        }
        plane.rarity = Some(Arc::new(rarity(&plane)));
        plane
    }

    fn size(&self) -> Vec2 {
        vec2(self.w as f32, self.h as f32)
    }

    fn resized(&self, size: Vec2) -> Self {
        let mut plane = shrink(size, self.size(), |p| {
            let x = ((p.x * self.w as f32) as usize).min(self.w - 1);
            let y = ((p.y * self.h as f32) as usize).min(self.h - 1);
            (self.value[y * self.w + x], self.weight[y * self.w + x])
        });
        plane.rarity = self.rarity.clone();
        plane
    }

    /// The same picture with every part counting fully.
    fn unweighted(&self) -> Self {
        Self {
            value: self.value.clone(),
            weight: self.weight.clone(),
            rarity: None,
            ..*self
        }
    }

    /// How much the part at a pixel counts.
    fn importance(&self, x: usize, y: usize) -> f32 {
        let Some(map) = &self.rarity else { return 1.0 };
        let place = |at: usize, of: usize, n: usize| {
            let v = (at as f32 + 0.5) / of as f32 * n as f32 - 0.5;
            let v = v.clamp(0.0, (n - 1) as f32);
            (v as usize, (v as usize + 1).min(n - 1), v.fract())
        };
        let (x0, x1, fx) = place(x, self.w, map.w);
        let (y0, y1, fy) = place(y, self.h, map.h);
        let row =
            |y: usize| map.value[y * map.w + x0] * (1.0 - fx) + map.value[y * map.w + x1] * fx;
        row(y0) * (1.0 - fy) + row(y1) * fy
    }

    /// 1 away from glare, 0 on it and within `margin` pixels of it.
    fn mask(&self, margin: usize) -> Vec<f32> {
        let near = blur(&self.weight, self.w, self.h, margin);
        let full = blur(&vec![1.0; self.weight.len()], self.w, self.h, margin);
        near.iter()
            .zip(full)
            .map(|(n, f)| if *n > 0.98 * f { 1.0 } else { 0.0 })
            .collect()
    }

    /// Local contrast: removes shading and evens out strong and faint detail.
    fn detail(&self, radius: usize) -> Field {
        // Contrast below this many gray levels fades out as noise.
        const FAINT: f32 = 5.0;
        let mask = self.mask(radius.div_ceil(3));
        let smooth = |values: Vec<f32>| {
            let weighted: Vec<f32> = values.iter().zip(&mask).map(|(v, m)| v * m).collect();
            let sums = blur(&weighted, self.w, self.h, radius);
            let weights = blur(&mask, self.w, self.h, radius);
            sums.iter()
                .zip(weights)
                .map(|(s, w)| s / w.max(1e-3))
                .collect::<Vec<_>>()
        };
        let mean = smooth(self.value.clone());
        let high: Vec<f32> = self.value.iter().zip(mean).map(|(v, m)| v - m).collect();
        let power = smooth(high.iter().map(|v| v * v).collect());
        let value = high
            .iter()
            .zip(power)
            .zip(&mask)
            .enumerate()
            .map(|(i, ((v, p), m))| {
                let v = m * v / (p + FAINT * FAINT).sqrt();
                Complex32::new(v * self.importance(i % self.w, i / self.w), 0.0)
            })
            .collect();
        Field {
            w: self.w,
            h: self.h,
            value,
            mask,
            directions: false,
        }
    }

    /// How fine the detail is: its typical change from one pixel to the next.
    fn grain(&self) -> f32 {
        let detail = self.detail((POLISH / 32.0) as usize);
        let (mut change, mut power) = (0.0, 0.0);
        for y in 0..self.h - 1 {
            for x in 0..self.w - 1 {
                let i = y * self.w + x;
                if detail.mask[i] * detail.mask[i + 1] * detail.mask[i + self.w] > 0.0 {
                    let v = detail.value[i].re;
                    change += (detail.value[i + 1].re - v).powi(2);
                    change += (detail.value[i + self.w].re - v).powi(2);
                    power += v * v;
                }
            }
        }
        (change / power.max(1e-6)).sqrt().max(1e-6)
    }

    /// The direction of edges and ridges, at a quarter of the resolution.
    /// Doubling the angle makes both sides of a line point the same way.
    fn flow(&self) -> Field {
        self.directions(5)
    }

    /// The same with soft outlines, so that two drawings of the same thing
    /// agree even where their lines are a little apart.
    fn shape(&self) -> Field {
        self.directions(20)
    }

    fn directions(&self, soft: usize) -> Field {
        const FAINT: f32 = 12.0;
        let (w, h) = (self.w, self.h);
        let mask = self.mask(3);
        let mut parts = [vec![0.0; w * h], vec![0.0; w * h], vec![0.0; w * h]];
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                let gx = (self.value[i + 1] - self.value[i - 1]) * 0.5 * mask[i];
                let gy = (self.value[i + w] - self.value[i - w]) * 0.5 * mask[i];
                parts[0][i] = gx * gx - gy * gy;
                parts[1][i] = 2.0 * gx * gy;
                parts[2][i] = gx * gx + gy * gy;
            }
        }
        let [re, im, power] = parts.map(|p| blur(&p, w, h, soft));
        let (small_w, small_h) = (w.div_ceil(4), h.div_ceil(4));
        let mut value = Vec::with_capacity(small_w * small_h);
        let mut small_mask = Vec::with_capacity(small_w * small_h);
        for y in 0..small_h {
            for x in 0..small_w {
                let (at_x, at_y) = ((x * 4 + 2).min(w - 1), (y * 4 + 2).min(h - 1));
                let i = at_y * w + at_x;
                let part = mask[i] * self.importance(at_x, at_y) / (power[i] + FAINT);
                value.push(Complex32::new(re[i], im[i]) * part);
                small_mask.push(mask[i]);
            }
        }
        Field {
            w: small_w,
            h: small_h,
            value,
            mask: small_mask,
            directions: true,
        }
    }
}

/// How unusual each part of the picture is, from `COMMON` to 1.
///
/// Ruled lines, grids and weaves look the same in many places. They agree
/// at many wrong positions, and would outvote the one thing that shows where
/// the picture belongs. So parts that recur elsewhere count for less.
fn rarity(plane: &Plane) -> Plane {
    const LONGEST: f32 = 96.0;
    const PATCH: usize = 6;
    // Closer than this, everything resembles itself.
    const NEAR: i32 = 10;
    const COMMON: f32 = 0.08;
    let small = plane.resized(plane.size() * (LONGEST / plane.size().max_elem()));
    let (w, h) = (small.w, small.h);
    let detail = small.detail(PATCH);
    let value: Vec<f32> = detail.value.iter().map(|v| v.re).collect();
    let power: Vec<f32> = value.iter().map(|v| v * v).collect();
    let power = blur(&power, w, h, PATCH);
    let (far_x, far_y) = (w as i32 * 3 / 4, h as i32 * 3 / 4);
    // The opposite shift compares the same two places.
    let shifts: Vec<(i32, i32)> = (0..=far_y)
        .flat_map(|y| (-far_x..=far_x).map(move |x| (x, y)))
        .filter(|(x, y)| x * x + y * y >= NEAR * NEAR && (*y > 0 || *x > 0))
        .collect();
    let rows: Vec<&[(i32, i32)]> = shifts.chunks(256).collect();
    // The few best likenesses of each place, best first.
    type Likeness = [f32; 6];
    let insert = |best: &mut Likeness, mut v: f32| {
        for b in best {
            if v > *b {
                std::mem::swap(b, &mut v);
            }
        }
    };
    let parts = parallel(&rows, |row| {
        let mut best = vec![[0.0; 6]; w * h];
        for &(sx, sy) in *row {
            let inside = |x: usize, y: usize| {
                let (x, y) = (x as i32 + sx, y as i32 + sy);
                (x >= 0 && y >= 0 && x < w as i32 && y < h as i32)
                    .then(|| y as usize * w + x as usize)
            };
            let mut product = vec![0.0; w * h];
            for y in 0..h {
                for x in 0..w {
                    if let Some(j) = inside(x, y) {
                        product[y * w + x] = value[y * w + x] * value[j];
                    }
                }
            }
            let product = blur(&product, w, h, PATCH);
            for y in 0..h {
                for x in 0..w {
                    if let Some(j) = inside(x, y) {
                        let i = y * w + x;
                        let like = product[i] / (power[i] * power[j]).sqrt().max(0.02);
                        insert(&mut best[i], like);
                        insert(&mut best[j], like);
                    }
                }
            }
        }
        best
    });
    let mut best = vec![[0.0; 6]; w * h];
    for part in parts {
        for (best, part) in best.iter_mut().zip(part) {
            part.into_iter().for_each(|v| insert(best, v));
        }
    }
    let value = best.iter().map(|b| {
        let common = b.iter().sum::<f32>() / b.len() as f32;
        ((1.0 - common) / 0.4).clamp(COMMON, 1.0)
    });
    Plane {
        w,
        h,
        value: value.collect(),
        weight: vec![1.0; w * h],
        rarity: None,
    }
}

/// Three box blurs, close to a Gaussian. Outside the picture counts as 0.
fn blur(values: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    fn line(values: &mut [f32], sums: &mut Vec<f32>, radius: usize) {
        sums.clear();
        sums.push(0.0);
        let mut sum = 0.0;
        for v in values.iter() {
            sum += v;
            sums.push(sum);
        }
        let n = values.len();
        for (i, v) in values.iter_mut().enumerate() {
            let total = sums[(i + radius + 1).min(n)] - sums[i.saturating_sub(radius)];
            *v = total / (2 * radius + 1) as f32;
        }
    }
    let radius = radius.div_ceil(2);
    let mut rows = values.to_vec();
    let mut sums = Vec::new();
    for row in rows.chunks_mut(w) {
        (0..3).for_each(|_| line(row, &mut sums, radius));
    }
    let mut columns = transposed(&rows, w, h);
    for column in columns.chunks_mut(h) {
        (0..3).for_each(|_| line(column, &mut sums, radius));
    }
    transposed(&columns, h, w)
}

fn transposed<T: Copy>(values: &[T], w: usize, h: usize) -> Vec<T> {
    (0..w)
        .flat_map(|x| (0..h).map(move |y| values[y * w + x]))
        .collect()
}

impl Field {
    /// What values are multiplied by when the picture turns.
    fn twist(&self, degrees: f32) -> Complex32 {
        let angle = if self.directions { degrees } else { 0.0 };
        Complex32::from_polar(1.0, angle * PI / 90.0)
    }

    /// Turns the picture about its center, on a square that always holds it.
    fn turned(&self, degrees: f32, side: usize) -> Field {
        let rotation = Rot2::from_angle(degrees.to_radians());
        let twist = self.twist(degrees);
        let middle = Vec2::splat(side as f32 / 2.0);
        let center = vec2(self.w as f32, self.h as f32) / 2.0;
        let back = rotation.inverse();
        let mut value = vec![Complex32::ZERO; side * side];
        let mut mask = vec![0.0; side * side];
        for y in 0..side {
            for x in 0..side {
                let p = back * (vec2(x as f32 + 0.5, y as f32 + 0.5) - middle) + center;
                if let Some(v) = self.read(p) {
                    value[y * side + x] = v * twist;
                    mask[y * side + x] = 1.0;
                }
            }
        }
        Field {
            w: side,
            h: side,
            value,
            mask,
            directions: self.directions,
        }
    }

    /// Interpolates at a position in pixels, if it is inside and trusted.
    fn read(&self, p: Vec2) -> Option<Complex32> {
        let (x, y) = (p.x - 0.5, p.y - 0.5);
        if !(x >= 0.0 && y >= 0.0 && x < (self.w - 1) as f32 && y < (self.h - 1) as f32) {
            return None;
        }
        let i = y as usize * self.w + x as usize;
        if self.mask[i] * self.mask[i + 1] * self.mask[i + self.w] * self.mask[i + self.w + 1]
            == 0.0
        {
            return None;
        }
        let (fx, fy) = (x.fract(), y.fract());
        let v = &self.value;
        let top = v[i] * (1.0 - fx) + v[i + 1] * fx;
        let bottom = v[i + self.w] * (1.0 - fx) + v[i + self.w + 1] * fx;
        Some(top * (1.0 - fy) + bottom * fy)
    }
}

// --- Trying every shift at once ----------------------------------------------

/// Where B's center lies relative to A's, in pixels of A at some step.
#[derive(Clone, Copy, Debug)]
struct Pose {
    shift: Vec2,
    scale: f32,
    degrees: f32,
    score: f32,
}

struct Matcher {
    n: usize,
    side: usize,
    a: (usize, usize),
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    value: Vec<Complex32>,
    mask: Vec<Complex32>,
    power: Vec<Complex32>,
    total: f32,
}

impl Matcher {
    /// `largest` is the size of the biggest B that will be compared.
    fn new(a: &Field, largest: Vec2) -> Self {
        let side = largest.length().ceil() as usize + 2;
        let needed = a.w.max(a.h) + side;
        let n = (needed..)
            .find(|n| {
                let mut rest = *n;
                for factor in [2, 3, 5] {
                    while rest.is_multiple_of(factor) {
                        rest /= factor;
                    }
                }
                rest == 1
            })
            .unwrap();
        let mut planner = FftPlanner::new();
        let mut matcher = Self {
            n,
            side,
            a: (a.w, a.h),
            forward: planner.plan_fft_forward(n),
            inverse: planner.plan_fft_inverse(n),
            value: Vec::new(),
            mask: Vec::new(),
            power: Vec::new(),
            total: a.value.iter().map(|v| v.norm_sqr()).sum(),
        };
        let real = |v: f32| Complex32::new(v, 0.0);
        matcher.value = matcher.spectrum(a, |v, _| v);
        matcher.mask = matcher.spectrum(a, |_, m| real(m));
        matcher.power = matcher.spectrum(a, |v, _| real(v.norm_sqr()));
        matcher
    }

    // Spectra stay transposed; the inverse puts them back.
    fn spectrum(&self, f: &Field, pick: impl Fn(Complex32, f32) -> Complex32) -> Vec<Complex32> {
        let n = self.n;
        let mut grid = vec![Complex32::ZERO; n * n];
        for y in 0..f.h {
            for x in 0..f.w {
                let i = y * f.w + x;
                grid[y * n + x] = pick(f.value[i], f.mask[i]);
            }
        }
        self.forward.process(&mut grid[..f.h * n]);
        let mut grid = transposed(&grid, n, n);
        self.forward.process(&mut grid);
        grid
    }

    fn undo(&self, mut grid: Vec<Complex32>) -> Vec<Complex32> {
        self.inverse.process(&mut grid);
        let mut grid = transposed(&grid, self.n, self.n);
        self.inverse.process(&mut grid);
        grid
    }

    /// The best shift for one turned B. Scores agreement within the overlap,
    /// times how much of A's detail the overlap includes.
    fn best(&self, b: &Field, scale: f32, degrees: f32) -> Option<Pose> {
        let n = self.n;
        let value = self.spectrum(b, |v, _| v);
        let packed = self.spectrum(b, |v, m| Complex32::new(m, v.norm_sqr()));
        let product = self.value.iter().zip(&value).map(|(a, b)| a * b.conj());
        let product = self.undo(product.collect());
        // Two real pictures share one transform: overlapped power of A is the
        // real part, and that of B the imaginary part.
        let mut powers = Vec::with_capacity(n * n);
        for y in 0..n {
            for x in 0..n {
                let i = y * n + x;
                let mirrored = packed[(n - y) % n * n + (n - x) % n].conj();
                let mask = (packed[i] + mirrored) * 0.5;
                let power = (packed[i] - mirrored) * Complex32::new(0.0, -0.5);
                powers.push(
                    self.power[i] * mask.conj() + Complex32::I * (self.mask[i] * power.conj()),
                );
            }
        }
        let powers = self.undo(powers);
        let unit = (n * n) as f32;
        let b_total: f32 = b.value.iter().map(|v| v.norm_sqr()).sum();
        let mut best: Option<(f32, usize)> = None;
        for (i, (product, power)) in product.iter().zip(&powers).enumerate() {
            let (a_power, b_power) = (power.re / unit, power.im / unit);
            if a_power < 0.12 * self.total || b_power < 0.2 * b_total {
                continue;
            }
            let score = product.re / unit / (b_power * self.total).sqrt();
            if score.is_finite() && best.is_none_or(|(s, _)| score > s) {
                best = Some((score, i));
            }
        }
        let (score, i) = best?;
        let wrap = |v: usize| {
            if v > n / 2 {
                v as f32 - n as f32
            } else {
                v as f32
            }
        };
        let corner = vec2(wrap(i % n), wrap(i / n));
        let middle = Vec2::splat(self.side as f32 / 2.0);
        Some(Pose {
            shift: corner + middle - vec2(self.a.0 as f32, self.a.1 as f32) / 2.0,
            scale,
            degrees,
            score,
        })
    }
}

// --- Polishing ----------------------------------------------------------------

/// Agreement of the detail for one exact pose, and the share of A's
/// detail it covers.
/// Reads every `skip`-th row and column of A.
fn agreement(a: &Field, b: &Field, b_scale: f32, pose: &Pose, skip: usize) -> (f32, f32) {
    let (ncc, a_covered, _) = overlap(a, b, b_scale, pose, skip);
    (ncc, a_covered)
}

/// Like `agreement`, and also how much of B's detail lies on A, in pixels of A.
fn overlap(a: &Field, b: &Field, b_scale: f32, pose: &Pose, skip: usize) -> (f32, f32, f32) {
    let back = Rot2::from_angle(pose.degrees.to_radians()).inverse();
    let by = b_scale / pose.scale;
    let from = vec2(a.w as f32, a.h as f32) / 2.0 + pose.shift;
    let center = vec2(b.w as f32, b.h as f32) / 2.0;
    let step = back * vec2(by * skip as f32, 0.0);
    let mut product = Complex32::ZERO;
    let (mut a_power, mut b_power, mut total) = (0.0f32, 0.0f32, 0.0f32);
    for y in (0..a.h).step_by(skip) {
        let mut p = back * (vec2(0.5, y as f32 + 0.5) - from) * by + center;
        for x in (0..a.w).step_by(skip) {
            let i = y * a.w + x;
            let v = a.value[i];
            total += v.norm_sqr();
            if a.mask[i] > 0.0
                && let Some(u) = b.read(p)
            {
                product += v.conj() * u;
                a_power += v.norm_sqr();
                b_power += u.norm_sqr();
            }
            p += step;
        }
    }
    let ncc = (product * b.twist(pose.degrees)).re / (a_power * b_power).sqrt().max(1e-6);
    (ncc, a_power / total.max(1e-6), b_power)
}

/// Downhill simplex search over shift, turn and size.
fn polish(start: Pose, steps: [f32; 4], rounds: usize, rate: impl Fn(&Pose) -> f32) -> Pose {
    let pose = |v: [f32; 4]| Pose {
        shift: vec2(v[0], v[1]),
        degrees: v[2],
        scale: v[3].exp(),
        score: 0.0,
    };
    let origin = [
        start.shift.x,
        start.shift.y,
        start.degrees,
        start.scale.ln(),
    ];
    // Where nothing fits, the size could otherwise run away.
    let sizes = 0.6 * SMALLEST..=2.5;
    let cost = |v: [f32; 4]| {
        let pose = pose(v);
        let allowed = sizes.contains(&pose.scale);
        (if allowed { -rate(&pose) } else { 2.0 }, v)
    };
    let mut points = vec![cost(origin)];
    for i in 0..4 {
        let mut v = origin;
        v[i] += steps[i];
        points.push(cost(v));
    }
    for _ in 0..rounds {
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        let worst = points[4];
        let mean = [0, 1, 2, 3].map(|i| points[..4].iter().map(|p| p.1[i]).sum::<f32>() / 4.0);
        let along = |t: f32| cost([0, 1, 2, 3].map(|i| mean[i] + t * (worst.1[i] - mean[i])));
        let reflected = along(-1.0);
        if reflected.0 < points[0].0 {
            let further = along(-2.0);
            points[4] = if further.0 < reflected.0 {
                further
            } else {
                reflected
            };
        } else if reflected.0 < points[3].0 {
            points[4] = reflected;
        } else {
            let closer = along(if reflected.0 < worst.0 { -0.5 } else { 0.5 });
            if closer.0 < worst.0.min(reflected.0) {
                points[4] = closer;
            } else {
                let best = points[0].1;
                for point in &mut points[1..] {
                    *point = cost([0, 1, 2, 3].map(|i| (best[i] + point.1[i]) / 2.0));
                }
            }
        }
    }
    let best = points
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap();
    Pose {
        score: -best.0,
        ..pose(best.1)
    }
}

// --- The search ----------------------------------------------------------------

/// Lets another thread watch a search, and stop it.
#[derive(Default)]
pub struct Progress {
    cancelled: AtomicBool,
    percent: AtomicUsize,
}

impl Progress {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// From 0 to 1.
    pub fn done(&self) -> f32 {
        self.percent.load(Ordering::Relaxed) as f32 / 100.0
    }
}

thread_local! {
    /// The search that this thread is working on.
    static WATCHED: RefCell<Arc<Progress>> = RefCell::default();
}

fn advance(percent: usize) {
    WATCHED.with_borrow(|p| p.percent.fetch_add(percent, Ordering::Relaxed));
}

/// Unwinds out of a cancelled search.
struct Cancelled;

/// Runs on most cores, leaving some for the live pictures. Keeps the order.
fn parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());
    let progress = WATCHED.with_borrow(Arc::clone);
    let cancelled = || progress.cancelled.load(Ordering::Relaxed);
    let threads = thread::available_parallelism().map_or(2, |n| n.get());
    thread::scope(|scope| {
        for _ in 0..threads.saturating_sub(3).max(1) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    if cancelled() {
                        break;
                    }
                    let result = work(item);
                    results.lock().unwrap().push((i, result));
                }
            });
        }
    });
    if cancelled() {
        std::panic::resume_unwind(Box::new(Cancelled));
    }
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(i, _)| *i);
    results.into_iter().map(|(_, result)| result).collect()
}

fn angle_between(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

/// The best poses that are clearly different from each other.
fn distinct(mut poses: Vec<Pose>, count: usize, near: (f32, f32, f32)) -> Vec<Pose> {
    poses.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Pose> = Vec::new();
    for pose in poses {
        let repeat = kept.iter().any(|k| {
            (k.shift - pose.shift).length() < near.0
                && angle_between(k.degrees, pose.degrees) < near.1
                && (k.scale / pose.scale).ln().abs() < near.2
        });
        if !repeat {
            kept.push(pose);
            if kept.len() == count {
                break;
            }
        }
    }
    kept
}

struct Rough {
    pose: Pose,
    pattern: f32,
    same_grain: bool,
}

/// The poses from each direction that deserve a closer look.
fn shortlist(rough: [Vec<Rough>; 2]) -> [Vec<Pose>; 2] {
    let near = (3.0, 4.0, 0.05);
    let pick = |i: usize, by_pattern: bool, count: usize, wanted: fn(&Rough) -> bool| {
        let poses = rough[i].iter().filter(|r| wanted(r)).map(|r| Pose {
            score: if by_pattern { r.pattern } else { r.pose.score },
            ..r.pose
        });
        distinct(poses.collect(), count, near)
    };
    // Both directions compete, to spend time only where it is promising.
    let compete = |by_pattern: bool, count: usize| {
        let mut picked = [0, 1].map(|i| pick(i, by_pattern, count, |_| true));
        let mut scores: Vec<f32> = picked.iter().flatten().map(|p| p.score).collect();
        scores.sort_by(|a, b| b.total_cmp(a));
        let enough = scores.get(count - 1).copied().unwrap_or(f32::MIN);
        picked
            .iter_mut()
            .for_each(|p| p.retain(|p| p.score >= enough));
        picked
    };
    let (mut best, mut patterns) = (compete(false, BEST), compete(true, BEST_PATTERN));
    [0, 1].map(|i| {
        let mut all = std::mem::take(&mut best[i]);
        all.append(&mut patterns[i]);
        all.extend(pick(i, false, SAME_GRAIN, |r| r.same_grain));
        distinct(all, usize::MAX, near)
    })
}

struct Side<'a> {
    a: &'a Plane,
    b: &'a Plane,
}

impl Side<'_> {
    fn a_size(&self, longest: f32) -> Vec2 {
        self.a.size() * (longest / self.a.size().max_elem())
    }

    fn b_size(&self, longest: f32, scale: f32) -> Vec2 {
        self.b.size() * self.even(self.a_size(longest)) * scale
    }

    /// Enlarges B to the same area as A. The search measures size from here:
    /// for any two shapes, one direction then only has to shrink.
    fn even(&self, a: Vec2) -> f32 {
        let b = self.b.size();
        (a.x * a.y / (b.x * b.y)).sqrt()
    }

    fn alignment(&self, pose: &Pose, longest: f32) -> Alignment {
        Alignment {
            offset: (pose.shift / self.a_size(longest).x).into(),
            scale: pose.scale * self.even(self.a.size()) / fit(self.b.size(), self.a.size()),
            degrees: (pose.degrees + 180.0).rem_euclid(360.0) - 180.0,
        }
    }

    /// The reverse of `alignment`.
    fn pose(&self, from: Alignment, longest: f32) -> Pose {
        Pose {
            shift: Vec2::from(from.offset) * self.a_size(longest).x,
            scale: from.scale * fit(self.b.size(), self.a.size()) / self.even(self.a.size()),
            degrees: from.degrees,
            score: 0.0,
        }
    }

    /// Poses where the edge directions agree, in pixels of the `FLOW` step.
    fn rough(&self) -> Vec<Rough> {
        let plane = self.a.resized(self.a_size(FLOW * 4.0));
        let (flow_a, grain) = (plane.flow(), plane.grain());
        let mut scales = vec![SCALE_STEP.sqrt()];
        while scales[scales.len() - 1] > SMALLEST {
            scales.push(scales[scales.len() - 1] / SCALE_STEP);
        }
        let flows = parallel(&scales, |&scale| {
            let plane = self.b.resized(self.b_size(FLOW * 4.0, scale));
            let mismatch = (plane.grain() / grain).ln().abs();
            (scale, plane.flow(), mismatch)
        });
        let matcher = Matcher::new(&flow_a, self.b_size(FLOW, scales[0]) + Vec2::splat(1.0));
        let tries: Vec<_> = flows
            .iter()
            .flat_map(|(scale, flow, _)| (0..60).map(move |i| (*scale, flow, i as f32 * 6.0)))
            .collect();
        let rough = parallel(&tries, |(scale, flow, degrees)| {
            matcher.best(&flow.turned(*degrees, matcher.side), *scale, *degrees)
        });
        let mut mismatches: Vec<f32> = flows.iter().map(|f| f.2).collect();
        mismatches.sort_by(f32::total_cmp);
        // Curved patterns give long runs of similar poses. Moving each to the
        // best pose nearby leaves room on the shortlist for other solutions.
        let rough = distinct(rough.into_iter().flatten().collect(), 90, (5.0, 7.0, 0.05));
        parallel(&rough, |&pose| {
            let (scale, flow, mismatch) = flows.iter().find(|f| f.0 == pose.scale).unwrap();
            let pose = polish(pose, [2.5, 2.5, 3.0, 0.04], 45, |p| {
                let (pattern, covered) = agreement(&flow_a, flow, *scale, p, 1);
                pattern * covered.sqrt()
            });
            let (pattern, covered) = agreement(&flow_a, flow, *scale, &pose, 1);
            Rough {
                pose,
                pattern: if covered > 0.2 { pattern } else { 0.0 },
                same_grain: *mismatch <= mismatches[1],
            }
        })
    }

    /// Poses where the shapes agree, scored so that neither picture may leave
    /// much of its shape uncovered. In pixels of the `FLOW` step.
    fn shapes(&self) -> Vec<Found> {
        let shape_a = self.a.resized(self.a_size(FLOW * 4.0)).shape();
        let scales = [1.05f32, 0.95, 0.86, 0.78, 0.71, 0.64, 0.58, 0.52];
        let shapes = parallel(&scales, |&scale| {
            let shape = self.b.resized(self.b_size(FLOW * 4.0, scale)).shape();
            let total: f32 = shape.value.iter().map(|v| v.norm_sqr()).sum();
            (scale, shape, total)
        });
        let matcher = Matcher::new(&shape_a, self.b_size(FLOW, scales[0]) + Vec2::splat(1.0));
        let tries: Vec<_> = shapes
            .iter()
            .flat_map(|(scale, shape, _)| (0..60).map(move |i| (*scale, shape, i as f32 * 6.0)))
            .collect();
        let poses = parallel(&tries, |(scale, shape, degrees)| {
            matcher.best(&shape.turned(*degrees, matcher.side), *scale, *degrees)
        });
        let poses = distinct(poses.into_iter().flatten().collect(), 12, (6.0, 12.0, 0.12));
        parallel(&poses, |&pose| {
            let (scale, shape, total) = shapes.iter().find(|s| s.0 == pose.scale).unwrap();
            let rate = |p: &Pose| {
                let (ncc, a_covered, b_power) = overlap(&shape_a, shape, *scale, p, 1);
                let b_covered = b_power / (total * (p.scale / scale).powi(2)).max(1e-6);
                (
                    ncc,
                    a_covered.min(b_covered).min(1.0),
                    (a_covered * b_covered).sqrt().min(1.0),
                )
            };
            let best = polish(pose, [3.0, 3.0, 4.0, 0.06], 60, |p| {
                let (ncc, _, both) = rate(p);
                ncc * both.sqrt()
            });
            let (pattern, covered, _) = rate(&best);
            Found {
                alignment: self.alignment(&best, FLOW),
                quality: Quality::Shape,
                detail: 0.0,
                pattern,
                covered,
                unusual: (0.0, 0.0),
            }
        })
    }

    /// Poses near `rough` where the detail agrees, in pixels of `POLISH`.
    fn fine(&self, rough: &[Pose]) -> Vec<Pose> {
        if rough.is_empty() {
            return Vec::new();
        }
        let radius = (DETAIL / 32.0) as usize;
        let detail_a = self.a.resized(self.a_size(DETAIL)).detail(radius);
        let tries: Vec<_> = rough
            .iter()
            .flat_map(|pose| [-0.05f32, -0.025, 0.0, 0.025, 0.05].map(|s| (pose, s.exp())))
            .collect();
        let largest = self.b_size(DETAIL, SCALE_STEP.sqrt() * 1.06) + Vec2::splat(1.0);
        let matcher = Matcher::new(&detail_a, largest);
        let fine = parallel(&tries, |(pose, by)| {
            let scale = pose.scale * by;
            let detail = self.b.resized(self.b_size(DETAIL, scale)).detail(radius);
            (-2..=2)
                .filter_map(|i| {
                    let degrees = pose.degrees + i as f32 * 1.5;
                    matcher.best(&detail.turned(degrees, matcher.side), scale, degrees)
                })
                .collect::<Vec<_>>()
        });
        let fine = distinct(fine.into_iter().flatten().collect(), 10, (3.0, 2.0, 0.04));
        let enlarged = |poses: Vec<Pose>, from: f32| {
            poses.into_iter().map(move |p| Pose {
                shift: p.shift * (POLISH / from),
                ..p
            })
        };
        enlarged(fine, DETAIL)
            .chain(enlarged(rough.iter().take(2).copied().collect(), FLOW))
            .collect()
    }
}

/// Works on the fine detail at the highest resolution.
struct Finisher<'a> {
    side: &'a Side<'a>,
    detail: Field,
    /// The same, with common parts counting less.
    unusual: Field,
    weighted: &'a Side<'a>,
    flow: Field,
}

/// Two pictures of the same thing agree at least this well in their detail.
const SURE: f32 = 0.45;

/// Settled poses this close, in shift, turn and size, are the same.
const SAME: (f32, f32, f32) = (4.0, 1.0, 0.02);

impl<'a> Finisher<'a> {
    const RADIUS: usize = (POLISH / 32.0) as usize;

    fn new(side: &'a Side<'a>, weighted: &'a Side<'a>) -> Self {
        let plane = side.a.resized(side.a_size(POLISH));
        let unusual = weighted.a.resized(side.a_size(POLISH));
        Self {
            side,
            detail: plane.detail(Self::RADIUS),
            flow: plane.flow(),
            unusual: unusual.detail(Self::RADIUS),
            weighted,
        }
    }

    fn refine(&self, pose: Pose, steps: [f32; 4], rounds: usize, skip: usize) -> (Pose, Plane) {
        let plane = self.side.b.resized(self.side.b_size(POLISH, pose.scale));
        let detail_b = plane.detail(Self::RADIUS);
        let compare = |p: &Pose| agreement(&self.detail, &detail_b, pose.scale, p, skip);
        // Do not let the overlap shrink onto a small lucky patch.
        let (_, before) = compare(&pose);
        let rate = |p: &Pose| match compare(p) {
            (_, covered) if covered < 0.85 * before => -1.0,
            (detail, covered) => trust(detail, covered),
        };
        // The search can stall before it arrives, so start it afresh.
        let best = polish(pose, steps, rounds, rate);
        (polish(best, steps, rounds, rate), plane)
    }

    /// Moves each pose to the best place nearby, and drops the repeats.
    fn settle(&self, poses: &[Pose], rounds: usize, skip: usize) -> Vec<Pose> {
        let settled = parallel(poses, |&pose| {
            self.refine(pose, [2.0, 2.0, 0.8, 0.015], rounds, skip).0
        });
        distinct(settled, 5, SAME)
    }

    /// Repeating detail can hold a pose one repeat away from the right place,
    /// so see whether a short hop in any direction does better.
    fn hop(&self, mut poses: Vec<Pose>) -> Vec<Pose> {
        for _ in 0..3 {
            let Some(&best) = poses.first() else { break };
            let hops: Vec<_> = [5.0, 10.0, 16.0]
                .iter()
                .flat_map(|far| (0..8).map(move |i| Vec2::angled(i as f32 * PI / 4.0) * *far))
                .map(|hop| Pose {
                    shift: best.shift + hop,
                    ..best
                })
                .collect();
            poses.extend(self.settle(&hops, 30, 3));
            poses = distinct(poses, 5, SAME);
            if poses[0].score < best.score + 0.02 {
                break;
            }
        }
        poses
    }

    fn finish(&self, poses: &[Pose]) -> Vec<Found> {
        parallel(poses, |&pose| {
            let (best, plane) = self.refine(pose, [0.7, 0.7, 0.3, 0.006], 40, 1);
            let detail_b = plane.detail(Self::RADIUS);
            let (detail, covered) = agreement(&self.detail, &detail_b, pose.scale, &best, 1);
            let size = self.side.b_size(POLISH, pose.scale);
            let unusual_b = self.weighted.b.resized(size).detail(Self::RADIUS);
            let unusual = agreement(&self.unusual, &unusual_b, pose.scale, &best, 1);
            let small = Pose {
                shift: best.shift / 4.0,
                ..best
            };
            let (pattern, _) = agreement(&self.flow, &plane.flow(), pose.scale, &small, 1);
            Found {
                alignment: self.side.alignment(&best, POLISH),
                quality: if detail >= SURE && pattern >= 0.82 && covered >= 0.3 {
                    Quality::Detail
                } else {
                    Quality::Pattern
                },
                detail,
                pattern,
                covered,
                unusual,
            }
        })
    }
}

/// Agreement counts for less when it comes from a small overlap.
fn trust(detail: f32, covered: f32) -> f32 {
    detail * (covered / 0.25).sqrt().min(1.0)
}

/// The best few poses, unranked. Also looks around `start`.
fn candidates(a: &Plane, b: &Plane, start: Alignment) -> Vec<Found> {
    let weighted = [Side { a, b }, Side { a: b, b: a }];
    let (a, b) = (&a.unweighted(), &b.unweighted());
    let sides = [Side { a, b }, Side { a: b, b: a }];
    let starts = [start, start.swapped(b.size(), a.size())];
    let mut shapes = weighted[0].shapes();
    advance(12);
    shapes.extend(weighted[1].shapes().into_iter().map(|f| Found {
        alignment: f.alignment.swapped(a.size(), b.size()),
        ..f
    }));
    shapes.sort_by(|x, y| y.rank().total_cmp(&x.rank()));
    advance(12);
    let mut rough = shortlist(sides.each_ref().map(|side| {
        let rough = side.rough();
        advance(12);
        rough
    }));
    let settled = [0, 1].map(|i| {
        let start = sides[i].pose(starts[i], FLOW);
        if (SMALLEST..=1.0).contains(&start.scale) {
            rough[i].push(start);
        }
        let finisher = Finisher::new(&sides[i], &weighted[i]);
        let fine = sides[i].fine(&rough[i]);
        advance(12);
        let poses = finisher.settle(&fine, 45, 2);
        advance(8);
        (finisher, poses)
    });
    // Both directions usually find the same place. Finish the better one.
    let score = |i: usize| settled[i].1.first().map_or(f32::MIN, |p| p.score);
    let swapped = score(1) > score(0);
    let (finisher, poses) = &settled[swapped as usize];
    let mut found = finisher.finish(&finisher.hop(poses.clone()));
    if swapped {
        for f in &mut found {
            f.alignment = f.alignment.swapped(a.size(), b.size());
        }
    }
    found.extend(shapes.into_iter().take(6));
    found
}

/// The best alignment, or nothing if the pictures have too little in common.
/// A `start` that is roughly right helps in difficult cases. Takes a few
/// seconds. With `color`, only parts of about that color count, given as
/// `color_at` returns it. Also returns nothing if it is cancelled.
pub fn align(
    a: (&ColorImage, Orientation),
    b: (&ColorImage, Orientation),
    start: Alignment,
    color: Option<[u8; 3]>,
    progress: &Arc<Progress>,
) -> Option<Found> {
    WATCHED.set(progress.clone());
    let search = || {
        let [a, b] = [a, b].map(|(image, turn)| {
            let plane = Plane::new(image, turn, color);
            advance(5);
            plane
        });
        let mut found = choose(candidates(&a, &b, start))?;
        if color.is_some() {
            match meeting(&a, &b, found.alignment) {
                m if m < 0.2 => return None,
                m if m < 0.45 => found.quality = Quality::Partly,
                _ => {}
            }
        }
        Some(found)
    };
    let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(search));
    WATCHED.set(Arc::default());
    match found {
        Ok(found) => found,
        Err(cause) if cause.is::<Cancelled>() => None,
        Err(cause) => std::panic::resume_unwind(cause),
    }
}

/// Which parts of a camera image have about that color, as a mask in `tint`.
pub fn matches(image: &ColorImage, wanted: [u8; 3], tint: Color32) -> ColorImage {
    let [w, h] = image.size;
    let step = (w.max(h) / 400).max(1);
    let white = white(image);
    let size = [w / step, h / step];
    let mut mask = ColorImage::new(size, Color32::TRANSPARENT);
    for (i, pixel) in mask.pixels.iter_mut().enumerate() {
        let p = image.pixels[(i / size[0]) * step * w + (i % size[0]) * step];
        let c = [p.r(), p.g(), p.b()].map(f32::from);
        let like = likeness([0, 1, 2].map(|i| c[i] * WHITE / white[i]), wanted);
        *pixel = tint.gamma_multiply(like / 255.0);
    }
    mask
}

/// How well the parts with the wanted color meet once B is in place: 1 if all
/// do, and 0 if no more than by chance. The planes hold the likeness to it.
fn meeting(a: &Plane, b: &Plane, alignment: Alignment) -> f32 {
    let (a_size, b_size) = (a.size(), b.size());
    let small = |p: &Plane| p.resized(p.size() * (240.0 / p.size().max_elem()).min(1.0));
    let (a, b) = (small(a), small(b));
    let (mut on_a, mut on_b, mut both) = (Vec::new(), Vec::new(), Vec::new());
    for y in 0..a.h {
        for x in 0..a.w {
            let p = (vec2(x as f32, y as f32) + Vec2::splat(0.5)) / a.size();
            let q = alignment.unplace(p.to_pos2(), b_size, a_size);
            let inside = (0.0..1.0).contains(&q.x) && (0.0..1.0).contains(&q.y);
            let at = (q.y * b.h as f32) as usize * b.w + (q.x * b.w as f32) as usize;
            let mark = |v: f32| if inside && v > 127.0 { 1.0f32 } else { 0.0 };
            on_a.push(mark(a.value[y * a.w + x]));
            on_b.push(mark(if inside { b.value[at] } else { 0.0 }));
            both.push(if inside { 1.0f32 } else { 0.0 });
        }
    }
    // Hand-drawn lines never coincide exactly, so close by counts.
    let near = |marks: &[f32]| blur(marks, a.w, a.h, 2);
    let area = both.iter().sum::<f32>().max(1.0);
    let part = |marks: &[f32], others: &[f32]| {
        let others = near(others);
        let close = |i: usize| both[i] > 0.0 && others[i] > 0.01;
        let all = marks.iter().sum::<f32>();
        let hit = (0..marks.len()).filter(|i| marks[*i] > 0.0 && close(*i));
        let chance = (0..marks.len()).filter(|i| close(*i)).count() as f32 / area;
        let hit = hit.count() as f32 / all.max(1.0);
        ((hit - chance) / (1.0 - chance).max(0.05)).max(0.0)
    };
    part(&on_a, &on_b).min(part(&on_b, &on_a))
}

fn choose(found: Vec<Found>) -> Option<Found> {
    // Detail alone can agree by chance, for example where two letters cross.
    // Unrelated pictures then still disagree on the direction of edges.
    let by_detail = found
        .iter()
        .filter(|f| f.detail >= 0.25 && f.pattern >= 0.72 && f.is_specific())
        .max_by(|x, y| x.rank().total_cmp(&y.rank()));
    let by_pattern = found
        .iter()
        .filter(|f| f.quality != Quality::Shape && f.pattern >= 0.72 && f.covered >= 0.25)
        .filter(|f| f.is_specific())
        .max_by(|x, y| x.pattern.total_cmp(&y.pattern));
    let by_shape = found
        .iter()
        .filter(|f| f.quality == Quality::Shape && f.rank() >= 0.6)
        .max_by(|x, y| x.rank().total_cmp(&y.rank()));
    by_detail.or(by_pattern).or(by_shape).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up sample: curved ridges, or scattered strokes. `seed` changes
    /// the content. Positions are in widths of picture A.
    fn sample(p: Vec2, ridges: bool, seed: u32) -> f32 {
        let random = |n: u32| {
            let x = (n.wrapping_mul(0x9E37_79B9) ^ seed.wrapping_mul(0x85EB_CA6B))
                .wrapping_mul(0xC2B2_AE35);
            ((x ^ (x >> 15)).wrapping_mul(0x27D4_EB2F) >> 8) as f32 / (1 << 24) as f32
        };
        if ridges {
            // Rings around one point, bent so that no turn looks like another.
            let mut phase = 150.0 * (p - vec2(random(0), random(1) * 0.75)).length();
            for i in 1..5 {
                let wave = Vec2::angled(random(i * 3) * 6.3) * (4.0 + 5.0 * random(i * 3 + 1));
                phase += 2.5 * (p.dot(wave) + 6.3 * random(i * 3 + 2)).sin();
            }
            return phase.sin();
        }
        let mut ink: f32 = 1.0;
        for i in 0..150 {
            let from = vec2(random(i * 4), random(i * 4 + 1)) * 2.4 - vec2(0.7, 0.7);
            let along = Vec2::angled(random(i * 4 + 2) * 6.3) * (0.1 + 0.25 * random(i * 4 + 3));
            let t = ((p - from).dot(along) / along.length_sq()).clamp(0.0, 1.0);
            let distance = (p - from - along * t).length();
            ink = ink.min((distance - 0.012) * 150.0);
        }
        ink.max(-1.0)
    }

    fn photo(size: [usize; 2], tint: [f32; 3], look: impl Fn(Pos2) -> f32) -> ColorImage {
        // Each picture gets its own grain.
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let mut noise = (NEXT.fetch_add(1, Ordering::Relaxed) as u32).wrapping_mul(0x9E37_79B9);
        let mut pixels = Vec::new();
        for y in 0..size[1] {
            for x in 0..size[0] {
                let p = pos2(
                    (x as f32 + 0.5) / size[0] as f32,
                    (y as f32 + 0.5) / size[1] as f32,
                );
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let grain = (noise >> 24) as f32 / 255.0 * 16.0 - 8.0;
                let shade = 150.0 - 60.0 * p.x + 45.0 * look(p) + grain;
                let [r, g, b] = tint.map(|t| (shade * t).clamp(0.0, 255.0) as u8);
                pixels.push(eframe::egui::Color32::from_rgb(r, g, b));
            }
        }
        ColorImage { size, pixels }
    }

    #[test]
    fn finds_known_alignments() {
        let (a_size, b_size) = ([640, 480], [800, 600]);
        let (a, b) = (vec2(640.0, 480.0), vec2(800.0, 600.0));
        let up = Orientation::default();
        const RINGS: u32 = 104;
        for (ridges, seed, offset, scale, degrees) in [
            (true, 1, [0.0, 0.0], 1.0, 0.0),
            (true, 2, [-0.2, 0.12], 0.93, 12.0),
            // Almost perfect rings look the same at any turn. Missing the
            // right one is acceptable, but claiming a match is not.
            (true, RINGS, [0.15, 0.1], 1.2, 100.0),
            (false, 3, [0.15, -0.1], 0.65, -140.0),
            (false, 4, [0.1, 0.1], 1.5, 75.0),
        ] {
            let truth = Alignment {
                offset,
                scale,
                degrees,
            };
            let look = |p: Pos2| sample(vec2(p.x, p.y * 0.75), ridges, seed);
            let first = photo(a_size, [1.0, 0.9, 0.85], look);
            // B looks different: other colors, inverted shading and glare.
            let second = photo(b_size, [0.6, 0.8, 1.0], |p| {
                let glare = (p - pos2(0.3, 0.3)).length() < 0.07;
                if glare {
                    9.0
                } else {
                    0.8 * look(truth.place(p, b, a)) + 1.3 * p.x
                }
            });
            let found = align(
                (&first, up),
                (&second, up),
                Alignment::default(),
                None,
                &Arc::default(),
            )
            .expect("no alignment");
            if seed == RINGS && found.quality != Quality::Detail {
                continue;
            }
            assert_eq!(found.quality, Quality::Detail, "{truth:?} {found:?}");
            for corner in [pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(0.5, 1.0)] {
                let miss = found.alignment.place(corner, b, a) - truth.place(corner, b, a);
                assert!(
                    (miss * a).length() < 1.5,
                    "{truth:?} off by {miss:?}: {found:?}"
                );
            }
        }
    }

    const INK: [u8; 3] = [110, 95, 70];

    /// A word written on ruled paper; `hand` varies the writing.
    fn note(hand: u32, place: impl Fn(Pos2) -> Pos2) -> ColorImage {
        let strokes: [&[[f32; 2]]; 3] = [
            &[
                [0.33, 0.24],
                [0.44, 0.21],
                [0.47, 0.29],
                [0.4, 0.35],
                [0.48, 0.42],
                [0.44, 0.52],
                [0.33, 0.5],
            ],
            &[
                [0.57, 0.23],
                [0.56, 0.34],
                [0.65, 0.36],
                [0.67, 0.46],
                [0.61, 0.53],
                [0.54, 0.51],
            ],
            &[[0.57, 0.22], [0.72, 0.21]],
        ];
        let mut n = hand * 7919;
        let mut wobble = || {
            n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((n >> 16) as f32 / 65535.0 - 0.5) * 0.035
        };
        let strokes = strokes.map(|s| {
            s.iter()
                .map(|p| vec2(p[0] + wobble(), p[1] + wobble()))
                .collect::<Vec<_>>()
        });
        let (w, h) = (640, 480);
        let mut image = ColorImage::new([w, h], eframe::egui::Color32::BLACK);
        for y in 0..h {
            for x in 0..w {
                let p = place(pos2(
                    (x as f32 + 0.5) / w as f32,
                    (y as f32 + 0.5) / h as f32,
                ));
                let p = vec2(p.x, p.y * 0.75);
                let ink = strokes.iter().flat_map(|s| s.windows(2)).any(|s| {
                    let along = s[1] - s[0];
                    let t = ((p - s[0]).dot(along) / along.length_sq()).clamp(0.0, 1.0);
                    (p - s[0] - along * t).length() < 0.013
                });
                let line = (p.y + 0.06).rem_euclid(0.21) < 0.007;
                let noise = ((x * 7919 + y * 104_729) % 11) as u8;
                let [r, g, b] = if ink {
                    INK
                } else if line {
                    [80, 120, 180]
                } else {
                    [215, 195, 175]
                };
                image.pixels[y * w + x] =
                    eframe::egui::Color32::from_rgb(r + noise, g + noise, b + noise);
            }
        }
        image
    }

    fn lines_up_writing(by_color: bool) {
        let size = vec2(640.0, 480.0);
        let up = Orientation::default();
        let truth = Alignment {
            offset: [0.05, -0.1],
            scale: 0.9,
            degrees: -64.0,
        };
        let first = note(1, |p| p);
        let second = note(2, |p| truth.place(p, size, size));
        let color = by_color.then_some(INK.map(|v| v + 8));
        let found = align(
            (&first, up),
            (&second, up),
            Alignment::default(),
            color,
            &Arc::default(),
        )
        .expect("no alignment");
        // Two people's writing is alike, but not the same.
        assert_ne!(found.quality, Quality::Detail, "{found:?}");
        // The writing itself, not the slide along the ruled lines, must fit.
        for point in [vec2(0.4, 0.37), vec2(0.62, 0.37)] {
            let on_a = pos2(point.x, point.y / 0.75);
            let on_b = truth.swapped(size, size).place(on_a, size, size);
            let miss = (found.alignment.place(on_b, size, size) - on_a) * vec2(1.0, 0.75);
            assert!(miss.length() < 0.04, "off by {miss:?}: {found:?}");
        }
    }

    #[test]
    fn lines_up_writing_rather_than_ruled_lines() {
        lines_up_writing(false);
    }

    #[test]
    fn lines_up_what_has_the_picked_color() {
        lines_up_writing(true);
    }

    #[test]
    fn stops_when_cancelled() {
        let progress = Arc::new(Progress::default());
        progress.cancel();
        let (a, up) = (note(1, |p| p), Orientation::default());
        let start = std::time::Instant::now();
        let found = align((&a, up), (&a, up), Alignment::default(), None, &progress);
        assert!(found.is_none());
        assert!(start.elapsed().as_secs() < 2);
        // The next search on the same thread is not affected.
        assert_eq!(parallel(&[1, 2, 3], |n| n * 2), [2, 4, 6]);
    }

    #[test]
    fn admits_when_nothing_lines_up() {
        let up = Orientation::default();
        let scene = |seed| {
            photo([640, 480], [1.0; 3], |p| {
                sample(vec2(p.x, p.y * 0.75), false, seed)
            })
        };
        let blank = || photo([640, 480], [1.0; 3], |_| 0.0);
        for (a, b) in [
            (scene(5), scene(6)),
            (scene(7), blank()),
            (blank(), blank()),
        ] {
            let found = align(
                (&a, up),
                (&b, up),
                Alignment::default(),
                None,
                &Arc::default(),
            );
            assert!(found.is_none(), "{found:?}");
        }
    }

    fn wanted_color() -> Option<[u8; 3]> {
        let text = std::env::var("ALIGN_COLOR").ok()?;
        Some(serde_json::from_str(&text).unwrap())
    }

    /// Shows which parts of ALIGN_A count, in ALIGN_OUT.
    #[test]
    #[ignore = "needs a picture named in ALIGN_A"]
    fn show_rarity() {
        let bytes = std::fs::read(std::env::var("ALIGN_A").unwrap()).unwrap();
        let image = image::load_from_memory(&bytes).unwrap().into_rgb8();
        let image = ColorImage::from_rgb([image.width() as usize, image.height() as usize], &image);
        let color = wanted_color();
        let plane = Plane::new(&image, Orientation::default(), color);
        if color.is_some() {
            let gray: Vec<u8> = plane.value.iter().map(|v| *v as u8).collect();
            let out = ColorImage::from_gray([plane.w, plane.h], &gray);
            let path = std::env::var("ALIGN_OUT").unwrap() + ".color.png";
            crate::picture::save(&out, std::path::Path::new(&path)).unwrap();
        }
        let rare = rarity(&plane);
        let gray: Vec<u8> = rare.value.iter().map(|v| (v * 255.0) as u8).collect();
        let out = ColorImage::from_gray([rare.w, rare.h], &gray);
        let path = std::env::var("ALIGN_OUT").unwrap();
        let _ = std::fs::remove_file(&path);
        crate::picture::save(&out, std::path::Path::new(&path)).unwrap();
    }

    /// Saves ALIGN_A and ALIGN_B placed at ALIGN_START.
    #[test]
    #[ignore = "needs pictures named in ALIGN_A and ALIGN_B"]
    fn show_start() {
        let load = |name: &str| {
            let bytes = std::fs::read(std::env::var(name).unwrap()).unwrap();
            let image = image::load_from_memory(&bytes).unwrap().into_rgb8();
            ColorImage::from_rgb([image.width() as usize, image.height() as usize], &image)
        };
        let (a, b) = (load("ALIGN_A"), load("ALIGN_B"));
        let up = Orientation::default();
        let at = serde_json::from_str(&std::env::var("ALIGN_START").unwrap()).unwrap();
        let mix = crate::picture::Mix::Blend(0.5);
        let image = crate::picture::combined((&a, up), (&b, up), at, mix, 0.0);
        crate::picture::save(
            &image,
            std::path::Path::new(&std::env::var("ALIGN_OUT").unwrap()),
        )
        .unwrap();
    }

    /// Prints the candidates for ALIGN_A and ALIGN_B, and saves the overlay.
    #[test]
    #[ignore = "needs pictures named in ALIGN_A and ALIGN_B"]
    fn try_pictures() {
        let load = |name: &str| {
            let bytes = std::fs::read(std::env::var(name).unwrap()).unwrap();
            let image = image::load_from_memory(&bytes).unwrap().into_rgb8();
            ColorImage::from_rgb([image.width() as usize, image.height() as usize], &image)
        };
        let (a, b) = (load("ALIGN_A"), load("ALIGN_B"));
        let up = Orientation::default();
        let start = std::time::Instant::now();
        let start_at = std::env::var("ALIGN_START")
            .map_or(Alignment::default(), |s| serde_json::from_str(&s).unwrap());
        let mut found = candidates(
            &Plane::new(&a, up, wanted_color()),
            &Plane::new(&b, up, wanted_color()),
            start_at,
        );
        eprintln!("{} candidates in {:?}", found.len(), start.elapsed());
        found.sort_by(|x, y| y.rank().total_cmp(&x.rank()));
        for f in found.iter().take(12) {
            let o = f.alignment;
            eprintln!(
                "{:?} detail {:.3} pattern {:.3} covered {:.2} unusual {:.2?}  x {:+.3} y {:+.3} size {:.3} turn {:+.2}",
                f.quality,
                f.detail,
                f.pattern,
                f.covered,
                f.unusual,
                o.offset[0],
                o.offset[1],
                o.scale,
                o.degrees
            );
        }
        let chosen = choose(found.clone());
        eprintln!("chosen {chosen:?}");
        if let (Some(found), Some(_)) = (chosen, wanted_color()) {
            let [a, b] = [&a, &b].map(|i| Plane::new(i, up, wanted_color()));
            eprintln!("meeting {:.2}", meeting(&a, &b, found.alignment));
        }
        if let Ok(path) = std::env::var("ALIGN_OUT") {
            let mix = crate::picture::Mix::Blend(0.5);
            let image = crate::picture::combined(
                (&a, up),
                (&b, up),
                chosen.map_or(found[0].alignment, |f| f.alignment),
                mix,
                0.0,
            );
            let _ = std::fs::remove_file(&path);
            crate::picture::save(&image, std::path::Path::new(&path)).unwrap();
        }
    }
}

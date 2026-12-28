//! The window: its state, the actions both tabs share, and the bars around
//! the pictures. The comparison itself is in `compare`.
use std::{
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    sync::{
        Arc,
        mpsc::{Receiver, Sender, TryRecvError, channel},
    },
    thread,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align, CentralPanel, ColorImage, Context, CursorIcon, DragValue, Frame, Key, Layout,
    Margin, Modifiers, Pos2, Rect, Response, RichText, TextureHandle, TopBottomPanel, Ui, Vec2,
    ViewportCommand, pos2, vec2,
};

use crate::{
    align::{self, Found, Quality},
    camera::Device,
    caption::{self, Caption},
    compare::Grip,
    feed::{Feed, Watcher},
    header,
    history::{Arrangement, History},
    picture::{self, Alignment, Mix, Orientation},
    settings::{Reveal, Settings, Tab, assign, file_device, is_file},
    theme::{self, Icon, LETTERS, Tool, colors, ease, hint, keycap, segmented},
    toast::{Kind, Reply, Saved, Toast, Toasts},
    view::{self, INSET, Zoom},
};

/// Space between the window's edge and its contents.
pub const MARGIN: f32 = 16.0;
/// Space between things that belong together, and between groups.
pub const GAP: f32 = 8.0;
pub const GROUP: f32 = 16.0;

pub enum Action {
    Choose(usize, Device),
    Resize(usize, Option<[usize; 2]>),
    Rotate(usize),
    Mirror(usize),
    OpenFile(usize),
    ForgetScale(usize),
    Save(What, bool),
}

/// What to save or copy.
#[derive(Clone, Copy, PartialEq)]
pub enum What {
    /// The comparison as shown.
    View,
    SideBySide,
    Each,
    One(usize),
}

/// What clicks and drags on a picture currently do.
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Look,
    PickColor,
    Adjust,
    Measure,
}

/// News from other threads.
enum News {
    Saved(Saved),
    Copied(Arc<ColorImage>),
    Failed(&'static str, String),
    Opened(usize, PathBuf, ColorImage),
}

pub struct Search {
    result: Receiver<Option<Found>>,
    pub progress: Arc<align::Progress>,
    arrangement: Arrangement,
    pub since: Instant,
}

/// B on its way from one alignment to another.
struct Glide {
    from: Alignment,
    since: Instant,
}

const GLIDE: f32 = 0.55;

pub struct App {
    pub settings: Settings,
    saved: Settings,
    last_save: Instant,
    watcher: Watcher,
    pub devices: Vec<Device>,
    pub feeds: [Feed; 2],
    zooms: [Zoom; 2],
    pub compare_zoom: Zoom,
    pub mode: Mode,
    pub search: Option<Search>,
    glide: Option<Glide>,
    /// When auto-align last succeeded, to highlight the result.
    pub pulse: Option<Instant>,
    history: History,
    pub toasts: Toasts,
    pub flash: Option<Instant>,
    help: bool,
    pub mix: Mix,
    news: (Sender<News>, Receiver<News>),
    /// A measured line on each camera image.
    rulers: [Option<[Pos2; 2]>; 2],
    /// Which picture was measured last, and how long that really is.
    measured: usize,
    known_mm: f32,
    /// Where the divider was before a click, in case it becomes two.
    pub split_before: f32,
    /// The onion skin to go back to after adjusting by hand.
    lent_onion: Option<f32>,
    /// What a drag in progress changes about B.
    pub grip: Option<Grip>,
    /// Where the color under the pointer is, in both pictures.
    pub matches: Option<([u8; 3], [Option<TextureHandle>; 2])>,
}

impl App {
    pub fn new(ctx: &Context) -> Self {
        theme::install(ctx);
        let settings = Settings::load();
        theme::set_dark(ctx, settings.dark);
        let mut app = Self {
            saved: settings.clone(),
            settings,
            last_save: Instant::now(),
            watcher: Watcher::start(ctx),
            devices: Vec::new(),
            feeds: Default::default(),
            zooms: Default::default(),
            compare_zoom: Zoom::default(),
            mode: Mode::Look,
            search: None,
            glide: None,
            pulse: None,
            history: History::new(Arrangement::default()),
            toasts: Toasts::default(),
            flash: None,
            help: false,
            mix: Mix::LeftRight(0.5),
            news: channel(),
            rulers: [None; 2],
            measured: 0,
            known_mm: 1.0,
            split_before: 0.5,
            lent_onion: None,
            grip: None,
            matches: None,
        };
        app.history = History::new(app.arrangement());
        app
    }

    pub fn name(&self, slot: usize) -> String {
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

    pub fn orientation(&self, slot: usize) -> Orientation {
        self.settings.slots[slot]
            .as_ref()
            .and_then(|link| self.settings.scopes.get(link))
            .map(|s| s.orientation)
            .unwrap_or_default()
    }

    /// The size of a picture as displayed, or nothing until one arrives.
    pub fn size(&self, slot: usize) -> Option<Vec2> {
        let image = self.feeds[slot].image.as_ref()?;
        Some(self.orientation(slot).size(image.size))
    }

    /// The sizes of A and B, with stand-ins until pictures arrive.
    pub fn sizes(&self) -> (Vec2, Vec2) {
        let a = self.size(0).or(self.size(1)).unwrap_or(vec2(4.0, 3.0));
        (a, self.size(1).unwrap_or(a))
    }

    /// What one pixel of the camera image shows, in millimeters.
    fn mm_per_pixel(&self, slot: usize) -> Option<f32> {
        let link = self.settings.slots[slot].as_ref()?;
        let wide = self.settings.scopes.get(link)?.wide_mm?;
        Some(wide / self.feeds[slot].image.as_ref()?.size[0] as f32)
    }

    pub fn is_aligned(&self) -> bool {
        self.settings.alignment != Alignment::default()
    }

    /// Where B is right now, which may be on its way.
    pub fn shown_alignment(&self) -> Alignment {
        let goal = self.settings.alignment;
        self.glide.as_ref().map_or(goal, |g| {
            let t = g.since.elapsed().as_secs_f32() / GLIDE;
            g.from.toward(goal, ease(t))
        })
    }

    pub fn glide_to(&mut self, alignment: Alignment) {
        let from = self.shown_alignment();
        self.settings.alignment = alignment;
        self.glide = Some(Glide {
            from,
            since: Instant::now(),
        });
    }

    // --- Actions -----------------------------------------------------------------

    fn arrangement(&self) -> Arrangement {
        let slots = self.settings.slots.clone();
        let orientations = slots.iter().flatten().filter_map(|link| {
            let scope = self.settings.scopes.get(link)?;
            Some((link.clone(), scope.orientation))
        });
        Arrangement {
            alignment: self.settings.alignment,
            orientations: orientations.collect(),
            slots,
        }
    }

    fn step(&mut self, back: bool) {
        let now = self.arrangement();
        let to = if back {
            self.history.undo(now.clone())
        } else {
            self.history.redo(now.clone())
        };
        let Some(to) = to else { return };
        self.toasts.clear();
        if to.slots != now.slots {
            self.settings.slots = to.slots;
            self.swap_views();
            self.glide = None;
            self.settings.alignment = to.alignment;
        }
        let mut turned = false;
        for (link, orientation) in to.orientations {
            if let Some(scope) = self.settings.scopes.get_mut(&link) {
                turned |= scope.orientation != orientation;
                scope.orientation = orientation;
            }
        }
        if turned {
            self.glide = None;
            self.settings.alignment = to.alignment;
        } else {
            self.glide_to(to.alignment);
        }
    }

    fn open(&mut self, slot: usize, device: Device, ctx: &Context) {
        let size = self.settings.scope(&device).size;
        self.settings.slots[slot] = Some(device.link.clone());
        self.feeds[slot].open(device, size, ctx);
        self.rulers[slot] = None;
    }

    fn swap_views(&mut self) {
        self.feeds.swap(0, 1);
        self.zooms.swap(0, 1);
        self.rulers.swap(0, 1);
        self.matches = None;
    }

    fn swap(&mut self) {
        let (a, b) = self.sizes();
        self.settings.alignment = self.settings.alignment.swapped(b, a);
        self.glide = None;
        self.settings.slots.swap(0, 1);
        self.swap_views();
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
            Action::Rotate(slot) => self.rotate(slot),
            Action::Mirror(slot) => self.mirror(slot),
            Action::OpenFile(slot) => self.choose_file(slot, ctx),
            Action::ForgetScale(slot) => {
                if let Some(device) = self.feeds[slot].device.clone() {
                    self.settings.scope(&device).wide_mm = None;
                }
            }
            Action::Save(what, copy) => self.save(what, copy, ctx),
        }
    }

    fn rotate(&mut self, slot: usize) {
        let Some(device) = self.feeds[slot].device.clone() else {
            return;
        };
        if self.is_aligned() {
            let (a, b) = self.sizes();
            let alignment = self.settings.alignment;
            self.settings.alignment = match slot {
                0 => alignment.with_a_turned(b, a),
                _ => alignment.with_b_turned(b, a),
            };
            self.glide = None;
            if self.settings.tab == Tab::Compare {
                let text = match slot {
                    0 => "B turned along with A.",
                    _ => "To turn B on its own, use Adjust or clear the alignment.",
                };
                self.toasts
                    .add(Toast::new(Kind::Good, "The pictures stay lined up", text));
            }
        }
        self.settings.scope(&device).orientation.rotate();
    }

    fn mirror(&mut self, slot: usize) {
        let Some(device) = self.feeds[slot].device.clone() else {
            return;
        };
        let orientation = &mut self.settings.scope(&device).orientation;
        orientation.mirror = !orientation.mirror;
        if self.is_aligned() {
            // A mirror image cannot match in the same way.
            self.settings.alignment = Alignment::default();
            self.glide = None;
            self.toasts.add(
                Toast::new(
                    Kind::Caution,
                    "Alignment cleared",
                    "A mirrored picture no longer fits. Line them up again if needed.",
                )
                .undoable(),
            );
        }
    }

    pub fn can_align(&self) -> bool {
        self.search.is_none() && self.feeds.iter().all(|f| f.image.is_some())
    }

    /// Works out the alignment from the current pictures, in the background.
    pub fn auto_align(&mut self, ctx: &Context) {
        if !self.can_align() {
            return;
        }
        let [Some(a), Some(b)] = self.feeds.each_ref().map(|f| f.image.clone()) else {
            return;
        };
        self.set_mode(Mode::Look);
        self.toasts.clear();
        let (a_turn, b_turn) = (self.orientation(0), self.orientation(1));
        let start = self.settings.alignment;
        let color = self.settings.align_color;
        let (sender, result) = channel();
        let progress = Arc::<align::Progress>::default();
        let watched = progress.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let found = align::align((&a, a_turn), (&b, b_turn), start, color, &watched);
            let _ = sender.send(found);
            ctx.request_repaint();
        });
        self.search = Some(Search {
            result,
            progress,
            arrangement: self.arrangement(),
            since: Instant::now(),
        });
    }

    pub fn cancel_search(&mut self) {
        if let Some(search) = self.search.take() {
            search.progress.cancel();
        }
    }

    fn finish_auto_align(&mut self) {
        let Some(search) = &self.search else { return };
        let found = match search.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(found) => Ok(found),
            Err(TryRecvError::Disconnected) => Err(()),
        };
        let changed = search.arrangement != self.arrangement();
        self.search = None;
        let toast = match found {
            Err(()) => Toast::new(
                Kind::Problem,
                "Auto-align stopped unexpectedly",
                "Try it again.",
            ),
            _ if changed => Toast::new(
                Kind::Caution,
                "The view changed during auto-align",
                "B was not moved. Try it again.",
            ),
            Ok(None) => Toast::new(
                Kind::Problem,
                "Nothing lines up",
                if self.settings.align_color.is_some() {
                    "Nothing of that color matches, so B was not moved. \
                     Pick another color, or use any color."
                } else {
                    "The pictures have too little in common, so B was not moved. \
                     Adjusting B by hand first can help."
                },
            ),
            Ok(Some(found)) => {
                self.glide_to(found.alignment);
                self.pulse = Some(Instant::now());
                let (kind, title, text) = match found.quality {
                    Quality::Detail => (
                        Kind::Good,
                        "Lined up on fine detail",
                        "Hold W to see only B, or Q for only A.",
                    ),
                    Quality::Shape => (
                        Kind::Caution,
                        "Lined up similar shapes",
                        "They are alike but not identical. Hold Q or W to check by eye.",
                    ),
                    Quality::Pattern => (
                        Kind::Caution,
                        "Roughly lined up",
                        "The pattern fits, the fine detail only partly. \
                         Hold Q or W to check by eye.",
                    ),
                };
                Toast::new(kind, title, text).undoable()
            }
        };
        self.toasts.add(toast);
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if self.mode == mode {
            return;
        }
        if let Some(strength) = self.lent_onion.take() {
            self.settings.onion = false;
            self.settings.onion_strength = strength;
        }
        // Moving B blindly behind a hard edge is guesswork.
        let split = matches!(self.settings.reveal, Reveal::LeftRight | Reveal::TopBottom);
        if mode == Mode::Adjust && split && !self.settings.onion {
            self.lent_onion = Some(self.settings.onion_strength);
            self.settings.onion = true;
            self.settings.onion_strength = 0.5;
        }
        self.mode = mode;
        self.matches = None;
    }

    pub fn toggle_mode(&mut self, mode: Mode) {
        self.set_mode(if self.mode == mode { Mode::Look } else { mode });
    }

    pub fn toggle_onion(&mut self) {
        self.settings.onion = !self.settings.onion;
        self.lent_onion = None;
    }

    /// How much of the hidden microscope shows through the split.
    pub fn onion(&self) -> f32 {
        let split = matches!(self.settings.reveal, Reveal::LeftRight | Reveal::TopBottom);
        // Colors are picked from one picture, so show them unmixed.
        if self.settings.onion && split && self.mode != Mode::PickColor {
            self.settings.onion_strength.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Which microscope is the more visible one before and after the divider.
    /// A strong onion skin shows mostly the picture from the other side.
    pub fn order(&self) -> [usize; 2] {
        let both = self.feeds.iter().all(|f| f.texture.is_some());
        if both && self.onion() > 0.5 {
            [1, 0]
        } else {
            [0, 1]
        }
    }

    fn freeze(&mut self) {
        let frozen = !self.all_frozen();
        for feed in &mut self.feeds {
            feed.frozen = frozen && feed.image.is_some();
        }
    }

    fn all_frozen(&self) -> bool {
        let mut shown = self.feeds.iter().filter(|f| f.image.is_some()).peekable();
        shown.peek().is_some() && shown.all(|f| f.frozen)
    }

    fn choose_file(&mut self, slot: usize, ctx: &Context) {
        let (sender, ctx) = (self.news.0.clone(), ctx.clone());
        thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title(format!("Show a picture as {}", LETTERS[slot]))
                .set_directory(picture::folder())
                .add_filter("Pictures", &["png", "jpg", "jpeg"])
                .pick_file();
            if let Some(path) = picked {
                let _ = sender.send(load_file(slot, path));
                ctx.request_repaint();
            }
        });
    }

    // --- Saving ------------------------------------------------------------------

    pub fn can_save(&self, what: What) -> bool {
        let has = |i: usize| self.feeds[i].image.is_some();
        match what {
            What::One(slot) => has(slot),
            What::Each => has(0) || has(1),
            What::View | What::SideBySide => has(0) && has(1),
        }
    }

    /// What the main save button and the S key do.
    fn usual(&self) -> What {
        match (self.settings.tab, self.settings.reveal) {
            (Tab::Live, _) => What::Each,
            (_, Reveal::Blink) => What::SideBySide,
            _ => What::View,
        }
    }

    fn describe(&self, what: What) -> String {
        let mut parts = vec![picture::date()];
        if what == What::SideBySide {
            parts.push("Side by side".into());
        } else {
            let percent = |v: f32| (v * 100.0).round() as i32;
            parts.push(match self.settings.reveal {
                Reveal::LeftRight => "Left / right".into(),
                Reveal::TopBottom => "Top / bottom".into(),
                Reveal::Blend => format!("Blend, {}% B", percent(self.settings.split)),
                Reveal::Blink => "Side by side".into(),
            });
            if self.onion() > 0.0 {
                parts.push(format!("Onion skin {}%", percent(self.onion())));
            }
        }
        if self.settings.contrast != 1.0 {
            let contrast = (self.settings.contrast * 100.0).round();
            parts.push(format!("Contrast {contrast}%"));
        }
        parts.join("   ·   ")
    }

    fn save(&mut self, what: What, copy: bool, ctx: &Context) {
        if !self.can_save(what) {
            return;
        }
        let what = match what {
            What::View if self.settings.reveal == Reveal::Blink => What::SideBySide,
            _ => what,
        };
        let images = self.feeds.each_ref().map(|f| f.image.clone());
        let turns = [self.orientation(0), self.orientation(1)];
        let names = [self.name(0), self.name(1)];
        let contrast = self.settings.contrast;
        let (alignment, mix, onion) = (self.settings.alignment, self.mix, self.onion());
        let mut details = self.describe(what);
        if what == What::View && self.is_aligned() {
            details += &format!(
                "   ·   B at {:.1}%, turned {}",
                alignment.scale * 100.0,
                view::degrees(alignment.degrees)
            );
        }
        let captioned = self.settings.caption;
        let order = self.order();
        let mm = self.mm_per_pixel(0);
        let render = move || -> Vec<(String, ColorImage)> {
            let images = images.map(|i| i.map(|i| picture::with_contrast(&i, contrast)));
            let one = |slot: usize| {
                let image = images[slot].as_ref()?;
                let label = format!("{}_{}", LETTERS[slot], names[slot]);
                Some((label, picture::oriented(image, turns[slot])))
            };
            let (a, b) = match (what, &images) {
                (What::One(slot), _) => return one(slot).into_iter().collect(),
                (What::Each, _) => return (0..2).filter_map(one).collect(),
                (_, [Some(a), Some(b)]) => ((a, turns[0]), (b, turns[1])),
                _ => return Vec::new(),
            };
            let mut caption = Caption {
                order: [0, 1],
                names: names.clone(),
                details,
                marks: [None, None],
                divider: None,
                scale: None,
                second: None,
            };
            let (kind, image) = if what == What::SideBySide {
                let (image, start) = picture::side_by_side(a, b);
                caption.marks = [
                    Some(pos2(16.0, 16.0)),
                    Some(pos2(start as f32 + 16.0, 16.0)),
                ];
                caption.second = Some(start as f32);
                ("Side-by-side", image)
            } else {
                let image = picture::combined(a, b, alignment, mix, onion);
                let (wide, high) = (image.size[0] as f32, image.size[1] as f32);
                // A mark at the far edge has about this size.
                let mark = (wide.min(high) / 40.0).clamp(14.0, 40.0) * 1.7 + 16.0;
                let ends = match mix {
                    Mix::TopBottom(_) => [pos2(16.0, 16.0), pos2(16.0, high - mark)],
                    _ => [pos2(16.0, 16.0), pos2(wide - mark, 16.0)],
                };
                if !matches!(mix, Mix::Blend(_)) {
                    caption.order = order;
                    let at = |slot: usize| Some(ends[(order[1] == slot) as usize]);
                    caption.marks = [at(0), at(1)];
                    caption.divider = Some(mix);
                }
                caption.scale = mm.map(|mm| caption::scale_bar(mm, wide / 6.0));
                ("Compare", image)
            };
            let image = if captioned {
                caption::add(image, &caption)
            } else {
                image
            };
            vec![(format!("{kind}_{}_{}", names[0], names[1]), image)]
        };
        self.flash = Some(Instant::now());
        let (sender, ctx) = (self.news.0.clone(), ctx.clone());
        thread::spawn(move || {
            let pictures = render();
            let news = if copy {
                pictures
                    .into_iter()
                    .next()
                    .map(|(_, image)| News::Copied(Arc::new(image)))
            } else {
                let paths: anyhow::Result<Vec<_>> = pictures
                    .iter()
                    .map(|(label, image)| {
                        let path = picture::folder().join(picture::file_name(label));
                        picture::save(image, &path).map(|()| path)
                    })
                    .collect();
                match (paths, pictures.into_iter().next()) {
                    (Ok(paths), Some((_, image))) => Some(News::Saved(Saved {
                        paths,
                        image: Arc::new(image),
                    })),
                    (Err(e), _) => Some(News::Failed(
                        "The picture could not be saved",
                        format!("{e:#}"),
                    )),
                    _ => None,
                }
            };
            if let Some(news) = news {
                let _ = sender.send(news);
            }
            ctx.request_repaint();
        });
    }

    fn open_folder(&mut self) {
        let folder = picture::folder();
        let opened = std::fs::create_dir_all(&folder)
            .and_then(|()| Command::new("explorer").arg(folder).spawn());
        if let Err(e) = opened {
            self.problem("The folder could not be opened", e.to_string());
        }
    }

    fn reply(&mut self, reply: Reply, ctx: &Context) {
        let opened = match reply {
            Reply::Undo => {
                self.step(true);
                return;
            }
            Reply::Copy(image) => {
                self.copied(ctx, &image);
                return;
            }
            Reply::Open(path) => Command::new("explorer").arg(path).spawn(),
            // Explorer needs the quotes around the path alone.
            Reply::ShowInFolder(path) => Command::new("explorer")
                .raw_arg(format!("/select,\"{}\"", path.display()))
                .spawn(),
        };
        if let Err(e) = opened {
            self.problem("The picture could not be opened", e.to_string());
        }
    }

    fn copied(&mut self, ctx: &Context, image: &ColorImage) {
        ctx.copy_image(image.clone());
        self.toasts.add(Toast::new(
            Kind::Good,
            "Copied",
            "Paste the picture into any other program.",
        ));
    }

    fn problem(&mut self, title: &str, text: String) {
        self.toasts.add(Toast::new(Kind::Problem, title, text));
    }

    // --- Every frame ---------------------------------------------------------------

    fn refresh(&mut self, ctx: &Context) {
        match self.watcher.changed() {
            Some(Ok(mut devices)) => {
                // An opened picture keeps its place among the cameras.
                let files = self.feeds.iter().filter(|f| f.still);
                let files: Vec<_> = files.filter_map(|f| f.device.clone()).collect();
                devices.extend(files);
                let wanted = assign(&self.settings.slots, &devices);
                devices.retain(|d| !is_file(&d.link));
                self.devices = devices;
                let opened = self.feeds.iter().any(|f| f.still);
                for (slot, device) in wanted.into_iter().enumerate() {
                    // Another camera may fill in for a lost one, but not take
                    // over a frozen picture, or come back after it was
                    // exchanged for an opened one.
                    let feed = &self.feeds[slot];
                    let keeps =
                        feed.device.is_some() && (opened || (feed.frozen && feed.image.is_some()));
                    let moved = |d: &Device| self.settings.slots[slot].as_ref() != Some(&d.link);
                    if let Some(device) = device
                        && !(keeps && moved(&device))
                        && self.feeds[slot].device.as_ref() != Some(&device)
                    {
                        self.open(slot, device, ctx);
                    }
                }
            }
            Some(Err(e)) => self.problem("Could not look for cameras", e),
            None => {}
        }
        for feed in &mut self.feeds {
            feed.update(ctx, self.settings.contrast);
        }
        self.finish_auto_align();
        while let Ok(news) = self.news.1.try_recv() {
            match news {
                News::Saved(saved) => self.toasts.add(Toast::saved(ctx, saved)),
                News::Copied(image) => self.copied(ctx, &image),
                News::Failed(title, text) => self.problem(title, text),
                News::Opened(slot, path, image) => {
                    let device = file_device(&path);
                    self.settings.scope(&device);
                    self.settings.slots[slot] = Some(device.link.clone());
                    self.settings.alignment = Alignment::default();
                    self.feeds[slot].show_file(device, image);
                    self.rulers[slot] = None;
                    self.toasts.add(Toast::new(
                        Kind::Good,
                        format!("Showing a saved picture as {}", LETTERS[slot]),
                        "Choose a camera in its ··· menu to go live again.",
                    ));
                }
            }
        }
        if let Some(glide) = &self.glide {
            if glide.since.elapsed().as_secs_f32() >= GLIDE {
                self.glide = None;
            }
            ctx.request_repaint();
        }
        let busy = ctx.input(|i| i.pointer.any_down());
        self.history.observe(self.arrangement(), busy);
        if self.settings != self.saved && self.last_save.elapsed() > Duration::from_secs(2) {
            self.store();
        }
        // Notice stalled cameras and settled changes without new pictures.
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn store(&mut self) {
        self.last_save = Instant::now();
        match self.settings.save() {
            Ok(()) => self.saved = self.settings.clone(),
            Err(e) => self.problem("The settings could not be saved", format!("{e:#}")),
        }
    }

    fn shortcuts(&mut self, ctx: &Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        let pressed = |modifiers: Modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        let (ctrl, shift) = (Modifiers::COMMAND, Modifiers::SHIFT);
        let plain = |key| pressed(Modifiers::NONE, key);
        if pressed(shift, Key::Questionmark) || plain(Key::Questionmark) || plain(Key::F1) {
            self.help = !self.help;
        }
        if self.help || ctx.memory(|m| m.any_popup_open()) {
            return;
        }
        if pressed(ctrl | shift, Key::Z) || pressed(ctrl, Key::Y) {
            self.step(false);
        }
        if pressed(ctrl, Key::Z) {
            self.step(true);
        }
        // egui turns Ctrl+C into an event of its own.
        if ctx.input(|i| i.events.contains(&egui::Event::Copy)) || pressed(ctrl, Key::C) {
            let what = match self.usual() {
                What::Each => What::SideBySide,
                what => what,
            };
            self.save(what, true, ctx);
        }
        if pressed(shift, Key::S) {
            self.save(What::SideBySide, false, ctx);
        }
        if plain(Key::S) {
            self.save(self.usual(), false, ctx);
        }
        if plain(Key::Num1) {
            self.settings.tab = Tab::Live;
        }
        if plain(Key::Num2) {
            self.settings.tab = Tab::Compare;
        }
        if plain(Key::Space) {
            self.freeze();
        }
        if plain(Key::X) {
            self.swap();
        }
        if plain(Key::M) {
            self.toggle_mode(Mode::Measure);
        }
        if plain(Key::T) {
            self.toggle_dark(ctx);
        }
        if plain(Key::F11) {
            let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!full));
        }
        if plain(Key::Num0) {
            self.zooms.iter_mut().for_each(Zoom::reset);
            self.compare_zoom.reset();
        }
        if plain(Key::Escape) {
            if self.search.is_some() {
                self.cancel_search();
            } else {
                self.set_mode(Mode::Look);
            }
        }
        match self.settings.tab {
            Tab::Live => {
                if plain(Key::L) {
                    self.toggle_link();
                }
            }
            Tab::Compare => self.compare_shortcuts(ctx),
        }
    }

    fn toggle_dark(&mut self, ctx: &Context) {
        self.settings.dark = !self.settings.dark;
        theme::set_dark(ctx, self.settings.dark);
    }

    fn toggle_link(&mut self) {
        self.settings.linked = !self.settings.linked;
        if self.settings.linked {
            self.zooms[1] = self.zooms[0];
        }
    }

    // --- Bars --------------------------------------------------------------------

    fn top_bar(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let compact = ui.available_width() < 1240.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let before = self.settings.tab;
            segmented(
                ui,
                &mut self.settings.tab,
                &[
                    (
                        Tab::Live,
                        None,
                        "Live feeds",
                        "Both pictures side by side",
                        "1",
                    ),
                    (
                        Tab::Compare,
                        None,
                        "Compare",
                        "One picture over the other",
                        "2",
                    ),
                ],
                false,
            );
            if before != self.settings.tab && self.settings.tab == Tab::Live {
                self.leave_compare();
            }
            ui.add_space(GROUP - GAP);
            let changed = self.settings.contrast != 1.0;
            let reset = Tool::icon(Icon::Contrast).selected(changed).hint(
                if changed {
                    "Contrast of both pictures. Click to go back to 100%"
                } else {
                    "Contrast of both pictures"
                },
                "",
            );
            if ui.add(reset).clicked() {
                self.settings.contrast = 1.0;
            }
            let width = if compact { 84.0 } else { 140.0 };
            let mut percent = self.settings.contrast * 100.0;
            let slider = theme::slider(ui, &mut percent, [25.0, 400.0], true, width);
            // 100% is easy to find again.
            if slider.dragged() && (percent - 100.0).abs() < 4.0 {
                percent = 100.0;
            }
            let value = DragValue::new(&mut percent)
                .range(25.0..=400.0)
                .max_decimals(0)
                .suffix("%");
            if ui.add(value).changed() || slider.changed() {
                self.settings.contrast = percent / 100.0;
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if ui
                    .add(Tool::icon(Icon::Help).hint("Keyboard shortcuts", "F1"))
                    .clicked()
                {
                    self.help = true;
                }
                let (icon, text) = match self.settings.dark {
                    true => (Icon::Sun, "Light mode"),
                    false => (Icon::Moon, "Dark mode"),
                };
                if ui.add(Tool::icon(icon).hint(text, "T")).clicked() {
                    self.toggle_dark(ui.ctx());
                }
                if ui
                    .add(Tool::icon(Icon::Folder).hint("Open the folder with saved pictures", ""))
                    .clicked()
                {
                    self.open_folder();
                }
                ui.add_space(GROUP - 8.0);
                self.save_buttons(ui, actions);
                ui.spacing_mut().item_spacing.x = if compact { 4.0 } else { GAP };
                ui.add_space(GROUP - GAP);
                let frozen = self.all_frozen();
                let (icon, text, about) = if frozen {
                    (Icon::Play, "Resume", "Go back to live pictures")
                } else {
                    (Icon::Pause, "Freeze", "Hold both pictures still")
                };
                let tool = |icon, text| match compact {
                    true => Tool::icon(icon),
                    false => Tool::new(icon, text),
                };
                if ui
                    .add_enabled(
                        self.can_save(What::Each),
                        tool(icon, text).selected(frozen).hint(about, "Space"),
                    )
                    .clicked()
                {
                    self.freeze();
                }
                if ui
                    .add(tool(Icon::Swap, "Swap").hint("Swap A and B", "X"))
                    .clicked()
                {
                    self.swap();
                }
                let measuring = self.mode == Mode::Measure;
                if ui
                    .add(
                        tool(Icon::Ruler, "Measure")
                            .selected(measuring)
                            .hint("Measure a distance, or set the scale for a scale bar", "M"),
                    )
                    .clicked()
                {
                    self.toggle_mode(Mode::Measure);
                }
                if self.settings.tab == Tab::Live
                    && ui
                        .add(
                            tool(Icon::Link, "Link zoom")
                                .selected(self.settings.linked)
                                .hint("Zoom and pan both pictures together", "L"),
                        )
                        .clicked()
                {
                    self.toggle_link();
                }
                ui.add_space(GROUP - 8.0);
                let now = self.arrangement();
                let redo = Tool::icon(Icon::Redo).hint("Redo", "Ctrl+Y");
                if ui.add_enabled(self.history.can_redo(&now), redo).clicked() {
                    self.step(false);
                }
                let undo = Tool::icon(Icon::Undo)
                    .hint("Undo a move, rotation, mirroring or swap", "Ctrl+Z");
                if ui.add_enabled(self.history.can_undo(&now), undo).clicked() {
                    self.step(true);
                }
            });
        });
    }

    fn leave_compare(&mut self) {
        if matches!(self.mode, Mode::PickColor | Mode::Adjust) {
            self.set_mode(Mode::Look);
        }
    }

    /// Saves in one click, with other ways to save in a menu next to it.
    fn save_buttons(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let usual = self.usual();
        let (text, about) = match usual {
            What::Each => ("Save both", "Save each picture at full resolution"),
            _ => ("Save", "Save this comparison at full resolution"),
        };
        ui.spacing_mut().item_spacing.x = 2.0;
        let more = Tool::icon(Icon::Down).hint("More ways to save", "");
        let more = ui.add_enabled(self.can_save(What::Each), more);
        let save = Tool::new(Icon::Save, text).primary().hint(about, "S");
        if ui.add_enabled(self.can_save(usual), save).clicked() {
            actions.push(Action::Save(usual, false));
        }
        ui.spacing_mut().item_spacing.x = 4.0;
        menu(ui, "save", &more, 300.0, |ui| {
            let mut choices = vec![
                (What::SideBySide, "Save A and B side by side", "Shift+S"),
                (What::Each, "Save A and B as two pictures", ""),
                (What::One(0), "Save only A", ""),
                (What::One(1), "Save only B", ""),
            ];
            if usual == What::View {
                choices.insert(0, (What::View, "Save this comparison", "S"));
            }
            for (what, text, key) in choices {
                if menu_item(ui, text, key, false, self.can_save(what)).clicked() {
                    actions.push(Action::Save(what, false));
                    ui.memory_mut(|m| m.close_popup());
                }
            }
            ui.separator();
            let copy = match usual {
                What::View => What::View,
                _ => What::SideBySide,
            };
            if menu_item(
                ui,
                "Copy to paste elsewhere",
                "Ctrl+C",
                false,
                self.can_save(copy),
            )
            .clicked()
            {
                actions.push(Action::Save(copy, true));
                ui.memory_mut(|m| m.close_popup());
            }
            ui.separator();
            let caption = &mut self.settings.caption;
            let text = "Add names, date and scale";
            if menu_item(ui, text, "", *caption, true).clicked() {
                *caption = !*caption;
            }
        });
    }

    fn footer(&self, ui: &mut Ui) {
        let slides = matches!(self.settings.reveal, Reveal::LeftRight | Reveal::TopBottom);
        let hints: &[(&str, &str)] = match (self.mode, self.settings.tab) {
            (Mode::PickColor, _) => &[
                ("Click", "use the color under the pointer"),
                ("Scroll", "zoom"),
                ("Esc", "cancel"),
            ],
            (Mode::Measure, _) => &[
                ("Drag", "measure"),
                ("Drag an end", "correct it"),
                ("Right-drag", "pan"),
                ("Esc", "done"),
            ],
            (Mode::Adjust, _) => &[
                ("Drag", "move B"),
                ("Ctrl+Scroll", "resize"),
                ("Shift+Scroll", "turn"),
                ("Arrows", "nudge"),
                ("Shift+Arrows", "nudge further"),
                ("Right-drag", "pan"),
                ("Esc", "done"),
            ],
            (_, Tab::Live) => &[
                ("Scroll", "zoom"),
                ("Drag", "pan"),
                ("Double-click", "whole picture"),
                ("Space", "freeze"),
                ("S", "save"),
            ],
            (_, Tab::Compare) if !slides => &[
                ("Scroll", "zoom"),
                ("Drag", "pan"),
                ("Hold Q / W", "only A / only B"),
                ("A", "auto-align"),
                ("C", "pick color"),
                ("S", "save"),
            ],
            (_, Tab::Compare) => &[
                ("Drag", "reveal"),
                ("Scroll", "zoom"),
                ("Right-drag", "pan"),
                ("Hold Q / W", "only A / only B"),
                ("A", "auto-align"),
                ("O", "onion skin"),
                ("S", "save"),
            ],
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (key, text) in hints {
                let font = egui::FontId::proportional(12.0);
                let width = |t: &str| {
                    let galley =
                        ui.fonts(|f| f.layout_no_wrap(t.into(), font.clone(), colors().weak));
                    galley.size().x
                };
                if ui.available_width() < width(key) + width(text) + 40.0 {
                    break;
                }
                keycap(ui, key);
                ui.label(RichText::new(*text).size(12.0).color(colors().weak));
                ui.add_space(10.0);
            }
        });
    }

    fn help_sheet(&mut self, ctx: &Context) {
        if !self.help {
            return;
        }
        const GROUPS: [(&str, &[(&str, &str)]); 4] = [
            (
                "View",
                &[
                    ("1 / 2", "Live feeds, Compare"),
                    ("Scroll", "Zoom"),
                    ("0", "Whole picture (or double-click)"),
                    ("Space", "Freeze or resume both"),
                    ("X", "Swap A and B"),
                    ("L", "Link zoom in Live feeds"),
                    ("T", "Light or dark mode"),
                    ("F11", "Full screen"),
                ],
            ),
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
                "Line up",
                &[
                    ("A", "Auto-align"),
                    ("C", "Pick the color to align by"),
                    ("D", "Adjust B by hand"),
                    ("Ctrl+Z / Y", "Undo, redo"),
                ],
            ),
            (
                "Keep",
                &[
                    ("S", "Save"),
                    ("Shift+S", "Save side by side"),
                    ("Ctrl+C", "Copy the picture"),
                    ("M", "Measure, set the scale"),
                ],
            ),
        ];
        let modal = egui::Modal::new("help".into())
            .frame(theme::floating().inner_margin(Margin::same(24)))
            .show(ctx, |ui| {
                ui.set_width(640.0);
                ui.spacing_mut().interact_size.y = 20.0;
                let close = ui.horizontal(|ui| {
                    ui.heading("Keyboard and mouse");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add(Tool::icon(Icon::Close).hint("Close", "Esc"))
                            .clicked()
                    })
                    .inner
                });
                ui.add_space(GAP);
                for pair in GROUPS.chunks(2) {
                    ui.columns(2, |columns| {
                        for (ui, (title, keys)) in columns.iter_mut().zip(pair) {
                            ui.add_space(GAP);
                            ui.label(
                                RichText::new(*title)
                                    .font(theme::strong(14.0))
                                    .color(colors().bold),
                            );
                            for (key, text) in *keys {
                                ui.horizontal(|ui| {
                                    let from = ui.cursor().min.x;
                                    keycap(ui, key);
                                    ui.add_space(from + 92.0 - ui.cursor().min.x);
                                    ui.label(RichText::new(*text).color(colors().weak));
                                });
                            }
                        }
                    });
                }
                close.inner
            });
        if modal.inner || modal.should_close() {
            self.help = false;
        }
    }

    // --- Measuring ------------------------------------------------------------------

    /// Draws and changes the measured line on one picture.
    pub fn measure(
        &mut self,
        painter: &egui::Painter,
        response: &Response,
        slot: usize,
        canvas: Rect,
    ) {
        if self.mode != Mode::Measure {
            return;
        }
        let orientation = self.orientation(slot);
        let on_screen = |q: Pos2| canvas.min + orientation.shown(q).to_vec2() * canvas.size();
        let on_image = |p: Pos2| {
            let p = ((p - canvas.min) / canvas.size()).to_pos2();
            orientation.source(p.clamp(Pos2::ZERO, pos2(1.0, 1.0)))
        };
        let primary = egui::PointerButton::Primary;
        if response.drag_started_by(primary)
            && let Some(from) = response.ctx.input(|i| i.pointer.press_origin())
        {
            self.measured = slot;
            // Take hold of an end that is close, or start a new line.
            let line = self.rulers[slot].map(|line| line.map(on_screen));
            let near = line.and_then(|line| {
                let near = |i: usize| (line[i] - from).length() < 14.0;
                (0..2).find(|i| near(*i))
            });
            self.rulers[slot] = Some(match (near, self.rulers[slot]) {
                (Some(i), Some(line)) => [line[1 - i], line[i]],
                _ => [on_image(from); 2],
            });
        }
        if response.dragged_by(primary)
            && let Some(pointer) = response.interact_pointer_pos()
            && let Some(line) = &mut self.rulers[slot]
        {
            line[1] = on_image(pointer);
        }
        if let Some(line) = self.rulers[slot] {
            let text = self.length(slot).map_or(String::new(), |(pixels, mm)| {
                mm.map_or(format!("{pixels:.0} px"), caption::length_text)
            });
            view::ruler(painter, line.map(on_screen), &text);
        }
    }

    /// The measured length in pixels, and in millimeters if the scale is known.
    fn length(&self, slot: usize) -> Option<(f32, Option<f32>)> {
        let [from, to] = self.rulers[slot]?;
        let [w, h] = self.feeds[slot].image.as_ref()?.size;
        let pixels = ((to - from) * vec2(w as f32, h as f32)).length();
        Some((pixels, self.mm_per_pixel(slot).map(|mm| mm * pixels)))
    }

    fn measure_panel(&mut self, ui: &mut Ui) {
        let slot = self.measured;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let (Some((pixels, mm)), Some(device)) =
                (self.length(slot), self.feeds[slot].device.clone())
            else {
                ui.label("Drag across something to measure it");
                if ui.add(Tool::text("Done")).clicked() {
                    self.set_mode(Mode::Look);
                }
                return;
            };
            let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), egui::Sense::hover());
            theme::badge(ui.painter(), rect, slot);
            let text = match mm {
                Some(mm) => caption::length_text(mm),
                None => format!("{pixels:.0} px"),
            };
            ui.label(RichText::new(text).font(theme::strong(14.0)));
            ui.separator();
            ui.label(RichText::new("Real length").color(colors().weak));
            ui.add(
                DragValue::new(&mut self.known_mm)
                    .speed(0.01)
                    .range(0.001..=1000.0)
                    .max_decimals(3)
                    .suffix(" mm"),
            );
            let set = Tool::text(if mm.is_some() {
                "Correct scale"
            } else {
                "Set scale"
            });
            let about = "Use this known length as the scale. It holds until the \
                         magnification of the microscope changes";
            if ui.add_enabled(pixels >= 5.0, set.hint(about, "")).clicked()
                && let Some(image) = &self.feeds[slot].image
            {
                let wide = self.known_mm / pixels * image.size[0] as f32;
                self.settings.scope(&device).wide_mm = Some(wide);
                self.toasts.add(Toast::new(
                    Kind::Good,
                    format!("Scale set for {}", self.name(slot)),
                    "A scale bar now shows on its picture. Set it again after \
                     changing the magnification.",
                ));
            }
            if ui.add(Tool::text("Done")).clicked() {
                self.set_mode(Mode::Look);
            }
        });
    }

    pub fn scale_bar(
        &self,
        painter: &egui::Painter,
        area: Rect,
        corner: egui::Align2,
        slot: usize,
        canvas: Rect,
    ) {
        if let (Some(mm), Some(size)) = (self.mm_per_pixel(slot), self.size(slot)) {
            view::scale_bar(painter, area, corner, mm * size.x / canvas.width());
        }
    }

    // --- Live feeds ------------------------------------------------------------------

    fn live(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let mut moved = None;
        ui.spacing_mut().item_spacing.x = GROUP;
        ui.columns(2, |columns| {
            for (slot, ui) in columns.iter_mut().enumerate() {
                ui.spacing_mut().item_spacing = vec2(GAP, GAP);
                header::show(self, ui, slot, actions);
                let (viewport, response, painter) = view::viewport(ui, Some(slot));
                if let (Some(size), Some(texture)) =
                    (self.size(slot), self.feeds[slot].texture.clone())
                {
                    let drags = self.mode != Mode::Measure;
                    let before = self.zooms[slot];
                    self.zooms[slot].interact(&response, viewport, size, drags, true);
                    let zoom = self.zooms[slot];
                    let canvas = zoom.canvas(viewport, size);
                    if before.canvas(viewport, size) != canvas || response.double_clicked() {
                        moved = Some(slot);
                    }
                    let corners = view::corners(canvas, |p| p);
                    view::draw(&painter, &texture, corners, self.orientation(slot), 1.0);
                    let visible = canvas.intersect(viewport);
                    // At the outer edges, clear of messages in the middle.
                    let corner = [egui::Align2::LEFT_BOTTOM, egui::Align2::RIGHT_BOTTOM][slot];
                    self.scale_bar(&painter, visible, corner, slot, canvas);
                    self.measure(&painter, &response, slot, canvas);
                    if let Some(since) = self.flash
                        && crate::toast::flash(&painter, visible, since)
                    {
                        ui.ctx().request_repaint();
                    }
                    if zoom.factor > 1.01 {
                        let text = format!("{:.1}×", zoom.factor);
                        let at = viewport.right_top() + vec2(-INSET, INSET);
                        view::pill(&painter, at, egui::Align2::RIGHT_TOP, &text);
                    }
                    if self.mode == Mode::Measure {
                        response.on_hover_cursor(CursorIcon::Crosshair);
                    } else if zoom.factor > 1.01 {
                        response.on_hover_cursor(CursorIcon::Grab);
                    }
                } else {
                    header::placeholder(self, &painter, viewport, slot);
                }
            }
        });
        if let Some(slot) = moved
            && self.settings.linked
        {
            self.zooms[1 - slot] = self.zooms[slot];
        }
    }

    /// Panels and messages over the pictures.
    fn overlays(&mut self, ctx: &Context, mut area: Rect) {
        area = area.shrink2(vec2(MARGIN, MARGIN));
        let panel = |id: &'static str| {
            egui::Area::new(id.into())
                .order(egui::Order::Middle)
                .pivot(egui::Align2::CENTER_BOTTOM)
                .fixed_pos(area.center_bottom())
        };
        let shown = match self.mode {
            Mode::Measure => Some(panel("measure").show(ctx, |ui| {
                theme::floating().show(ui, |ui| self.measure_panel(ui));
            })),
            Mode::Adjust if self.settings.tab == Tab::Compare => {
                Some(panel("adjust").show(ctx, |ui| {
                    theme::floating().show(ui, |ui| self.adjust_panel(ui));
                }))
            }
            _ => None,
        };
        if let Some(shown) = shown {
            area.max.y -= shown.response.rect.height() + GAP;
        }
        for reply in self.toasts.show(ctx, area) {
            self.reply(reply, ctx);
        }
    }
}

fn load_file(slot: usize, path: PathBuf) -> News {
    match picture::load(&path) {
        Ok(image) => News::Opened(slot, path, image),
        Err(e) => News::Failed("The picture could not be opened", format!("{e:#}")),
    }
}

/// A menu below a button, in line with its right edge.
pub fn menu(ui: &Ui, id: &str, button: &Response, width: f32, add: impl FnOnce(&mut Ui)) {
    let id = ui.make_persistent_id((id, button.id));
    if button.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    if !ui.memory(|m| m.is_popup_open(id)) {
        return;
    }
    let shown = egui::Area::new(id)
        .kind(egui::UiKind::Popup)
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::RIGHT_TOP)
        .fixed_pos(button.rect.right_bottom() + vec2(0.0, 4.0))
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(width);
                ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    add(ui);
                });
            });
        });
    let escaped = ui.input(|i| i.key_pressed(Key::Escape));
    if escaped || (!button.clicked() && shown.response.clicked_elsewhere()) {
        ui.memory_mut(|m| m.close_popup());
    }
}

/// A line in a menu, with a tick if it is the current choice.
pub fn menu_item(ui: &mut Ui, text: &str, key: &str, ticked: bool, enabled: bool) -> Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), sense);
    let color = if enabled {
        theme::colors().text
    } else {
        colors().weak.gamma_multiply(0.6)
    };
    let painter = ui.painter();
    if enabled && response.hovered() {
        painter.rect_filled(rect, 5.0, theme::colors().raised);
    }
    if ticked {
        let at = pos2(rect.min.x + 14.0, rect.center().y);
        Icon::Check.paint(painter, at, 12.0, colors().bold);
    }
    let left = pos2(rect.min.x + 28.0, rect.center().y);
    let font = egui::FontId::proportional(14.0);
    painter.text(left, egui::Align2::LEFT_CENTER, text, font, color);
    let right = pos2(rect.max.x - 8.0, rect.center().y);
    let font = egui::FontId::proportional(12.0);
    painter.text(right, egui::Align2::RIGHT_CENTER, key, font, colors().weak);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, ticked, text)
    });
    hint(response, "", "")
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.refresh(ctx);
        let dropped = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()));
        if let Some(path) = dropped {
            let _ = self.news.0.send(load_file(1, path));
        }
        self.shortcuts(ctx);
        let mut actions = Vec::new();
        let bar = |vertical: i8| {
            Frame::new()
                .fill(theme::colors().panel)
                .inner_margin(Margin::symmetric(MARGIN as i8, vertical))
        };
        TopBottomPanel::top("tabs")
            .frame(bar(12))
            .show(ctx, |ui| self.top_bar(ui, &mut actions));
        TopBottomPanel::bottom("footer")
            .frame(bar(7))
            .show(ctx, |ui| self.footer(ui));
        if self.settings.tab == Tab::Compare {
            TopBottomPanel::bottom("compare")
                .frame(bar(12))
                .show(ctx, |ui| self.compare_controls(ui));
        }
        let body = Frame::new()
            .fill(theme::colors().panel)
            .inner_margin(Margin::symmetric(MARGIN as i8, 12));
        let area = CentralPanel::default()
            .frame(body)
            .show(ctx, |ui| {
                match self.settings.tab {
                    Tab::Live => self.live(ui, &mut actions),
                    Tab::Compare => self.compare(ui, &mut actions),
                }
                ui.min_rect()
            })
            .inner;
        self.overlays(ctx, area);
        self.help_sheet(ctx);
        for action in actions {
            self.apply(action, ctx);
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.cancel_search();
        self.set_mode(Mode::Look);
        self.store();
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }
}

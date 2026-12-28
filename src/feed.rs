//! A live camera on its own thread, and the list of attached cameras.
use std::{
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};

use crate::{
    camera::{self, Device, Format},
    picture,
};

const STALLED: Duration = Duration::from_secs(5);

struct Frame {
    image: ColorImage,
    fps: f32,
}

#[derive(Default)]
struct Inbox {
    frame: Option<Result<Frame, String>>,
    modes: Option<Vec<Format>>,
}

#[derive(Default)]
pub struct Feed {
    pub device: Option<Device>,
    /// As the camera sent it.
    pub image: Option<Arc<ColorImage>>,
    /// As shown, with the contrast applied.
    pub texture: Option<TextureHandle>,
    /// The last picture of a microscope that went away.
    pub lost: Option<TextureHandle>,
    contrast: f32,
    pub modes: Vec<Format>,
    pub frozen: bool,
    /// A picture from disk rather than a camera.
    pub still: bool,
    pub fps: f32,
    pub error: Option<String>,
    last_frame: Option<Instant>,
    inbox: Arc<Mutex<Inbox>>,
    worker: Option<JoinHandle<()>>,
}

impl Feed {
    /// Switches this feed to a device or resolution, releasing the old one.
    pub fn open(&mut self, device: Device, size: Option<[usize; 2]>, ctx: &Context) {
        let previous = std::mem::take(self).worker;
        self.device = Some(device.clone());
        self.last_frame = Some(Instant::now());
        // Only retain the newest frame. A minimized or busy UI cannot build
        // up a backlog, and dropping the feed ends this worker's next read.
        let inbox = Arc::downgrade(&self.inbox);
        let ctx = ctx.clone();
        self.worker = Some(thread::spawn(move || {
            // The same camera cannot be opened twice, so let the old worker
            // finish. Do not wait forever for one stuck in its driver.
            let start = Instant::now();
            while previous.as_ref().is_some_and(|p| !p.is_finished())
                && start.elapsed() < Duration::from_secs(3)
            {
                thread::sleep(Duration::from_millis(10));
            }
            while inbox.strong_count() > 0 {
                let mut start = Instant::now();
                let mut count = 0;
                let mut fps = 0.0;
                let opened = |modes| {
                    if let Some(inbox) = inbox.upgrade() {
                        inbox.lock().unwrap().modes = Some(modes);
                    }
                };
                let result = camera::stream(&device, size, opened, |frame| {
                    let Some(inbox) = inbox.upgrade() else {
                        return false;
                    };
                    if let Some(image) = frame {
                        count += 1;
                        if start.elapsed().as_secs_f32() >= 1.0 {
                            fps = count as f32 / start.elapsed().as_secs_f32();
                            start = Instant::now();
                            count = 0;
                        }
                        inbox.lock().unwrap().frame = Some(Ok(Frame { image, fps }));
                        ctx.request_repaint();
                    }
                    true
                });
                if let Err(err) = result {
                    if let Some(inbox) = inbox.upgrade() {
                        inbox.lock().unwrap().frame = Some(Err(format!("{err:#}")));
                        ctx.request_repaint();
                    }
                    thread::sleep(Duration::from_secs(2));
                }
            }
        }));
    }

    /// Shows a picture from disk instead of a camera, which is released.
    pub fn show_file(&mut self, device: Device, image: ColorImage) {
        *self = Self {
            device: Some(device),
            image: Some(Arc::new(image)),
            still: true,
            ..Self::default()
        };
    }

    pub fn update(&mut self, ctx: &Context, contrast: f32) {
        let (frame, modes) = {
            let mut inbox = self.inbox.lock().unwrap();
            (inbox.frame.take(), inbox.modes.take())
        };
        if let Some(modes) = modes {
            self.modes = modes;
        }
        match frame {
            Some(Ok(frame)) => {
                self.last_frame = Some(Instant::now());
                self.error = None;
                self.lost = None;
                self.fps = frame.fps;
                // Frozen before anything arrived: keep the first picture.
                if !self.frozen || self.image.is_none() {
                    self.image = Some(Arc::new(frame.image));
                    self.show(ctx, contrast);
                }
            }
            Some(Err(e)) => self.error = Some(e),
            None if self.last_frame.is_some_and(|t| t.elapsed() > STALLED) => {
                self.error
                    .get_or_insert_with(|| "The camera is not sending pictures".into());
            }
            None => {}
        }
        // A frozen or slow picture still follows the slider.
        if self.contrast != contrast {
            self.show(ctx, contrast);
        }
        // Never pass off an old picture as live. A frozen one is kept.
        if !self.frozen && self.error.is_some() {
            self.lost = self.texture.take().or(self.lost.take());
            self.image = None;
        }
    }

    fn show(&mut self, ctx: &Context, contrast: f32) {
        self.contrast = contrast;
        let Some(image) = &self.image else { return };
        let image = if contrast == 1.0 {
            image.clone()
        } else {
            Arc::new(picture::with_contrast(image, contrast))
        };
        if let Some(texture) = &mut self.texture {
            texture.set(image, TextureOptions::LINEAR);
        } else {
            self.texture = Some(ctx.load_texture("microscope", image, TextureOptions::LINEAR));
        }
    }
}

type DeviceList = Result<Vec<Device>, String>;

/// Watches for cameras being plugged in or removed.
pub struct Watcher(Arc<Mutex<Option<DeviceList>>>);

impl Watcher {
    pub fn start(ctx: &Context) -> Self {
        let inbox = Arc::new(Mutex::new(None));
        let sender = Arc::downgrade(&inbox);
        let ctx = ctx.clone();
        thread::spawn(move || {
            let mut last = None;
            while let Some(inbox) = sender.upgrade() {
                let found = Some(camera::devices().map_err(|e| format!("{e:#}")));
                if found != last {
                    *inbox.lock().unwrap() = found.clone();
                    last = found;
                    ctx.request_repaint();
                }
                drop(inbox);
                thread::sleep(Duration::from_secs(2));
            }
        });
        Self(inbox)
    }

    /// The new list, once per change.
    pub fn changed(&self) -> Option<DeviceList> {
        self.0.lock().unwrap().take()
    }
}

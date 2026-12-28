//! Windows Media Foundation capture. Each reader and its COM objects stay on
//! its own worker, so a slow or missing camera never blocks the other one.
use std::{ptr, slice};

use anyhow::{Context, Result, bail, ensure};
use eframe::egui::{Color32, ColorImage};
use windows::{
    Win32::{Media::MediaFoundation::*, System::Com::*},
    core::{GUID, HSTRING},
};
use winreg::{RegKey, enums::HKEY_LOCAL_MACHINE};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const LINK: GUID = MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub link: String,
    pub port: Option<String>,
}

impl Device {
    pub fn is_microscope(&self) -> bool {
        self.name.to_lowercase().contains("microscope")
    }

    pub fn label(&self) -> String {
        match &self.port {
            Some(port) => format!("{} (USB port {port})", self.name),
            None => self.name.clone(),
        }
    }
}

// A UVC camera without a serial number gets a different Windows device
// instance for each socket. The location also lets people tell twins apart.
fn usb_port(link: &str) -> Option<String> {
    let mut parts = link.strip_prefix(r"\\?\")?.split('#');
    if !parts.next()?.eq_ignore_ascii_case("usb") {
        return None;
    }
    let path = format!(
        r"SYSTEM\CurrentControlSet\Enum\USB\{}\{}",
        parts.next()?,
        parts.next()?
    );
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(path).ok()?;
    let location: String = key.get_value("LocationInformation").ok()?;
    let ports: Vec<_> = location
        .split('.')
        .skip(3)
        .map_while(|s| s.parse::<u16>().ok())
        .take_while(|&n| n != 0)
        .map(|n| n.to_string())
        .collect();
    (!ports.is_empty()).then(|| ports.join("."))
}

struct MediaFoundation;

impl MediaFoundation {
    fn start() -> Result<Self> {
        // Called only on dedicated worker threads. Balance a successful COM
        // initialization even if the platform itself is unavailable.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                CoUninitialize();
                return Err(e.into());
            }
        }
        Ok(Self)
    }
}

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

fn video_attributes() -> Result<IMFAttributes> {
    unsafe {
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 2)?;
        let attrs = attrs.context("Could not create camera attributes")?;
        attrs.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
        Ok(attrs)
    }
}

fn attribute(attrs: &IMFAttributes, key: &GUID) -> Result<String> {
    unsafe {
        let n = attrs.GetStringLength(key)? as usize;
        let mut text = vec![0; n + 1];
        attrs.GetString(key, &mut text, None)?;
        Ok(String::from_utf16_lossy(&text[..n]))
    }
}

pub fn devices() -> Result<Vec<Device>> {
    let _mf = MediaFoundation::start()?;
    let attrs = video_attributes()?;
    let mut list = Vec::new();
    unsafe {
        let mut raw = ptr::null_mut();
        let mut count = 0;
        MFEnumDeviceSources(&attrs, &mut raw, &mut count)?;
        // MF owns the allocation format. Move each returned COM reference
        // into Rust ownership, then free only the pointer array with COM.
        for i in 0..count {
            if let Some(activate) = raw.add(i as usize).read()
                && let Ok(link) = attribute(&activate, &LINK)
            {
                list.push(Device {
                    name: attribute(&activate, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME)
                        .unwrap_or_else(|_| "Camera".into()),
                    port: usb_port(&link),
                    link,
                });
            }
        }
        CoTaskMemFree(Some(raw.cast()));
    }
    list.sort_by(|a, b| (&a.port, &a.link).cmp(&(&b.port, &b.link)));
    Ok(list)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub size: [usize; 2],
    pub fps: u32,
    jpeg: bool,
}

impl Format {
    fn read(media: &IMFMediaType) -> Option<Self> {
        unsafe {
            let subtype = media.GetGUID(&MF_MT_SUBTYPE).ok()?;
            if subtype != MFVideoFormat_MJPG && subtype != MFVideoFormat_YUY2 {
                return None;
            }
            let size = media.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
            let rate = media.GetUINT64(&MF_MT_FRAME_RATE).ok()?;
            Some(Self {
                size: [(size >> 32) as usize, size as u32 as usize],
                jpeg: subtype == MFVideoFormat_MJPG,
                fps: (rate >> 32) as u32 / (rate as u32).max(1),
            })
        }
    }

    // Prefer compressed video for two cameras sharing a USB controller.
    // Without an explicit choice, take the sharpest mode that is still smooth.
    fn score(self, wanted: Option<[usize; 2]>) -> (bool, bool, bool, usize, u32) {
        let pixels = self.size[0] * self.size[1];
        (
            wanted == Some(self.size),
            self.jpeg,
            self.fps >= 20,
            pixels.min(1920 * 1080),
            self.fps,
        )
    }

    fn decode(self, bytes: &[u8]) -> Result<ColorImage> {
        if self.jpeg {
            let rgb =
                image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)?.into_rgb8();
            let size = [rgb.width() as usize, rgb.height() as usize];
            return Ok(ColorImage::from_rgb(size, &rgb));
        }
        let [width, height] = self.size;
        ensure!(
            width.is_multiple_of(2) && height > 0 && bytes.len() >= width * height * 2,
            "Incomplete YUY2 frame"
        );
        let mut pixels = Vec::with_capacity(width * height);
        for line in bytes.chunks_exact(bytes.len() / height).take(height) {
            for pair in line[..width * 2].as_chunks::<4>().0 {
                // YUY2 stores two luma values sharing one pair of chroma samples.
                let u = pair[1] as i32 - 128;
                let v = pair[3] as i32 - 128;
                for y in [pair[0], pair[2]] {
                    let luma = 298 * (y as i32 - 16) + 128;
                    let channel = |c: i32| ((luma + c) >> 8).clamp(0, 255) as u8;
                    pixels.push(Color32::from_rgb(
                        channel(409 * v),
                        channel(-100 * u - 208 * v),
                        channel(516 * u),
                    ));
                }
            }
        }
        Ok(ColorImage {
            size: self.size,
            pixels,
        })
    }
}

fn configure(
    reader: &IMFSourceReader,
    wanted: Option<[usize; 2]>,
) -> Result<(Format, Vec<Format>)> {
    let mut formats = Vec::new();
    unsafe {
        for i in 0.. {
            let media = match reader.GetNativeMediaType(VIDEO, i) {
                Ok(media) => media,
                Err(e) if e.code() == MF_E_NO_MORE_TYPES => break,
                Err(e) => return Err(e.into()),
            };
            if let Some(format) = Format::read(&media) {
                formats.push((format, media));
            }
        }
        formats.sort_by_key(|(f, _)| std::cmp::Reverse(f.score(wanted)));
        for (format, media) in formats.clone() {
            if reader.SetCurrentMediaType(VIDEO, None, &media).is_ok() {
                // One entry per resolution, best encoding first.
                let mut choices: Vec<Format> = Vec::new();
                formats.sort_by_key(|(f, _)| std::cmp::Reverse(f.score(None)));
                for (f, _) in &formats {
                    if choices.iter().all(|c| c.size != f.size) {
                        choices.push(*f);
                    }
                }
                choices.sort_by_key(|f| f.size[0] * f.size[1]);
                return Ok((format, choices));
            }
        }
    }
    bail!("No supported MJPEG or YUY2 video mode")
}

fn read_frame(reader: &IMFSourceReader, format: Format) -> Result<Option<ColorImage>> {
    unsafe {
        let mut flags = 0;
        let mut sample = None;
        reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
        let stop = MF_SOURCE_READERF_ENDOFSTREAM.0
            | MF_SOURCE_READERF_ERROR.0
            | MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0;
        ensure!(flags & stop as u32 == 0, "Camera stream stopped or changed");
        let Some(sample) = sample else {
            return Ok(None);
        };
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut ptr = ptr::null_mut();
        let mut len = 0;
        buffer.Lock(&mut ptr, None, Some(&mut len))?;
        // The slice is borrowed from the sample and valid only until Unlock.
        // USB cameras occasionally deliver a truncated picture. Skip it rather
        // than restarting the camera; the feed reports a prolonged gap.
        let frame = if ptr.is_null() || len == 0 {
            None
        } else {
            format.decode(slice::from_raw_parts(ptr, len as usize)).ok()
        };
        buffer.Unlock()?;
        Ok(frame)
    }
}

/// Streams until `receive` returns false. `opened` gets the available modes.
pub fn stream(
    device: &Device,
    wanted: Option<[usize; 2]>,
    opened: impl FnOnce(Vec<Format>),
    mut receive: impl FnMut(Option<ColorImage>) -> bool,
) -> Result<()> {
    let _mf = MediaFoundation::start()?;
    let attrs = video_attributes()?;
    let reader = unsafe {
        attrs.SetString(&LINK, &HSTRING::from(&device.link))?;
        let source = MFCreateDeviceSource(&attrs).context("Cannot open camera")?;
        // By default the reader shuts down its source when released.
        MFCreateSourceReaderFromMediaSource(&source, None)?
    };
    let (format, choices) = configure(&reader, wanted)?;
    opened(choices);
    while receive(read_frame(&reader, format)?) {}
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires two attached USB microscopes"]
    fn dual_capture() -> Result<()> {
        let scopes: Vec<_> = devices()?
            .into_iter()
            .filter(Device::is_microscope)
            .take(2)
            .collect();
        ensure!(scopes.len() == 2, "Detected {} microscopes", scopes.len());
        assert_ne!(scopes[0].link, scopes[1].link);
        let workers: Vec<_> = scopes
            .into_iter()
            .map(|scope| {
                std::thread::spawn(move || {
                    let mut n = 0;
                    let mut start = std::time::Instant::now();
                    stream(
                        &scope,
                        None,
                        |modes| eprintln!("{modes:?}"),
                        |frame| {
                            if let Some(image) = frame {
                                assert_eq!(image.pixels.len(), image.size[0] * image.size[1]);
                                if n == 0 {
                                    start = std::time::Instant::now();
                                    eprintln!(
                                        "{} {:?} streaming {:?}",
                                        scope.name, scope.port, image.size
                                    );
                                }
                                n += 1;
                                // Keeps a late frame, once exposure has settled.
                                if n == 60
                                    && let Ok(folder) = std::env::var("CAPTURE_TO")
                                {
                                    let name = format!(
                                        "{}.png",
                                        scope.link.split('&').nth(3).unwrap_or("scope")
                                    );
                                    crate::picture::save(
                                        &image,
                                        &std::path::Path::new(&folder).join(name),
                                    )
                                    .unwrap();
                                }
                            }
                            n < 61
                        },
                    )?;
                    eprintln!(
                        "Port {:?}: {:.1} fps",
                        scope.port,
                        60.0 / start.elapsed().as_secs_f32()
                    );
                    Ok::<_, anyhow::Error>(())
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap()?;
        }
        Ok(())
    }
}

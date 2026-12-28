//! Choices remembered between runs, stored as JSON in the user's AppData.
use std::{collections::BTreeMap, fs, path::PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::{
    camera::Device,
    picture::{Alignment, Orientation, title},
};

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scope {
    pub name: String,
    pub orientation: Orientation,
    pub size: Option<[usize; 2]>,
    /// What the whole width of the camera image shows, in millimeters.
    pub wide_mm: Option<f32>,
}

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum Tab {
    #[default]
    Live,
    Compare,
}

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum Reveal {
    #[default]
    LeftRight,
    TopBottom,
    Blend,
    /// Alternates between the two.
    Blink,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Names and orientation belong to a device, so they follow it on a swap.
    pub scopes: BTreeMap<String, Scope>,
    /// The Windows device link shown as A and as B.
    pub slots: [Option<String>; 2],
    pub tab: Tab,
    pub reveal: Reveal,
    pub split: f32,
    /// How much of B is in the blend.
    pub blend: f32,
    /// Whether the hidden microscope shows faintly through a split.
    pub onion: bool,
    /// How strongly it shows: 0.5 is an even mix, and 1 hides the other.
    pub onion_strength: f32,
    /// Applied to both pictures; 1 leaves them as they are.
    pub contrast: f32,
    pub alignment: Alignment,
    /// Seconds between the two when blinking.
    pub blink: f32,
    /// Live feeds zoom and pan together.
    pub linked: bool,
    /// Saved comparisons say what they show.
    pub caption: bool,
    /// The dark look, instead of the light one.
    pub dark: bool,
    /// Auto-align only looks at this color, corrected for the lighting.
    pub align_color: Option<[u8; 3]>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            scopes: BTreeMap::new(),
            slots: [None, None],
            tab: Tab::Live,
            reveal: Reveal::LeftRight,
            split: 0.5,
            blend: 0.5,
            onion: false,
            onion_strength: 0.3,
            contrast: 1.0,
            alignment: Alignment::default(),
            blink: 0.6,
            linked: false,
            caption: true,
            dark: false,
            align_color: None,
        }
    }
}

pub fn folder() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("Microcapture"))
}

fn path() -> Option<PathBuf> {
    Some(folder()?.join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        let mut settings: Self = path()
            .and_then(|p| fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        settings.forget_files();
        settings
    }

    /// Opened pictures last for one session; the microscopes then return.
    fn forget_files(&mut self) {
        let had = self.slots.iter().flatten().any(|link| is_file(link));
        if had {
            for slot in &mut self.slots {
                *slot = slot.take().filter(|link| !is_file(link));
            }
            self.alignment = Alignment::default();
        }
        self.scopes.retain(|link, _| !is_file(link));
    }

    pub fn save(&self) -> Result<()> {
        let path = path().context("No settings folder")?;
        fs::create_dir_all(path.parent().unwrap())?;
        // Replace the file in one step so a crash cannot leave half of it.
        let temporary = path.with_extension("tmp");
        fs::write(&temporary, serde_json::to_vec_pretty(self)?)?;
        fs::rename(temporary, path)?;
        Ok(())
    }

    pub fn scope(&mut self, device: &Device) -> &mut Scope {
        self.scopes
            .entry(device.link.clone())
            .or_insert_with(|| Scope {
                name: match &device.port {
                    Some(port) => format!("Microscope on port {port}"),
                    None => device.name.clone(),
                },
                ..Scope::default()
            })
    }
}

const FILE: &str = "file:";

/// Whether a link stands for an opened picture instead of a camera.
pub fn is_file(link: &str) -> bool {
    link.starts_with(FILE)
}

/// Where an opened picture is on disk.
pub fn file_path(link: &str) -> Option<PathBuf> {
    link.strip_prefix(FILE).map(PathBuf::from)
}

/// A stand-in device for a picture opened from disk.
pub fn file_device(path: &std::path::Path) -> Device {
    let name = path.file_stem().unwrap_or(path.as_os_str());
    Device {
        name: title(&name.to_string_lossy()),
        link: format!("{FILE}{}", path.display()),
        port: None,
    }
}

/// Decides which device each slot shows. A saved device always wins its slot;
/// spare microscopes fill the gaps. Other cameras are only used when chosen.
pub fn assign(saved: &[Option<String>; 2], devices: &[Device]) -> [Option<Device>; 2] {
    let mut chosen = saved
        .each_ref()
        .map(|link| devices.iter().find(|d| Some(&d.link) == link.as_ref()));
    if let [Some(a), Some(b)] = chosen
        && a.link == b.link
    {
        chosen[1] = None;
    }
    for i in 0..2 {
        if chosen[i].is_none() {
            let other = chosen[1 - i].map(|d| &d.link);
            chosen[i] = devices
                .iter()
                .find(|d| d.is_microscope() && Some(&d.link) != other);
        }
    }
    chosen.map(|d| d.cloned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str, link: &str) -> Device {
        Device {
            name: name.into(),
            link: link.into(),
            port: None,
        }
    }

    fn links(saved: [Option<&str>; 2], devices: &[Device]) -> [Option<String>; 2] {
        assign(&saved.map(|s| s.map(String::from)), devices).map(|d| d.map(|d| d.link))
    }

    #[test]
    fn slots_follow_saved_devices() {
        let all = [
            device("Webcam", "w"),
            device("USB Microscope", "x"),
            device("USB Microscope", "y"),
        ];
        let some = |a: &str, b: &str| [Some(a.into()), Some(b.into())];
        assert_eq!(links([None, None], &all), some("x", "y"));
        assert_eq!(links([Some("y"), Some("x")], &all), some("y", "x"));
        assert_eq!(links([Some("w"), None], &all), some("w", "x"));
        // Moved to another socket: the new link fills the vacant slot.
        assert_eq!(links([Some("gone"), Some("x")], &all), some("y", "x"));
        // The remaining microscope keeps its letter, and a webcam stays off.
        assert_eq!(
            links([Some("x"), Some("y")], &[all[0].clone(), all[2].clone()]),
            [None, Some("y".into())]
        );
        assert_eq!(links([Some("x"), Some("x")], &all), some("x", "y"));
    }

    #[test]
    fn opened_pictures_are_forgotten() {
        let mut settings = Settings::default();
        let picture = file_device(std::path::Path::new(r"C:\old sample.png"));
        assert_eq!(picture.name, "old sample");
        settings.scope(&picture);
        settings.scope(&device("USB Microscope", "x"));
        settings.slots = [Some("x".into()), Some(picture.link)];
        settings.alignment.degrees = 20.0;
        settings.forget_files();
        assert_eq!(settings.slots, [Some("x".into()), None]);
        assert_eq!(settings.scopes.len(), 1);
        assert_eq!(settings.alignment, Alignment::default());
    }

    #[test]
    fn settings_survive_a_round_trip_and_missing_fields() {
        let mut settings = Settings::default();
        settings.scope(&device("USB Microscope", "x")).name = "Top".into();
        settings.split = 0.25;
        settings.onion = true;
        settings.align_color = Some([120, 110, 90]);
        let json = serde_json::to_string(&settings).unwrap();
        assert!(serde_json::from_str::<Settings>(&json).unwrap() == settings);
        assert!(serde_json::from_str::<Settings>("{}").unwrap() == Settings::default());
        // Files written before onion skinning keep their other choices.
        let old = serde_json::from_str::<Settings>(r#"{"split":0.25}"#).unwrap();
        assert!(old.split == 0.25 && !old.onion && old.onion_strength == 0.3);
        assert!(old.contrast == 1.0);
    }
}

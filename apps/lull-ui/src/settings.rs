//! User settings, persisted as plain `key=value` lines under
//! `~/Library/Application Support/Lull/settings`.
//! New keys must keep old files loadable (unknown lines are ignored).
use crate::menubar::{KIND_BATTERY, KIND_CPU, KIND_DISK, KIND_NETWORK};
use crate::version::Channel;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub show_cpu: bool,
    pub show_memory: bool,
    pub show_network: bool,
    pub show_disk: bool,
    pub show_battery: bool,
    /// 0 = icon only, 1 = icon + value, 2 = value only, 3 = label + value
    /// ("CPU 17%"). Styles other than icon-only keep the sampler running
    /// while panels are closed.
    pub menu_style: u8,
    /// One compact status item (waveform, CPU/memory bars, chevron) instead
    /// of one item per kind. The compact bar is always live.
    pub compact: bool,
    /// Release channel used for update checks; defaults to the build channel.
    pub update_channel: Channel,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            show_cpu: true,
            show_memory: true,
            show_network: true,
            show_disk: true,
            show_battery: true,
            menu_style: 0,
            compact: true,
            update_channel: crate::version::current().channel,
        }
    }
}

impl Settings {
    /// Bitmask in KINDS order; used to detect changes cheaply.
    pub fn mask(&self) -> u8 {
        (self.show_cpu as u8)
            | (self.show_memory as u8) << 1
            | (self.show_network as u8) << 2
            | (self.show_disk as u8) << 3
            | (self.show_battery as u8) << 4
    }

    pub fn needs_text(&self) -> bool {
        self.menu_style != 0 && self.mask() != 0
    }

    /// The compact bar shows live CPU/memory bars even while every panel is
    /// closed, so it needs a running sampler unlike the icon-only layout.
    pub fn needs_live(&self) -> bool {
        self.compact || self.needs_text()
    }

    pub fn visible(&self, kind: u8) -> bool {
        match kind {
            KIND_CPU => self.show_cpu,
            KIND_NETWORK => self.show_network,
            KIND_DISK => self.show_disk,
            KIND_BATTERY => self.show_battery,
            _ => self.show_memory,
        }
    }

    fn path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(PathBuf::from(home).join("Library/Application Support/Lull/settings"))
    }

    pub fn load() -> Self {
        let mut s = Self::default();
        let Some(path) = Self::path() else { return s };
        let Ok(text) = std::fs::read_to_string(path) else {
            return s;
        };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let on = v.trim() == "1";
            match k.trim() {
                "cpu" => s.show_cpu = on,
                "memory" => s.show_memory = on,
                "network" => s.show_network = on,
                "disk" => s.show_disk = on,
                "battery" => s.show_battery = on,
                "menu_style" => {
                    s.menu_style = match v.trim() {
                        "1" => 1,
                        "2" => 2,
                        "3" => 3,
                        _ => 0,
                    }
                }
                "compact" => s.compact = on,
                "update_channel" => {
                    s.update_channel = Channel::from_slug(v.trim()).unwrap_or(s.update_channel)
                }
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        let Some(dir) = path.parent() else { return };
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
        let text = format!(
            "cpu={}\nmemory={}\nnetwork={}\ndisk={}\nbattery={}\nmenu_style={}\ncompact={}\nupdate_channel={}\n",
            self.show_cpu as u8,
            self.show_memory as u8,
            self.show_network as u8,
            self.show_disk as u8,
            self.show_battery as u8,
            self.menu_style,
            self.compact as u8,
            self.update_channel.slug(),
        );
        let _ = std::fs::write(path, text);
    }
}

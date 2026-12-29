use std::collections::BTreeMap;

use ampghost_engine::{DeviceInfo, PendingStore, PresetEntry};
use ampghost_protocol::{Channel, DeviceProfile, PatchImage};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) enum Source {
    #[default]
    Stored,
    Preset(String),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Temp {
    pub(super) image: PatchImage,
    pub(super) baseline: PatchImage,
    pub(super) source: Source,
}

impl Temp {
    pub(super) fn forget_preset(&mut self, key: &str, stored: Option<&PatchImage>) {
        forget_preset(&mut self.source, &mut self.baseline, key, stored);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Cleared {
    pub(super) channel: Channel,
    pub(super) backup: String,
    pub(super) baseline: PatchImage,
    pub(super) source: Source,
    pub(super) waiting: Option<Temp>,
    pub(super) replaced_by: PatchImage,
}

impl Cleared {
    pub(super) fn forget_preset(&mut self, key: &str, stored: Option<&PatchImage>) {
        forget_preset(&mut self.source, &mut self.baseline, key, stored);
        if let Some(waiting) = &mut self.waiting {
            waiting.forget_preset(key, stored);
        }
    }
}

fn forget_preset(
    source: &mut Source,
    baseline: &mut PatchImage,
    key: &str,
    stored: Option<&PatchImage>,
) {
    if !matches!(source, Source::Preset(preset) if preset == key) {
        return;
    }
    *source = Source::Stored;
    if let Some(stored) = stored {
        baseline.clone_from(stored);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Parked {
    pub(super) channel: Channel,
    pub(super) temp: Temp,
}

pub(super) struct BeforeDump {
    pub(super) image: PatchImage,
    pub(super) temp: Option<Temp>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Playing {
    Stored,
    Temp,
    Preset(String),
}

#[derive(Default)]
pub(super) struct Model {
    pub(super) device: Option<DeviceInfo>,
    pub(super) other_senders: Vec<String>,
    pub(super) channel: Option<Channel>,
    pub(super) image: Option<PatchImage>,
    pub(super) baseline: Option<PatchImage>,
    pub(super) source: Source,
    pub(super) stored: Option<PatchImage>,
    pub(super) names: BTreeMap<Channel, String>,
    pub(super) waiting: Option<Temp>,
    pub(super) held: Option<Parked>,
    pub(super) last_played: Option<Parked>,
    pub(super) unoffered: Vec<Parked>,
    pub(super) before_dump: Option<BeforeDump>,
    pub(super) presets: Vec<PresetEntry>,
    pub(super) selected: &'static str,
    pub(super) trial: Trial,
    pub(super) failed_detect: bool,
    pub(super) storing: Option<PendingStore>,
    pub(super) interrupted: Option<PendingStore>,
}

impl Model {
    pub(super) fn profile(&self) -> Option<&'static DeviceProfile> {
        self.device.as_ref().and_then(|device| device.profile)
    }

    pub(super) fn preset(&self, key: &str) -> Option<&PresetEntry> {
        self.presets.iter().find(|entry| entry.key == key)
    }

    pub(super) fn playing(&self) -> Option<Playing> {
        self.row_of(self.image.as_ref()?)
    }

    pub(super) fn row_of(&self, image: &PatchImage) -> Option<Playing> {
        let baseline = self.baseline.as_ref()?;
        let edited = editable_differs(self.profile(), image, baseline);
        match &self.source {
            Source::Unknown => None,
            _ if edited => Some(Playing::Temp),
            Source::Stored => Some(Playing::Stored),
            Source::Preset(key) if self.preset(key).is_some() => Some(Playing::Preset(key.clone())),
            Source::Preset(_) => Some(Playing::Temp),
        }
    }

    pub(super) fn resume(&mut self, temp: Temp, stored_read: bool) {
        if temp.source == Source::Stored {
            if stored_read {
                return;
            }
            self.stored = Some(temp.baseline.clone());
        }
        self.baseline = Some(temp.baseline);
        self.source = temp.source;
    }

    pub(super) fn keep_waiting(&mut self, mut temp: Temp) {
        if let (Source::Stored, Some(stored)) = (&temp.source, &self.stored) {
            temp.baseline = stored.clone();
        }
        self.waiting = Some(temp);
    }

    pub(super) fn playing_name(&self) -> Option<String> {
        self.image.as_ref().map(|image| self.name_playing(image))
    }

    pub(super) fn name_playing(&self, image: &PatchImage) -> String {
        match &self.baseline {
            Some(baseline) => self.name_of(image, baseline, &self.source),
            None => image.name(),
        }
    }

    pub(super) fn temp_name(&self, temp: &Temp) -> String {
        self.name_of(&temp.image, &temp.baseline, &temp.source)
    }

    fn name_of(&self, image: &PatchImage, baseline: &PatchImage, source: &Source) -> String {
        let name = image.name();
        let preset = match source {
            Source::Preset(key) if name == baseline.name() => self.preset(key),
            _ => None,
        };
        preset.map_or(name, |entry| entry.name.trim_end().to_owned())
    }

    pub(super) fn add_preset(&mut self, entry: PresetEntry) {
        self.presets.push(entry);
        self.presets.sort_by_key(|entry| entry.name.to_lowercase());
    }

    pub(super) fn count_as_change_of_stored(&mut self) {
        self.source = Source::Stored;
        if self.stored.is_some() {
            self.baseline.clone_from(&self.stored);
        }
    }

    pub(super) fn end_trial(&mut self) {
        if matches!(std::mem::take(&mut self.trial), Trial::Tried(_)) {
            self.count_as_change_of_stored();
        }
    }

    pub(super) fn forget_preset(&mut self, key: &str) {
        if matches!(&self.source, Source::Preset(preset) if preset == key) {
            self.count_as_change_of_stored();
        }
        let parked = [&mut self.held, &mut self.last_played];
        let temps = parked
            .into_iter()
            .flatten()
            .chain(&mut self.unoffered)
            .map(|parked| &mut parked.temp)
            .chain(&mut self.waiting);
        for temp in temps {
            temp.forget_preset(key, self.stored.as_ref());
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) enum Trial {
    #[default]
    Idle,
    BackingUp,
    Tried(String),
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn editable_differs(
    profile: Option<&'static DeviceProfile>,
    image: &PatchImage,
    other: &PatchImage,
) -> bool {
    image
        .differing_offsets(other)
        .iter()
        .any(|offset| profile.is_none_or(|profile| !profile.store_compare.is_amp_derived(*offset)))
}

pub(super) fn writable(model: &Model) -> bool {
    model.image.is_some() && model.device.as_ref().is_some_and(DeviceInfo::is_supported)
}

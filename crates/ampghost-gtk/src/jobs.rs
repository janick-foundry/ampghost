use std::path::PathBuf;

use ampghost_engine::RequestId;
use ampghost_protocol::{Channel, PatchImage};

use crate::i18n::{tr, trf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FollowUp {
    ApplyPreset { key: String, name: String },
    PlayTemp,
    SendTone { image: PatchImage, name: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    Detect,
    ReadTemp,
    WriteParams,
    WriteChain {
        undo: bool,
    },
    TapTempo,
    ReadSettings {
        open: bool,
    },
    WriteSettings,
    ClearSound,
    RestoreSound,
    Switch(Channel),
    Backup(FollowUp),
    SavePreset {
        name: String,
        image: PatchImage,
    },
    EditPreset(String),
    DeletePreset {
        key: String,
        name: String,
    },
    ApplyPreset(String),
    PlayTemp,
    ListPresets,
    MigratePresets,
    BackupAmp(PathBuf),
    SaveTone {
        name: String,
        image: PatchImage,
    },
    SaveTones {
        tones: Vec<(String, PatchImage)>,
        replaced: Vec<String>,
        skipped: usize,
        failed: usize,
    },
    SendTone(String),
    ExportPresets(PathBuf),
    ReadStored(Channel),
    ReadStoredName(Channel),
    BackupChannel {
        channel: Channel,
        name: String,
        confirmed: PatchImage,
    },
    StoreChannel(Channel),
    CheckChannel(Channel),
    RestoreChannel(Channel),
}

impl Job {
    pub fn shows_status(&self) -> bool {
        !matches!(
            self,
            Self::ListPresets | Self::MigratePresets | Self::TapTempo
        )
    }

    pub fn plays_a_row(&self) -> bool {
        matches!(
            self,
            Self::Switch(_)
                | Self::Backup(_)
                | Self::ApplyPreset(_)
                | Self::PlayTemp
                | Self::SendTone(_)
                | Self::ClearSound
                | Self::RestoreSound
        )
    }

    pub fn replaces_playing(&self) -> bool {
        matches!(self, Self::ClearSound | Self::RestoreSound)
    }

    pub fn status_text(&self) -> String {
        match self {
            Self::Detect => tr("Looking for Katana…"),
            Self::ReadTemp => tr("Reading from Katana…"),
            Self::WriteParams | Self::WriteSettings => tr("Writing…"),
            Self::ReadSettings { .. } => tr("Reading amp settings…"),
            Self::WriteChain { undo: false } => tr("Changing signal chain…"),
            Self::WriteChain { undo: true } => tr("Undoing chain change…"),
            Self::Switch(channel) => {
                trf("Switching to {channel}…", &[("channel", channel.label())])
            }
            Self::Backup(_) => tr("Backing up current sound…"),
            Self::SavePreset { name, .. } | Self::EditPreset(name) => {
                trf("Saving preset “{name}”…", &[("name", name)])
            }
            Self::DeletePreset { name, .. } => trf("Deleting “{name}”…", &[("name", name)]),
            Self::ApplyPreset(name) => trf("Applying “{name}”…", &[("name", name)]),
            Self::PlayTemp => tr("Loading the unsaved change…"),
            Self::BackupAmp(_) => tr("Backing up amp…"),
            Self::SaveTone { name, .. } => trf("Saving “{name}”…", &[("name", name)]),
            Self::SaveTones { .. } => tr("Saving presets…"),
            Self::RestoreSound => tr("Putting back the previous sound…"),
            Self::ClearSound => tr("Clearing sound…"),
            Self::SendTone(name) => trf("Sending “{name}” to temp…", &[("name", name)]),
            Self::ExportPresets(_) => tr("Exporting presets…"),
            Self::ReadStored(channel) | Self::ReadStoredName(channel) => {
                trf("Reading {channel}…", &[("channel", channel.label())])
            }
            Self::BackupChannel { channel, .. } => {
                trf("Backing up {channel}…", &[("channel", channel.label())])
            }
            Self::StoreChannel(channel) => {
                trf("Saving to {channel}…", &[("channel", channel.label())])
            }
            Self::CheckChannel(channel) => {
                trf("Checking {channel}…", &[("channel", channel.label())])
            }
            Self::RestoreChannel(channel) => {
                trf("Restoring {channel}…", &[("channel", channel.label())])
            }
            Self::ListPresets | Self::MigratePresets | Self::TapTempo => String::new(),
        }
    }
}

#[derive(Debug, Default)]
pub struct Jobs {
    entries: Vec<(RequestId, Job)>,
}

impl Jobs {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn push(&mut self, request: RequestId, job: Job) {
        self.entries.push((request, job));
    }

    pub fn finish(&mut self, request: RequestId) -> Option<Job> {
        let index = self.entries.iter().position(|(id, _)| *id == request)?;
        Some(self.entries.remove(index).1)
    }

    pub fn contains(&self, job: &Job) -> bool {
        self.iter().any(|queued| queued == job)
    }

    pub fn front(&self) -> Option<&Job> {
        self.iter().next()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Job> {
        self.entries.iter().map(|(_, job)| job)
    }
}

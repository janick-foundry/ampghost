use ampghost_protocol::{
    Channel, Dt1, Identity, PatchImage, ProgramChangeMap, SettingsImage, TapTempo, VerifyReport,
};
use ampghost_store::FullBackup;

use crate::error::EngineError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamWrite {
    pub id: String,
    pub value: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RequestId(u64);

impl RequestId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn value(self) -> u64 {
        self.0
    }
}

impl std::fmt::Display for RequestId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{}", self.0)
    }
}

#[derive(Debug)]
pub struct Envelope {
    pub request: Option<RequestId>,
    pub event: Event,
}

impl Envelope {
    pub fn answers(&self, request: RequestId) -> bool {
        self.request == Some(request) && self.event.is_terminal()
    }
}

#[derive(Debug)]
pub enum Command {
    Detect,
    ReadTemp,
    WriteTemp {
        image: PatchImage,
        channel: Option<Channel>,
    },
    WriteParams {
        writes: Vec<ParamWrite>,
        channel: Option<Channel>,
    },
    WriteChain {
        pattern: u8,
        channel: Option<Channel>,
    },
    TapTempo(TapTempo),
    ReadSettings,
    WriteSettings(Vec<ParamWrite>),
    ClearTemp {
        channel: Option<Channel>,
    },
    SwitchChannel(Channel),
    ReloadChannel(Channel),
    BackupTemp {
        key: String,
        channel: Option<Channel>,
    },
    ReadFullBackup,
    RestoreBackup {
        key: String,
        channel: Option<Channel>,
    },
    ReadStored(Channel),
    ReadStoredName(Channel),
    BackupChannel {
        channel: Channel,
        stamp: String,
    },
    StoreToChannel {
        channel: Channel,
        name: String,
        backup: String,
        confirmed: PatchImage,
    },
    CheckChannel(PendingStore),
    RestoreChannel {
        channel: Channel,
        backup: String,
        stamp: String,
    },
    SavePreset {
        name: String,
        note: Option<String>,
        replace: Option<String>,
    },
    SaveImportedPreset {
        name: String,
        image: PatchImage,
        note: Option<String>,
        replace: Option<String>,
    },
    SaveImportedPresets(Vec<ImportedPreset>),
    ExportLiveset {
        keys: Vec<String>,
        name: String,
    },
    ApplyPreset {
        key: String,
        channel: Option<Channel>,
    },
    EditPreset(PresetEdit),
    DeletePreset {
        key: String,
    },
    ListPresets,
    FindOutdatedPresets,
    MigratePresets,
    ListBackups,
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub port: String,
    pub identity: Identity,
    pub profile: Option<&'static ampghost_protocol::DeviceProfile>,
}

impl DeviceInfo {
    pub fn model_name(&self) -> String {
        self.profile.map_or_else(
            || format!("unknown device {}", self.identity.hex()),
            |profile| profile.name.to_owned(),
        )
    }

    pub fn is_supported(&self) -> bool {
        self.profile.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectReport {
    pub device: DeviceInfo,
    pub current_channel: Option<Channel>,
    pub program_change_map: Option<ProgramChangeMap>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteOutcome {
    pub attempts: u8,
    pub packets: usize,
    pub report: VerifyReport,
    pub image: PatchImage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainOutcome {
    pub previous: Option<u8>,
    pub requested: u8,
    pub actual: Option<u8>,
    pub order: Vec<u8>,
    pub packets: usize,
    pub report: VerifyReport,
    pub image: PatchImage,
}

impl ChainOutcome {
    pub fn is_normalised(&self) -> bool {
        self.actual != Some(self.requested)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchOutcome {
    pub channel: Channel,
    pub program: u8,
    pub attempts: u8,
    pub reloaded: bool,
    pub temp: PatchImage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingStore {
    pub channel: Channel,
    pub backup: String,
    pub intended: PatchImage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredCheck {
    Saved,
    Unchanged,
    Unclear { bytes: usize },
    Unreadable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreReport {
    pub pending: PendingStore,
    pub check: StoredCheck,
}

impl StoreReport {
    pub fn is_verified(&self) -> bool {
        self.check == StoredCheck::Saved
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedPreset {
    pub name: String,
    pub image: PatchImage,
    pub note: Option<String>,
    pub replace: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetEdit {
    pub key: String,
    pub name: Option<String>,
    pub note: Option<String>,
    pub replace_sound: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetEntry {
    pub key: String,
    pub name: String,
    pub model: String,
    pub created: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutdatedPreset {
    pub key: String,
    pub version: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    EditorMode,
    Writing {
        packets: usize,
    },
    Verifying {
        attempt: u8,
    },
    Rewriting {
        bytes: usize,
    },
    WaitingForAmp {
        millis: u64,
    },
    ProgramChange {
        program: u8,
        attempt: u8,
    },
    ConfirmingChannel {
        attempt: u8,
    },
    ReadingTemp,
    ReadingBackup {
        done: usize,
        total: usize,
    },
    Reloading {
        channel: Channel,
    },
    ReadingStored {
        channel: Channel,
        done: usize,
        total: usize,
    },
    Bouncing {
        channel: Channel,
    },
    BackingUpChannel {
        channel: Channel,
        done: usize,
        total: usize,
    },
    BackingUpTemp,
    PreparingStore {
        channel: Channel,
    },
    StoringChannel {
        channel: Channel,
    },
    CheckingChannel {
        channel: Channel,
        done: usize,
        total: usize,
    },
}

#[derive(Debug, Clone)]
pub struct AmpSwitch {
    pub channel: Channel,
    pub temp: PatchImage,
    pub from_dump: bool,
}

#[derive(Debug)]
pub enum Event {
    Detected(DetectReport),
    TempRead(PatchImage),
    Progress(Stage),
    WriteVerified(WriteOutcome),
    ChainWritten(ChainOutcome),
    TempoTapped,
    SettingsRead(SettingsImage),
    SettingsWritten(SettingsImage),
    TempCleared {
        key: String,
        image: PatchImage,
    },
    ChannelSwitched(SwitchOutcome),
    BackupSaved {
        key: String,
        image: PatchImage,
    },
    FullBackupRead(FullBackup),
    StoredRead {
        channel: Channel,
        image: PatchImage,
    },
    StoredName {
        channel: Channel,
        name: String,
    },
    ChannelBackedUp {
        channel: Channel,
        key: String,
        name: String,
    },
    StoreStarted(PendingStore),
    ChannelStored(StoreReport),
    ChannelChecked(StoreReport),
    ChannelRestored(StoreReport),
    Restored {
        key: String,
        outcome: WriteOutcome,
    },
    PresetSaved {
        key: String,
        name: String,
    },
    PresetsSaved {
        keys: Vec<String>,
    },
    PresetEdited {
        key: String,
        name: String,
        replaced: bool,
    },
    PresetDeleted {
        key: String,
    },
    PresetApplied {
        key: String,
        name: String,
        outcome: WriteOutcome,
    },
    Presets(Vec<PresetEntry>),
    OutdatedPresets(Vec<OutdatedPreset>),
    PresetsMigrated {
        migrated: Vec<String>,
        failed: Vec<String>,
    },
    LivesetEncoded {
        text: String,
        patches: usize,
    },
    Backups(Vec<String>),
    Unsolicited(Dt1),
    AmpSwitched(AmpSwitch),
    OtherSenders(Vec<String>),
    Disconnected {
        port: String,
    },
    Reconnected(DetectReport),
    Failed(EngineError),
    ShutDown,
}

impl Event {
    pub fn is_terminal(&self) -> bool {
        !matches!(
            self,
            Self::Progress(_)
                | Self::StoreStarted(_)
                | Self::Unsolicited(_)
                | Self::AmpSwitched(_)
                | Self::OtherSenders(_)
                | Self::Disconnected { .. }
                | Self::Reconnected(_)
        )
    }
}

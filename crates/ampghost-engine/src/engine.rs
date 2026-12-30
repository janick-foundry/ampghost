use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ampghost_midi::{MidiBackend, PortInfo, PortWatch, katana_candidates};
use ampghost_params::{ParamTable, ParamsError};
use ampghost_protocol::{
    Channel, DeviceProfile, Dt1, LinkedType, PATCH_NAME, PROFILES, PatchImage, PatchOffset,
    ProtocolError, VerifyRules, verify,
};
use ampghost_store::{
    FullBackup, LiveSetPatch, NamedBlock, PRESET_VERSION, Preset, PresetStorage, StoreError,
    TSL_MAX_PATCHES, blocks_to_image, decode_preset, decode_syx, encode_preset, encode_syx,
    encode_tsl, image_to_blocks, migrate_preset, preset_key, preset_version, read_preset_summary,
    validate_key,
};

use crate::clock::Clock;
use crate::command::{
    ChainOutcome, Command, DetectReport, Event, ImportedPreset, OutdatedPreset, ParamWrite,
    PendingStore, PresetEdit, PresetEntry, Stage, StoreReport, StoredCheck, SwitchOutcome,
    WriteOutcome,
};
use crate::error::EngineError;
use crate::session::Session;
use crate::timings::Timings;

const EDITOR_OFF_GRACE: Duration = Duration::from_millis(500);

pub struct Engine {
    backend: Box<dyn MidiBackend>,
    clock: Arc<dyn Clock>,
    timings: Timings,
    presets: Box<dyn PresetStorage>,
    backups: Box<dyn PresetStorage>,
    session: Option<Session>,
    lost: bool,
    auto_connect: bool,
    next_port_check: Option<Instant>,
    probed: HashMap<String, u8>,
    other_senders: Option<Vec<String>>,
    watch: Option<PortWatch>,
    cancel: Arc<AtomicBool>,
}

impl Engine {
    pub fn new(
        backend: Box<dyn MidiBackend>,
        clock: Arc<dyn Clock>,
        presets: Box<dyn PresetStorage>,
        backups: Box<dyn PresetStorage>,
    ) -> Self {
        Self {
            backend,
            clock,
            timings: Timings::default(),
            presets,
            backups,
            session: None,
            lost: false,
            auto_connect: false,
            next_port_check: None,
            probed: HashMap::new(),
            other_senders: None,
            watch: None,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    pub fn watch_ports(&mut self, notify: Box<dyn Fn() + Send>) {
        match self.backend.watch(notify) {
            Ok(watch) => self.watch = Some(watch),
            Err(error) => tracing::warn!(
                error = &error as &dyn std::error::Error,
                "MIDI port announcements unavailable, checking ports periodically"
            ),
        }
    }

    pub fn ports_changed(&mut self, sink: &mut dyn FnMut(Event)) {
        self.next_port_check = Some(self.clock.now() + self.timings.port_check);
        let ports = match self.backend.ports() {
            Ok(ports) => ports,
            Err(error) => {
                tracing::debug!(
                    error = &error as &dyn std::error::Error,
                    "listing MIDI ports failed"
                );
                return;
            }
        };
        if let Some(session) = self.session.as_ref() {
            let port = session.device().port.clone();
            let listed = ports.iter().any(|candidate| candidate.name == port);
            if !listed || !session.is_present() {
                self.disconnect(sink);
            } else {
                self.report_other_senders(sink);
            }
            return;
        }
        if self.auto_connect {
            self.connect_new(&ports, sink);
        }
    }

    fn report_other_senders(&mut self, sink: &mut dyn FnMut(Event)) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let port = PortInfo {
            name: session.device().port.clone(),
        };
        let senders = match self.backend.other_senders(&port) {
            Ok(senders) => senders,
            Err(error) => {
                tracing::debug!(
                    error = &error as &dyn std::error::Error,
                    "listing other senders failed"
                );
                return;
            }
        };
        if self.other_senders.as_ref() == Some(&senders) {
            return;
        }
        if senders.is_empty() {
            tracing::info!(port = %port.name, "no other application can send to the Katana");
        } else {
            tracing::warn!(
                port = %port.name,
                applications = ?senders,
                "other applications can send to the Katana, their changes are not tracked"
            );
        }
        self.other_senders = Some(senders.clone());
        sink(Event::OtherSenders(senders));
    }

    fn disconnect(&mut self, sink: &mut dyn FnMut(Event)) {
        let Some(session) = self.session.take() else {
            return;
        };
        let port = session.device().port.clone();
        drop(session);
        self.lost = true;
        self.probed.clear();
        tracing::info!(%port, "Katana disconnected");
        sink(Event::Disconnected { port });
    }

    fn connect_new(&mut self, ports: &[PortInfo], sink: &mut dyn FnMut(Event)) {
        let candidates = katana_candidates(ports);
        self.probed
            .retain(|name, _| candidates.iter().any(|port| &port.name == name));
        for port in candidates {
            let attempts = self.probed.entry(port.name.clone()).or_insert(0);
            if *attempts >= self.timings.connect_attempts {
                continue;
            }
            *attempts += 1;
            tracing::info!(port = %port.name, attempt = *attempts, "new MIDI port, probing for a Katana");
            match self.probe(&port) {
                Ok(report) => {
                    self.lost = false;
                    self.probed.clear();
                    let packets = self
                        .session
                        .as_mut()
                        .map_or_else(Vec::new, Session::take_unsolicited);
                    for packet in packets {
                        sink(Event::Unsolicited(packet));
                    }
                    tracing::info!(port = %port.name, "Katana connected");
                    sink(Event::Reconnected(report));
                    self.report_other_senders(sink);
                    return;
                }
                Err(error) => {
                    self.session = None;
                    tracing::warn!(port = %port.name, error = &error as &dyn std::error::Error, "probe failed");
                }
            }
        }
    }

    pub fn with_timings(mut self, timings: Timings) -> Self {
        self.timings = timings;
        self
    }

    pub fn handle(&mut self, command: Command, sink: &mut dyn FnMut(Event)) {
        let follow = !matches!(
            command,
            Command::Detect
                | Command::SwitchChannel(_)
                | Command::ReloadChannel(_)
                | Command::ClearTemp { .. }
        );
        let detect = matches!(command, Command::Detect);
        if detect {
            self.lost = false;
            self.probed.clear();
        }
        let result = self.run(command, sink);
        if detect {
            self.auto_connect = true;
        }
        let gone = result.as_ref().is_err_and(EngineError::is_disconnect);
        let left = result.as_ref().is_err_and(EngineError::is_channel_left);
        let packets = self
            .session
            .as_mut()
            .map_or_else(Vec::new, Session::take_unsolicited);
        let deferred = if left {
            self.forward_unsolicited(packets, sink);
            Vec::new()
        } else if follow {
            packets
        } else {
            for packet in packets {
                sink(Event::Unsolicited(packet));
            }
            Vec::new()
        };
        match result {
            Ok(event) => sink(event),
            Err(error) => {
                tracing::error!(error = &error as &dyn std::error::Error, "command failed");
                sink(Event::Failed(error));
            }
        }
        if gone {
            self.disconnect(sink);
            return;
        }
        self.forward_unsolicited(deferred, sink);
        if self.other_senders.is_none() {
            self.report_other_senders(sink);
        }
    }

    pub fn poll(&mut self, window: Duration, sink: &mut dyn FnMut(Event)) {
        if let Some(session) = self.session.as_mut() {
            match session.drain(window) {
                Err(error) if error.is_disconnect() => {
                    self.disconnect(sink);
                    return;
                }
                Err(error) => {
                    tracing::debug!(error = &error as &dyn std::error::Error, "idle poll failed");
                }
                Ok(()) => {}
            }
            let packets = session.take_unsolicited();
            self.forward_unsolicited(packets, sink);
        }
        let due = self
            .next_port_check
            .is_none_or(|next| self.clock.now() >= next);
        if due && (self.session.is_some() || self.auto_connect) {
            self.ports_changed(sink);
        }
    }

    fn forward_unsolicited(&mut self, packets: Vec<Dt1>, sink: &mut dyn FnMut(Event)) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let switched = session.follow_amp_switch(&packets);
        let later = session.take_unsolicited();
        for packet in packets {
            sink(Event::Unsolicited(packet));
        }
        if switched.as_ref().is_err_and(EngineError::is_channel_left) {
            self.forward_unsolicited(later, sink);
            return;
        }
        for packet in later {
            sink(Event::Unsolicited(packet));
        }
        match switched {
            Ok(Some(switch)) => sink(Event::AmpSwitched(switch)),
            Ok(None) => {}
            Err(error) => tracing::warn!(
                error = &error as &dyn std::error::Error,
                "could not follow the amp's channel change"
            ),
        }
    }

    fn run(&mut self, command: Command, sink: &mut dyn FnMut(Event)) -> Result<Event, EngineError> {
        match command {
            Command::Detect => {
                self.session = None;
                self.detect().map(Event::Detected)
            }
            Command::ReadTemp => {
                let session = self.session()?;
                session.read_temp(session.channel()).map(Event::TempRead)
            }
            Command::WriteTemp { image, channel } => self
                .session()?
                .write_verified(&image, None, channel, sink)
                .map(Event::WriteVerified),
            Command::WriteParams { writes, channel } => self
                .write_params(&writes, channel, sink)
                .map(Event::WriteVerified),
            Command::WriteChain { pattern, channel } => self
                .write_chain(pattern, channel, sink)
                .map(Event::ChainWritten),
            Command::TapTempo(tap) => self.session()?.tap_tempo(tap).map(|()| Event::TempoTapped),
            Command::ReadSettings => self.session()?.read_settings().map(Event::SettingsRead),
            Command::WriteSettings(writes) => self
                .session()?
                .write_settings(&writes, sink)
                .map(Event::SettingsWritten),
            Command::ClearTemp { channel } => self.clear_temp(channel, sink),
            Command::SwitchChannel(channel) => self
                .switch_channel(channel, sink)
                .map(Event::ChannelSwitched),
            Command::ReloadChannel(channel) => self
                .reload_channel(channel, sink)
                .map(Event::ChannelSwitched),
            Command::BackupTemp { key, channel } => self.backup_temp(key, channel),
            Command::ReadFullBackup => self.read_full_backup(sink).map(Event::FullBackupRead),
            Command::RestoreBackup { key, channel } => self.restore_backup(key, channel, sink),
            Command::ReadStored(channel) => self.read_stored_sound(channel, sink),
            Command::ReadStoredName(channel) => self.read_stored_name(channel),
            Command::BackupChannel { channel, stamp } => self.backup_channel(channel, &stamp, sink),
            Command::StoreToChannel {
                channel,
                name,
                backup,
                confirmed,
            } => self.store_to_channel(channel, &name, backup, &confirmed, sink),
            Command::CheckChannel(pending) => self.check_channel(pending, sink),
            Command::RestoreChannel {
                channel,
                backup,
                stamp,
            } => self.restore_channel(channel, backup, &stamp, sink),
            Command::SavePreset {
                name,
                note,
                replace,
            } => self.save_preset(name, note, replace),
            Command::SaveImportedPreset {
                name,
                image,
                note,
                replace,
            } => self.save_imported_preset(name, image, note, replace),
            Command::SaveImportedPresets(presets) => self.save_imported_presets(presets),
            Command::ExportLiveset { keys, name } => self.export_liveset(&keys, &name),
            Command::ApplyPreset { key, channel } => self.apply_preset(key, channel, sink),
            Command::EditPreset(edit) => self.edit_preset(edit),
            Command::DeletePreset { key } => {
                validate_key(&key)?;
                self.presets.delete(&key)?;
                Ok(Event::PresetDeleted { key })
            }
            Command::ListPresets => self.list_presets().map(Event::Presets),
            Command::FindOutdatedPresets => self.outdated_presets().map(Event::OutdatedPresets),
            Command::MigratePresets => self.migrate_presets(),
            Command::ListBackups => Ok(Event::Backups(self.backups.list()?)),
            Command::Shutdown => {
                self.release_amp();
                self.watch = None;
                Ok(Event::ShutDown)
            }
        }
    }

    fn release_amp(&mut self) {
        let Some(mut session) = self.session.take() else {
            return;
        };
        match session.leave_editor_mode() {
            Ok(true) => {
                tracing::info!(port = %session.device().port, "editor mode off sent");
                self.clock.sleep(EDITOR_OFF_GRACE);
            }
            Ok(false) => {}
            Err(error) => tracing::warn!(
                error = &error as &dyn std::error::Error,
                "could not turn editor mode off"
            ),
        }
    }

    fn detect(&mut self) -> Result<DetectReport, EngineError> {
        let ports = self.backend.ports()?;
        let named = katana_candidates(&ports);
        let candidates = if named.is_empty() { ports } else { named };
        let mut last = None;
        for port in candidates {
            tracing::info!(port = %port.name, "probing");
            match self.probe(&port) {
                Ok(report) => return Ok(report),
                Err(error) if error.is_disconnect() => return Err(error),
                Err(error) => {
                    self.session = None;
                    tracing::warn!(port = %port.name, error = &error as &dyn std::error::Error, "probe failed");
                    last = Some(Box::new(error));
                }
            }
        }
        Err(EngineError::NotFound { last })
    }

    fn probe(&mut self, port: &PortInfo) -> Result<DetectReport, EngineError> {
        self.other_senders = None;
        let transport = self.backend.open(port)?;
        let session = Session::identify(transport, Arc::clone(&self.clock), self.timings)?;
        let session = self.session.insert(session);
        let device = session.device().clone();
        if !device.is_supported() {
            return Ok(DetectReport {
                device,
                current_channel: None,
                program_change_map: None,
            });
        }
        let current_channel = Some(session.read_current_channel()?);
        let program_change_map = Some(session.read_program_change_map()?);
        session.enter_editor_mode()?;
        Ok(DetectReport {
            device,
            current_channel,
            program_change_map,
        })
    }

    fn connected_profile(&self) -> Result<&'static DeviceProfile, EngineError> {
        self.session
            .as_ref()
            .ok_or(EngineError::Disconnected)?
            .profile()
    }

    fn session(&mut self) -> Result<&mut Session, EngineError> {
        if self.session.is_none() && self.lost {
            return Err(EngineError::Disconnected);
        }
        if self.session.is_none() {
            self.detect()?;
        }
        let session = self
            .session
            .as_mut()
            .ok_or(EngineError::NotFound { last: None })?;
        session.profile()?;
        Ok(session)
    }

    fn write_params(
        &mut self,
        writes: &[ParamWrite],
        channel: Option<Channel>,
        sink: &mut dyn FnMut(Event),
    ) -> Result<WriteOutcome, EngineError> {
        let table = ampghost_params::table()?;
        let session = self.session()?;
        let links = session.profile()?.verify_rules.linked_types;
        let current = session.read_temp(channel)?;
        let target = apply_param_writes(table, &current, writes, links)?;
        for write in writes {
            let offset = table.get(&write.id)?.patch_offset()?;
            tracing::info!(id = %write.id, value = write.value, %offset, "param");
        }
        let changed: Vec<PatchOffset> = target.differing_offsets(&current);
        if changed.is_empty() {
            return Ok(WriteOutcome {
                attempts: 0,
                packets: 0,
                report: ampghost_protocol::VerifyReport::default(),
                image: current,
            });
        }
        let offsets = ampghost_params::whole_value_offsets(&changed)?;
        session.write_verified(&target, Some(&offsets), channel, sink)
    }

    fn write_chain(
        &mut self,
        pattern: u8,
        channel: Option<Channel>,
        sink: &mut dyn FnMut(Event),
    ) -> Result<ChainOutcome, EngineError> {
        let session = self.session()?;
        let profile = session.profile()?;
        let chain_start = profile.write_order.effect_chain.start().linear();
        let current = session.read_temp(channel)?;
        let target = profile.with_chain_pattern(&current, pattern)?;
        let previous = profile.playing_pattern(&current);
        if previous == Some(pattern) {
            return Ok(ChainOutcome {
                previous,
                requested: pattern,
                actual: previous,
                order: profile
                    .chain_order(&current)
                    .ok_or(ProtocolError::OutsideLayout(chain_start))?,
                packets: 0,
                report: ampghost_protocol::VerifyReport::default(),
                image: current,
            });
        }
        tracing::info!(from = ?previous, to = pattern, "writing chain pattern");
        let (packets, image) = session.write_chain(&current, pattern, channel, sink)?;
        let actual = profile.playing_pattern(&image);
        let order = profile
            .chain_order(&image)
            .ok_or(ProtocolError::OutsideLayout(chain_start))?;
        let report = verify(&target, &image, &profile.verify_rules);
        if actual == Some(pattern) {
            tracing::info!(packets, order = %hex(&order), "chain pattern verified");
        } else {
            tracing::warn!(
                requested = pattern,
                ?actual,
                order = %hex(&order),
                "amp did not keep the chain pattern"
            );
        }
        if !report.is_ok() {
            let differing = report
                .mismatches
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>();
            tracing::warn!(bytes = differing.len(), differing = %differing.join(", "), "amp changed other bytes after the chain write");
        }
        Ok(ChainOutcome {
            previous,
            requested: pattern,
            actual,
            order,
            packets,
            report,
            image,
        })
    }

    fn preset_text(&self, key: &str) -> Result<String, EngineError> {
        String::from_utf8(self.presets.read(key)?).map_err(|_| EngineError::PresetEncoding)
    }

    fn list_presets(&self) -> Result<Vec<PresetEntry>, EngineError> {
        let mut entries = Vec::new();
        for key in self.presets.list()? {
            let summary = self
                .preset_text(&key)
                .and_then(|text| Ok(read_preset_summary(&text)?));
            match summary {
                Ok(summary) => entries.push(PresetEntry {
                    key,
                    name: summary.name,
                    model: summary.model,
                    created: summary.created,
                    note: summary.note,
                }),
                Err(error) => tracing::warn!(
                    %key,
                    error = &error as &dyn std::error::Error,
                    "preset file left out"
                ),
            }
        }
        entries.sort_by_key(|entry| entry.name.to_lowercase());
        Ok(entries)
    }

    fn outdated_presets(&self) -> Result<Vec<OutdatedPreset>, EngineError> {
        let mut outdated = Vec::new();
        for key in self.presets.list()? {
            let version = self
                .preset_text(&key)
                .and_then(|text| Ok(preset_version(&text)?));
            match version {
                Ok(PRESET_VERSION) => {}
                Ok(version) => outdated.push(OutdatedPreset { key, version }),
                Err(error) => tracing::debug!(
                    %key,
                    error = &error as &dyn std::error::Error,
                    "not a preset file"
                ),
            }
        }
        Ok(outdated)
    }

    fn migrate_presets(&mut self) -> Result<Event, EngineError> {
        let mut migrated = Vec::new();
        let mut failed = Vec::new();
        for OutdatedPreset { key, version } in self.outdated_presets()? {
            match self.migrate_preset_file(&key) {
                Ok(()) => {
                    tracing::info!(%key, from = version, to = PRESET_VERSION, "preset migrated");
                    migrated.push(key);
                }
                Err(error) => {
                    tracing::warn!(
                        %key,
                        version,
                        error = &error as &dyn std::error::Error,
                        "preset not migrated"
                    );
                    failed.push(key);
                }
            }
        }
        Ok(Event::PresetsMigrated { migrated, failed })
    }

    fn migrate_preset_file(&mut self, key: &str) -> Result<(), EngineError> {
        let migrated = migrate_preset(&self.preset_text(key)?)?;
        self.presets.write(key, migrated.as_bytes())?;
        Ok(())
    }

    fn backup_temp(&mut self, key: String, channel: Option<Channel>) -> Result<Event, EngineError> {
        validate_key(&key)?;
        let session = self.session()?;
        let profile = session.profile()?;
        let image = session.read_temp(channel)?;
        let bytes = encode_syx(&image, profile.format)?;
        self.backups.write(&key, &bytes)?;
        Ok(Event::BackupSaved { key, image })
    }

    fn clear_temp(
        &mut self,
        channel: Option<Channel>,
        sink: &mut dyn FnMut(Event),
    ) -> Result<Event, EngineError> {
        let stamp: String = self
            .clock
            .timestamp()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let key = format!("auto-before-clear-{stamp}.syx");
        validate_key(&key)?;
        sink(Event::Progress(Stage::BackingUpTemp));
        let session = self.session()?;
        let profile = session.profile()?;
        let current = session.known_temp().ok_or(EngineError::TempUnknown)?;
        let bytes = encode_syx(&current, profile.format)?;
        self.backups.write(&key, &bytes)?;
        tracing::info!(%key, "temp backed up before clearing");
        let image = self.session()?.clear_temp(channel, sink)?;
        Ok(Event::TempCleared { key, image })
    }

    fn switch_channel(
        &mut self,
        channel: Channel,
        sink: &mut dyn FnMut(Event),
    ) -> Result<SwitchOutcome, EngineError> {
        let session = self.session()?;
        let profile = session.profile()?;
        if !profile.has_channel(channel) {
            return Err(EngineError::ChannelUnavailable(channel));
        }
        let current = session.read_current_channel()?;
        tracing::info!(%current, %channel, "channel before switch");
        if current != channel {
            return session.switch_channel(channel, sink);
        }
        self.load_stored(channel, sink)
    }

    fn reload_channel(
        &mut self,
        channel: Channel,
        sink: &mut dyn FnMut(Event),
    ) -> Result<SwitchOutcome, EngineError> {
        self.session()?
            .listen_for_switch(channel)
            .and_then(|()| self.load_stored(channel, sink))
            .map_err(EngineError::into_overwritten)
    }

    fn load_stored(
        &mut self,
        channel: Channel,
        sink: &mut dyn FnMut(Event),
    ) -> Result<SwitchOutcome, EngineError> {
        let profile = self.session()?.profile()?;
        sink(Event::Progress(Stage::Reloading { channel }));
        if let Some(row) = profile.reload_row(channel) {
            match self.reload_stored(channel, row, sink) {
                Ok(outcome) => return Ok(outcome),
                Err(error) if error.is_disconnect() || error.is_channel_left() => {
                    return Err(error);
                }
                Err(error) => {
                    tracing::warn!(%channel, row, error = &error as &dyn std::error::Error, "stored reload failed, bouncing");
                }
            }
        }
        self.session()?.bounce_channel(channel, sink)
    }

    fn reload_stored(
        &mut self,
        channel: Channel,
        row: u8,
        sink: &mut dyn FnMut(Event),
    ) -> Result<SwitchOutcome, EngineError> {
        let stamp: String = self
            .clock
            .timestamp()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let key = format!("auto-before-reload-{stamp}.syx");
        validate_key(&key)?;
        let mut image =
            self.read_stored(row, false, sink, &mut |done, total| Stage::ReadingStored {
                channel,
                done,
                total,
            })?;
        tracing::info!(%channel, row, name = %image.name(), "stored patch read");
        sink(Event::Progress(Stage::ReadingTemp));
        let session = self.session()?;
        let profile = session.profile()?;
        let previous = session.read_temp(Some(channel))?;
        keep_status(profile, &previous, &mut image)?;
        let bytes = encode_syx(&previous, profile.format)?;
        self.backups.write(&key, &bytes)?;
        tracing::info!(%key, "temp backed up before reload");
        let session = self.session()?;
        let program = session.read_program_change_map()?.program(channel);
        let written = session.write_verified(&image, None, Some(channel), sink)?;
        Ok(SwitchOutcome {
            channel,
            program,
            attempts: 1,
            reloaded: true,
            temp: written.image,
        })
    }

    fn read_stored(
        &mut self,
        row: u8,
        cancellable: bool,
        sink: &mut dyn FnMut(Event),
        stage: &mut dyn FnMut(usize, usize) -> Stage,
    ) -> Result<PatchImage, EngineError> {
        let cancel = Arc::clone(&self.cancel);
        let session = self.session()?;
        let profile = session.profile()?;
        let layout = &profile.backup;
        let base = layout.stored_patch_base(row)?;
        let mut requests = Vec::new();
        for block in profile.format.patch_blocks {
            let chunks = layout.chunk_requests(block.offset.address(base)?, block.size)?;
            requests.push((block, chunks));
        }
        let total = requests.iter().map(|(_, chunks)| chunks.len()).sum();
        let mut done = 0;
        let mut blocks = Vec::new();
        for (block, chunks) in requests {
            let mut data = Vec::new();
            for request in chunks {
                if cancellable && cancel.load(Ordering::SeqCst) {
                    return Err(EngineError::Cancelled);
                }
                sink(Event::Progress(stage(done, total)));
                data.extend(session.read_exact(request)?);
                done += 1;
            }
            blocks.push(NamedBlock {
                name: block.name.to_owned(),
                data,
            });
        }
        sink(Event::Progress(stage(done, total)));
        let (image, report) = blocks_to_image(&blocks, profile.format)?;
        tracing::debug!(row, ?report, "stored row read");
        Ok(image)
    }

    fn read_stored_sound(
        &mut self,
        channel: Channel,
        sink: &mut dyn FnMut(Event),
    ) -> Result<Event, EngineError> {
        let session = self.session()?;
        let row = session.profile()?.store_target(channel)?;
        if session.known_temp().is_none() {
            session.read_temp(None)?;
        }
        let mut stored =
            self.read_stored(row, false, sink, &mut |done, total| Stage::ReadingStored {
                channel,
                done,
                total,
            })?;
        let session = self.session()?;
        let profile = session.profile()?;
        let temp = session.known_temp().ok_or(EngineError::TempUnknown)?;
        keep_status(profile, &temp, &mut stored)?;
        let report = verify(&temp, &stored, &profile.store_compare);
        let differing = report
            .mismatches
            .iter()
            .take(16)
            .map(|byte| {
                format!(
                    "{}: plays {:02X}, stored {:02X}",
                    byte.offset, byte.expected, byte.actual
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        tracing::info!(
            %channel,
            row,
            name = %stored.name(),
            bytes = report.mismatches.len(),
            %differing,
            "stored sound compared with the one playing"
        );
        let image = if report.is_ok() { temp } else { stored };
        Ok(Event::StoredRead { channel, image })
    }

    fn read_stored_name(&mut self, channel: Channel) -> Result<Event, EngineError> {
        let session = self.session()?;
        let profile = session.profile()?;
        let request = profile.stored_name_request(channel)?;
        let bytes = session.read_exact(request)?;
        let mut image = PatchImage::from_data(
            &profile.format.patch_layout,
            vec![0; profile.format.patch_layout.data_len()],
        )?;
        for (offset, byte) in PATCH_NAME.offsets().zip(bytes) {
            image.set(offset, byte)?;
        }
        let name = image.name();
        tracing::info!(%channel, %name, "stored name read");
        Ok(Event::StoredName { channel, name })
    }

    fn backup_channel(
        &mut self,
        channel: Channel,
        stamp: &str,
        sink: &mut dyn FnMut(Event),
    ) -> Result<Event, EngineError> {
        self.cancel.store(false, Ordering::SeqCst);
        let row = self.session()?.profile()?.store_target(channel)?;
        let stamp: String = stamp
            .chars()
            .filter(|character| character.is_ascii_alphanumeric() || *character == '-')
            .collect();
        let prefix = channel_backup_prefix(channel);
        let existing = self.backups.list()?;
        let mut key = format!("{prefix}{stamp}.syx");
        let mut suffix = 1;
        while existing.contains(&key) {
            suffix += 1;
            key = format!("{prefix}{stamp}-{suffix}.syx");
        }
        validate_key(&key)?;
        let session = self.session()?;
        if session.known_temp().is_none() {
            session.read_temp(None)?;
        }
        let image = self.read_stored(row, true, sink, &mut |done, total| {
            Stage::BackingUpChannel {
                channel,
                done,
                total,
            }
        })?;
        if self.cancel.load(Ordering::SeqCst) {
            return Err(EngineError::Cancelled);
        }
        let profile = self.session()?.profile()?;
        let bytes = encode_syx(&image, profile.format)?;
        if self.backups.list()?.contains(&key) {
            return Err(StoreError::AlreadyExists(key).into());
        }
        self.backups.write(&key, &bytes)?;
        let name = image.name();
        tracing::info!(%channel, row, %key, %name, "channel backed up before saving");
        Ok(Event::ChannelBackedUp { channel, key, name })
    }

    fn store_to_channel(
        &mut self,
        channel: Channel,
        name: &str,
        backup: String,
        confirmed: &PatchImage,
        sink: &mut dyn FnMut(Event),
    ) -> Result<Event, EngineError> {
        self.session()?.profile()?.store_target(channel)?;
        if !backup.starts_with(&channel_backup_prefix(channel)) {
            return Err(EngineError::BackupMismatch(backup));
        }
        let previous = self.load_backup(&backup)?;
        self.confirmed_temp(channel, confirmed)?;
        let cancel = Arc::clone(&self.cancel);
        self.session()?
            .wait_for_store(channel, &|| cancel.load(Ordering::SeqCst), sink)?;
        let mut intended = self.confirmed_temp(channel, confirmed)?;
        let from = intended.name();
        intended.set_name(name)?;
        tracing::info!(%from, to = %intended.name(), "patch name sent with the store");
        let offsets = PATCH_NAME.offsets().collect::<Vec<_>>();
        let writes = self
            .session()?
            .profile()?
            .partial_write_plan(&intended, &offsets)?;
        let pending = PendingStore {
            channel,
            backup,
            intended,
        };
        let report = self.store_and_check(pending, &previous, &writes, sink)?;
        Ok(Event::ChannelStored(report))
    }

    fn confirmed_temp(
        &mut self,
        channel: Channel,
        confirmed: &PatchImage,
    ) -> Result<PatchImage, EngineError> {
        let session = self.session()?;
        let profile = session.profile()?;
        let temp = session.known_temp().ok_or(EngineError::TempUnknown)?;
        let changed = verify(confirmed, &temp, &profile.store_compare).mismatch_offsets();
        if !changed.is_empty() {
            let differing = changed
                .iter()
                .take(16)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            tracing::warn!(%channel, bytes = changed.len(), %differing, "sound on the amp differs from the confirmed one, nothing sent");
            return Err(EngineError::SoundChanged);
        }
        Ok(temp)
    }

    fn restore_channel(
        &mut self,
        channel: Channel,
        backup: String,
        stamp: &str,
        sink: &mut dyn FnMut(Event),
    ) -> Result<Event, EngineError> {
        self.session()?.profile()?.store_target(channel)?;
        if !backup.starts_with(&channel_backup_prefix(channel)) {
            return Err(EngineError::BackupMismatch(backup));
        }
        let mut image = self.load_backup(&backup)?;
        let stamp: String = stamp
            .chars()
            .filter(|character| character.is_ascii_alphanumeric() || *character == '-')
            .collect();
        let key = format!("auto-before-restore-{stamp}.syx");
        validate_key(&key)?;
        sink(Event::Progress(Stage::BackingUpTemp));
        let session = self.session()?;
        session.wait_for_store(channel, &|| false, sink)?;
        let profile = session.profile()?;
        let current = session.known_temp().ok_or(EngineError::TempUnknown)?;
        keep_status(profile, &current, &mut image)?;
        let bytes = encode_syx(&current, profile.format)?;
        if self.backups.list()?.contains(&key) {
            return Err(StoreError::AlreadyExists(key).into());
        }
        self.backups.write(&key, &bytes)?;
        tracing::info!(%key, "temp backed up before restoring a channel");
        let previous = image.clone();
        for change in ampghost_params::conform_to_official(&mut image)? {
            tracing::info!(
                offset = %change.offset,
                from = change.from,
                to = change.to,
                "normalised a fixed parameter to the official value"
            );
        }
        let writes = self.session()?.profile()?.full_write_plan(&image)?;
        let pending = PendingStore {
            channel,
            backup,
            intended: image,
        };
        let report = self.store_and_check(pending, &previous, &writes, sink)?;
        Ok(Event::ChannelRestored(report))
    }

    fn store_and_check(
        &mut self,
        pending: PendingStore,
        previous: &PatchImage,
        writes: &[Dt1],
        sink: &mut dyn FnMut(Event),
    ) -> Result<StoreReport, EngineError> {
        let channel = pending.channel;
        sink(Event::StoreStarted(pending.clone()));
        let echoed = self.session()?.store_to_channel(channel, writes, sink)?;
        let check = self.check_stored(&pending, previous, sink)?;
        tracing::info!(%channel, echoed, ?check, "channel store finished");
        Ok(StoreReport { pending, check })
    }

    fn check_channel(
        &mut self,
        pending: PendingStore,
        sink: &mut dyn FnMut(Event),
    ) -> Result<Event, EngineError> {
        self.session()?.profile()?.store_target(pending.channel)?;
        let previous = self.load_backup(&pending.backup)?;
        let check = self.check_stored(&pending, &previous, sink)?;
        tracing::info!(channel = %pending.channel, ?check, "channel checked");
        Ok(Event::ChannelChecked(StoreReport { pending, check }))
    }

    fn check_stored(
        &mut self,
        pending: &PendingStore,
        previous: &PatchImage,
        sink: &mut dyn FnMut(Event),
    ) -> Result<StoredCheck, EngineError> {
        let channel = pending.channel;
        let profile = self.session()?.profile()?;
        let row = profile.store_target(channel)?;
        let stored = match self.read_stored(row, false, sink, &mut |done, total| {
            Stage::CheckingChannel {
                channel,
                done,
                total,
            }
        }) {
            Ok(stored) => stored,
            Err(error) if error.is_disconnect() => return Err(error),
            Err(error) => {
                tracing::warn!(%channel, error = &error as &dyn std::error::Error, "reading the channel back failed");
                return Ok(StoredCheck::Unreadable(error.to_string()));
            }
        };
        let against_new = verify(&pending.intended, &stored, &profile.store_compare);
        if against_new.is_ok() {
            return Ok(StoredCheck::Saved);
        }
        let differing = against_new
            .mismatches
            .iter()
            .take(16)
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        tracing::warn!(%channel, bytes = against_new.mismatches.len(), %differing, "channel differs from the saved sound");
        if verify(previous, &stored, &profile.store_compare).is_ok() {
            return Ok(StoredCheck::Unchanged);
        }
        let any_order = VerifyRules {
            amp_derived: profile.verify_rules.amp_derived,
            ..profile.store_compare
        };
        let order_of_the_amp = self
            .session()?
            .known_temp()
            .and_then(|temp| profile.chain_order(&temp));
        if verify(&pending.intended, &stored, &any_order).is_ok()
            && order_of_the_amp == profile.chain_order(&stored)
        {
            tracing::warn!(%channel, "the amp stored its own order of the blocks");
            return Ok(StoredCheck::Saved);
        }
        Ok(StoredCheck::Unclear {
            bytes: against_new.mismatches.len(),
        })
    }

    fn read_full_backup(&mut self, sink: &mut dyn FnMut(Event)) -> Result<FullBackup, EngineError> {
        let session = self.session()?;
        let profile = session.profile()?;
        let layout = profile.backup;
        let mut regions = Vec::new();
        for block in profile.format.system_blocks {
            regions.push((None, block.name, block.address, block.size));
        }
        for row in 0..layout.stored_patch_slots {
            if !layout.stored_patch_rows.contains(&row) {
                continue;
            }
            let base = layout.stored_patch_base(row)?;
            for block in profile.format.patch_blocks {
                regions.push((
                    Some(row),
                    block.name,
                    block.offset.address(base)?,
                    block.size,
                ));
            }
        }
        let mut requests = Vec::new();
        for &(_, _, address, size) in &regions {
            requests.push(layout.chunk_requests(address, size)?);
        }
        let total = requests.iter().map(Vec::len).sum();
        let mut done = 0;
        let mut system = Vec::new();
        let mut rows: Vec<Option<Vec<NamedBlock>>> =
            vec![None; usize::from(layout.stored_patch_slots)];
        for (&(row, name, _, _), chunks) in regions.iter().zip(requests) {
            let mut data = Vec::new();
            for request in chunks {
                sink(Event::Progress(Stage::ReadingBackup { done, total }));
                data.extend(session.read_exact(request)?);
                done += 1;
            }
            let block = NamedBlock {
                name: name.to_owned(),
                data,
            };
            match row.and_then(|row| rows.get_mut(usize::from(row))) {
                Some(slot) => slot.get_or_insert_with(Vec::new).push(block),
                None => system.push(block),
            }
        }
        sink(Event::Progress(Stage::ReadingBackup { done, total }));
        Ok(FullBackup {
            model: Some(profile.backup_model.to_owned()),
            system,
            user_patches: rows,
        })
    }

    fn load_backup(&mut self, key: &str) -> Result<PatchImage, EngineError> {
        validate_key(key)?;
        let bytes = self.backups.read(key)?;
        let profile = self.session()?.profile()?;
        Ok(decode_syx(&bytes, profile.format)?)
    }

    fn restore_backup(
        &mut self,
        key: String,
        channel: Option<Channel>,
        sink: &mut dyn FnMut(Event),
    ) -> Result<Event, EngineError> {
        let image = self.load_backup(&key)?;
        let outcome = self
            .session()?
            .write_verified(&image, None, channel, sink)?;
        Ok(Event::Restored { key, outcome })
    }

    fn save_preset(
        &mut self,
        name: String,
        note: Option<String>,
        replace: Option<String>,
    ) -> Result<Event, EngineError> {
        let (key, note) = self.preset_target(&name, note, replace)?;
        let timestamp = self.clock.timestamp();
        let session = self.session()?;
        let profile = session.profile()?;
        let mut image = session.read_temp(session.channel())?;
        ampghost_params::conform_to_official(&mut image)?;
        image.set_name(&name)?;
        let preset = Preset::new(profile.name, timestamp, image).with_note(note);
        let text = encode_preset(&preset, profile.format)?;
        self.presets.write(&key, text.as_bytes())?;
        Ok(Event::PresetSaved { key, name })
    }

    fn preset_target(
        &self,
        name: &str,
        note: Option<String>,
        replace: Option<String>,
    ) -> Result<(String, Option<String>), EngineError> {
        if let Some(key) = replace {
            validate_key(&key)?;
            if note.is_some() {
                return Ok((key, note));
            }
            let kept = read_preset_summary(&self.preset_text(&key)?)?.note;
            return Ok((key, kept));
        }
        let base = preset_key(name)?;
        let taken = self.presets.list()?;
        if !taken.contains(&base) {
            return Ok((base, note));
        }
        let stem = base.trim_end_matches(".json");
        let key = (2..=FREE_KEY_ATTEMPTS)
            .map(|number| format!("{stem}-{number}.json"))
            .find(|candidate| !taken.contains(candidate))
            .ok_or_else(|| StoreError::AlreadyExists(base.clone()))?;
        validate_key(&key)?;
        Ok((key, note))
    }

    fn save_imported_preset(
        &mut self,
        name: String,
        mut image: PatchImage,
        note: Option<String>,
        replace: Option<String>,
    ) -> Result<Event, EngineError> {
        let (key, note) = self.preset_target(&name, note, replace)?;
        let profile = self.connected_profile()?;
        ampghost_params::conform_to_official(&mut image)?;
        image.set_name(&name)?;
        let preset = Preset::new(profile.name, self.clock.timestamp(), image).with_note(note);
        let text = encode_preset(&preset, profile.format)?;
        self.presets.write(&key, text.as_bytes())?;
        Ok(Event::PresetSaved { key, name })
    }

    fn save_imported_presets(
        &mut self,
        presets: Vec<ImportedPreset>,
    ) -> Result<Event, EngineError> {
        let mut keys = Vec::new();
        for ImportedPreset {
            name,
            image,
            note,
            replace,
        } in presets
        {
            if let Event::PresetSaved { key, .. } =
                self.save_imported_preset(name, image, note, replace)?
            {
                keys.push(key);
            }
        }
        tracing::info!(saved = keys.len(), "imported presets saved");
        Ok(Event::PresetsSaved { keys })
    }

    fn export_liveset(&self, keys: &[String], name: &str) -> Result<Event, EngineError> {
        if keys.is_empty() {
            return Err(StoreError::NoPatches.into());
        }
        if keys.len() > TSL_MAX_PATCHES {
            return Err(StoreError::TooManyPatches(keys.len(), TSL_MAX_PATCHES).into());
        }
        let format = self.connected_profile()?.format;
        let mut patches = Vec::new();
        for key in keys {
            validate_key(key)?;
            let preset = decode_preset(&self.preset_text(key)?, format)?;
            patches.push(LiveSetPatch {
                memo: preset.note.unwrap_or_default(),
                blocks: image_to_blocks(&preset.image, format)?,
            });
        }
        let text = encode_tsl(name, &patches)?;
        Ok(Event::LivesetEncoded {
            text,
            patches: patches.len(),
        })
    }

    fn edit_preset(&mut self, edit: PresetEdit) -> Result<Event, EngineError> {
        let PresetEdit {
            key,
            name,
            note,
            replace_sound,
        } = edit;
        validate_key(&key)?;
        let text = self.preset_text(&key)?;
        let profile = self.connected_profile()?;
        let existing = decode_preset(&text, profile.format)?;
        let renamed = name.or_else(|| replace_sound.then(|| existing.name()));
        let (mut image, model) = if replace_sound {
            let session = self.session()?;
            let profile = session.profile()?;
            let mut image = session.read_temp(session.channel())?;
            ampghost_params::conform_to_official(&mut image)?;
            (image, profile.name.to_owned())
        } else {
            (existing.image, existing.model)
        };
        if let Some(renamed) = renamed.as_deref() {
            image.set_name(renamed)?;
        }
        let note = note.or(existing.note);
        let preset = Preset::new(model, existing.created, image).with_note(note);
        let text = encode_preset(&preset, profile.format)?;
        self.presets.write(&key, text.as_bytes())?;
        let name = preset.name();
        tracing::info!(%key, %name, noted = preset.note.is_some(), replace_sound, "preset edited");
        Ok(Event::PresetEdited {
            key,
            name,
            replaced: replace_sound,
        })
    }

    fn apply_preset(
        &mut self,
        key: String,
        channel: Option<Channel>,
        sink: &mut dyn FnMut(Event),
    ) -> Result<Event, EngineError> {
        validate_key(&key)?;
        let text = self.preset_text(&key)?;
        let session = self.session()?;
        let profile = session.profile()?;
        let preset = decode_preset(&text, profile.format)?;
        let other_model = PROFILES
            .iter()
            .any(|known| known.name == preset.model && known.name != profile.name);
        if other_model {
            tracing::warn!(model = %preset.model, "preset was saved for a different model");
        }
        let outcome = session.write_verified(&preset.image, None, channel, sink)?;
        Ok(Event::PresetApplied {
            key,
            name: preset.name(),
            outcome,
        })
    }
}

pub fn apply_param_writes(
    table: &ParamTable,
    current: &PatchImage,
    writes: &[ParamWrite],
    links: &[LinkedType],
) -> Result<PatchImage, EngineError> {
    let mut target = current.clone();
    for write in writes {
        let param = table.get(&write.id)?;
        if param.is_hidden() {
            return Err(ParamsError::Hidden(write.id.clone()).into());
        }
        let offset = param.patch_offset()?;
        for (distance, byte) in (0_u32..).zip(param.encode(write.value)?) {
            target.set(offset.plus(distance), byte)?;
        }
    }
    link_variant_types(current, &mut target, links)?;
    Ok(target)
}

fn link_variant_types(
    current: &PatchImage,
    target: &mut PatchImage,
    links: &[LinkedType],
) -> Result<(), EngineError> {
    for link in links {
        let Some(variant_at) = link.active_variant(target) else {
            continue;
        };
        if current.get(link.select_at) != target.get(link.select_at) {
            if let Some(value) = target.get(variant_at) {
                target.set(link.type_at, value)?;
                tracing::info!(
                    block = link.block,
                    value,
                    "variant selected, block type follows"
                );
            }
        } else if current.get(link.type_at) != target.get(link.type_at)
            && let Some(value) = target.get(link.type_at)
        {
            target.set(variant_at, value)?;
            tracing::info!(block = link.block, value, %variant_at, "block type stored in active variant");
        }
    }
    Ok(())
}

fn channel_backup_prefix(channel: Channel) -> String {
    format!("channel-{}-before-save-", channel.label())
}

const FREE_KEY_ATTEMPTS: u32 = 999;

fn keep_status(
    profile: &DeviceProfile,
    temp: &PatchImage,
    image: &mut PatchImage,
) -> Result<(), EngineError> {
    let format = profile.format;
    if let Some(status) = format.patch_block(format.status_block) {
        for offset in status.span().offsets() {
            if let Some(value) = temp.get(offset) {
                image.set(offset, value)?;
            }
        }
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

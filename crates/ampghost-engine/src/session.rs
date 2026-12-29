use std::sync::Arc;
use std::time::{Duration, Instant};

use ampghost_midi::MidiTransport;
use ampghost_protocol::{
    Address, Channel, DeviceProfile, Dt1, IDENTITY_REQUEST, Identity, Incoming, PatchAssembler,
    PatchImage, PatchOffset, ProgramChangeMap, ProtocolError, Rq1, TapTempo, VerifyReport,
    VerifyRules, parse_current_channel, profile_for, program_change, verify,
};

use crate::clock::Clock;
use crate::command::{AmpSwitch, DeviceInfo, Event, Stage, SwitchOutcome, WriteOutcome};
use crate::error::{EngineError, describe};
use crate::timings::Timings;

pub(crate) struct Session {
    transport: Box<dyn MidiTransport>,
    clock: Arc<dyn Clock>,
    timings: Timings,
    device: DeviceInfo,
    unsolicited: Vec<Dt1>,
    program_change_ready: Option<Instant>,
    temp_sent_by_amp: bool,
    editor_mode: bool,
    channel: Option<Channel>,
    channel_changes: u32,
    temp: Option<PatchImage>,
}

impl Session {
    pub(crate) fn identify(
        mut transport: Box<dyn MidiTransport>,
        clock: Arc<dyn Clock>,
        timings: Timings,
    ) -> Result<Self, EngineError> {
        let port = transport.port_name().to_owned();
        transport.send(&IDENTITY_REQUEST)?;
        let deadline = clock.now() + timings.identity_timeout;
        loop {
            let remaining = deadline.saturating_duration_since(clock.now());
            if remaining.is_zero() {
                return Err(EngineError::IdentityTimeout { port });
            }
            let Some(bytes) = transport.receive(remaining)? else {
                continue;
            };
            if let Ok(identity) = Identity::parse(&bytes) {
                let profile = profile_for(&identity);
                tracing::info!(%port, %identity, supported = profile.is_some(), "identity reply");
                return Ok(Self {
                    transport,
                    clock,
                    timings,
                    device: DeviceInfo {
                        port,
                        identity,
                        profile,
                    },
                    unsolicited: Vec::new(),
                    program_change_ready: None,
                    temp_sent_by_amp: false,
                    editor_mode: false,
                    channel: None,
                    channel_changes: 0,
                    temp: None,
                });
            }
        }
    }

    pub(crate) fn is_present(&self) -> bool {
        self.transport.is_present()
    }

    pub(crate) fn device(&self) -> &DeviceInfo {
        &self.device
    }

    pub(crate) fn profile(&self) -> Result<&'static DeviceProfile, EngineError> {
        self.device.profile.ok_or_else(|| EngineError::Unsupported {
            identity: self.device.identity.hex(),
        })
    }

    pub(crate) fn channel(&self) -> Option<Channel> {
        self.channel
    }

    pub(crate) fn listen_for_switch(&mut self, channel: Channel) -> Result<(), EngineError> {
        self.drain(self.timings.pre_request_drain)?;
        self.check_still_on(Some(channel))
    }

    fn visit(&self) -> (Option<Channel>, u32) {
        (self.channel, self.channel_changes)
    }

    fn check_same_visit(&self, (from, changes): (Option<Channel>, u32)) -> Result<(), EngineError> {
        match from.zip(self.channel) {
            Some((left, current)) if self.channel_changes != changes => {
                Err(EngineError::ChannelLeft { left, current })
            }
            _ => Ok(()),
        }
    }

    fn check_still_on(&self, channel: Option<Channel>) -> Result<(), EngineError> {
        match (channel, self.channel) {
            (Some(left), Some(current)) if left != current => {
                Err(EngineError::ChannelLeft { left, current })
            }
            _ => Ok(()),
        }
    }

    fn decode(&mut self, bytes: &[u8]) -> Result<Incoming, ProtocolError> {
        let Some(profile) = self.device.profile else {
            return Ok(Identity::parse(bytes)
                .map_or_else(|_| Incoming::Other(bytes.to_vec()), Incoming::Identity));
        };
        let message = profile.decode(bytes)?;
        if let Incoming::Dt1(packet) = &message
            && packet.address() == profile.current_channel
        {
            let announced = parse_current_channel(packet.data()).ok();
            if announced != self.channel {
                self.channel = announced;
                self.channel_changes = self.channel_changes.wrapping_add(1);
            }
        }
        Ok(message)
    }

    fn send_request(&mut self, request: Rq1) -> Result<(), EngineError> {
        let bytes = self.profile()?.encode_request(&request);
        self.transport.send(&bytes)?;
        Ok(())
    }

    pub(crate) fn take_unsolicited(&mut self) -> Vec<Dt1> {
        self.track_unsolicited();
        std::mem::take(&mut self.unsolicited)
    }

    fn track_unsolicited(&mut self) {
        let packets = self.unsolicited.clone();
        for packet in &packets {
            self.track_temp(packet);
        }
    }

    fn track_temp(&mut self, packet: &Dt1) {
        let Ok(profile) = self.profile() else {
            return;
        };
        let Some(start) = packet.address().distance_from(profile.format.temp_patch) else {
            return;
        };
        if let Some(image) = self.temp.as_mut() {
            for (position, &value) in (start..).zip(packet.data()) {
                let offset = PatchOffset::from_linear(position);
                if image.get(offset).is_some() {
                    image.set(offset, value).ok();
                }
            }
        }
    }

    pub(crate) fn known_temp(&mut self) -> Option<PatchImage> {
        self.track_unsolicited();
        self.temp.clone()
    }

    fn next_message(&mut self, deadline: Instant) -> Result<Option<Incoming>, EngineError> {
        let remaining = deadline.saturating_duration_since(self.clock.now());
        if remaining.is_zero() {
            return Ok(None);
        }
        let Some(bytes) = self.transport.receive(remaining)? else {
            return Ok(None);
        };
        match self.decode(&bytes) {
            Ok(message) => Ok(Some(message)),
            Err(error) => {
                tracing::warn!(
                    error = &error as &dyn std::error::Error,
                    "dropping invalid message"
                );
                Ok(Some(Incoming::Other(Vec::new())))
            }
        }
    }

    pub(crate) fn drain(&mut self, duration: Duration) -> Result<(), EngineError> {
        let deadline = self.clock.now() + duration;
        while let Some(message) = self.next_message(deadline)? {
            if let Incoming::Dt1(packet) = message {
                tracing::debug!(%packet, "unsolicited");
                self.unsolicited.push(packet);
            }
        }
        Ok(())
    }

    fn request(&mut self, request: Rq1) -> Result<Vec<Dt1>, EngineError> {
        self.drain(self.timings.pre_request_drain)?;
        self.send_request(request)?;
        let start = request.address().linear();
        let end = request.end();
        let deadline = self.clock.now() + self.timings.read_timeout;
        let mut packets = Vec::new();
        loop {
            match self.next_message(deadline)? {
                None => {
                    return Err(EngineError::Timeout {
                        address: request.address(),
                        received: packets.len(),
                    });
                }
                Some(Incoming::Dt1(packet)) if packet.start() >= start && packet.end() <= end => {
                    let finished = packet.end() == end;
                    packets.push(packet);
                    if finished {
                        return Ok(packets);
                    }
                }
                Some(Incoming::Dt1(packet)) => self.unsolicited.push(packet),
                Some(_) => {}
            }
        }
    }

    fn read_bytes(&mut self, request: Rq1) -> Result<Vec<u8>, EngineError> {
        let packets = self.request(request)?;
        let start = request.address().linear();
        let len = usize::try_from(request.size().linear()).unwrap_or_default();
        let mut bytes = vec![None; len];
        for packet in &packets {
            let first = usize::try_from(packet.start() - start).unwrap_or_default();
            for (slot, &value) in bytes.iter_mut().skip(first).zip(packet.data()) {
                *slot = Some(value);
            }
        }
        bytes
            .into_iter()
            .collect::<Option<Vec<u8>>>()
            .ok_or(EngineError::Timeout {
                address: request.address(),
                received: packets.len(),
            })
    }

    pub(crate) fn read_exact(&mut self, request: Rq1) -> Result<Vec<u8>, EngineError> {
        self.drain(self.timings.backup_gap)?;
        tracing::debug!(address = %request.address(), size = request.size().linear(), "backup RQ1");
        self.send_request(request)?;
        let start = request.address().linear();
        let end = request.end();
        let expected = usize::try_from(request.size().linear()).unwrap_or_default();
        let deadline = self.clock.now() + self.timings.backup_timeout;
        loop {
            let remaining = deadline.saturating_duration_since(self.clock.now());
            if remaining.is_zero() {
                return Err(EngineError::Timeout {
                    address: request.address(),
                    received: 0,
                });
            }
            let Some(bytes) = self.transport.receive(remaining)? else {
                continue;
            };
            let packet = match self.decode(&bytes) {
                Ok(Incoming::Dt1(packet)) => packet,
                Ok(_) => continue,
                Err(error @ ProtocolError::Checksum { address, .. })
                    if address.linear() >= start && address.linear() < end =>
                {
                    return Err(error.into());
                }
                Err(error) => {
                    tracing::warn!(
                        error = &error as &dyn std::error::Error,
                        "dropping invalid message during backup"
                    );
                    continue;
                }
            };
            let overlaps = packet.start() < end && packet.end() > start;
            if packet.address() == request.address() && packet.data().len() == expected {
                return Ok(packet.data().to_vec());
            }
            if overlaps {
                return Err(EngineError::BackupReply {
                    requested: request.address(),
                    expected,
                    replied: packet.address(),
                    actual: packet.data().len(),
                });
            }
            self.unsolicited.push(packet);
        }
    }

    pub(crate) fn read_temp(
        &mut self,
        channel: Option<Channel>,
    ) -> Result<PatchImage, EngineError> {
        self.check_still_on(channel)?;
        let started = self.clock.now();
        let attempts = self.timings.read_attempts.max(1);
        let mut attempt = 1;
        let result = loop {
            match self.read_temp_once(channel) {
                Err(error) if attempt < attempts && read_can_retry(&error) => {
                    tracing::warn!(
                        error = &error as &dyn std::error::Error,
                        attempt,
                        "temp read incomplete, reading again"
                    );
                    attempt += 1;
                }
                other => break other,
            }
        };
        self.hold_off_program_change();
        let image = result?;
        self.check_still_on(channel)?;
        self.temp = Some(image.clone());
        tracing::debug!(
            attempt,
            millis = self.clock.now().duration_since(started).as_millis(),
            "temp read"
        );
        Ok(image)
    }

    fn read_temp_once(&mut self, channel: Option<Channel>) -> Result<PatchImage, EngineError> {
        let profile = self.profile()?;
        let request = profile.read_temp_request();
        self.drain(self.timings.pre_request_drain)?;
        self.check_still_on(channel)?;
        self.discard_superseded(request);
        self.send_request(request)?;
        let deadline = self.clock.now() + self.timings.read_timeout;
        let mut assembler =
            PatchAssembler::new(&profile.format.patch_layout, profile.format.temp_patch);
        let mut received = 0;
        loop {
            match self.next_message(deadline)? {
                None if received == 0 => {
                    return Err(EngineError::Timeout {
                        address: request.address(),
                        received,
                    });
                }
                None => return Ok(assembler.finish()?),
                Some(Incoming::Dt1(packet)) if assembler.add(&packet) => {
                    received += 1;
                    if assembler.is_complete() {
                        return Ok(assembler.finish()?);
                    }
                }
                Some(Incoming::Dt1(packet)) => self.unsolicited.push(packet),
                Some(_) => {}
            }
        }
    }

    fn discard_superseded(&mut self, request: Rq1) {
        let start = request.address().linear();
        let end = request.end();
        let before = self.unsolicited.len();
        self.unsolicited
            .retain(|packet| packet.end() <= start || packet.start() >= end);
        let discarded = before - self.unsolicited.len();
        if discarded > 0 {
            tracing::info!(
                discarded,
                "dropping temp packets superseded by a fresh read"
            );
        }
    }

    pub(crate) fn follow_amp_switch(
        &mut self,
        packets: &[Dt1],
    ) -> Result<Option<AmpSwitch>, EngineError> {
        let profile = self.profile()?;
        let Some(position) = packets
            .iter()
            .rposition(|packet| packet.address() == profile.current_channel)
        else {
            return Ok(None);
        };
        let channel = packets
            .get(position)
            .map(|packet| parse_current_channel(packet.data()))
            .transpose()?;
        tracing::info!(
            ?channel,
            "amp switched channel by itself, collecting its dump"
        );
        self.hold_off_program_change();
        let mut assembler =
            PatchAssembler::new(&profile.format.patch_layout, profile.format.temp_patch);
        for packet in packets.iter().skip(position + 1) {
            assembler.add(packet);
        }
        let (channel, assembler) = self.collect_switch_dump(channel, assembler)?;
        let Some(channel) = channel else {
            return Ok(None);
        };
        let missing = assembler.missing();
        if let Ok(temp) = assembler.finish() {
            tracing::info!(%channel, "temp taken from the amp's own dump");
            self.temp = Some(temp.clone());
            self.temp_sent_by_amp = true;
            return Ok(Some(AmpSwitch {
                channel,
                temp,
                from_dump: true,
            }));
        }
        tracing::info!(%channel, missing, "amp dump incomplete, reading temp after hold-off");
        self.wait_for_program_change(&mut |_| {})?;
        let temp = self.read_temp(Some(channel))?;
        Ok(Some(AmpSwitch {
            channel,
            temp,
            from_dump: false,
        }))
    }

    fn collect_switch_dump(
        &mut self,
        mut channel: Option<Channel>,
        mut assembler: PatchAssembler,
    ) -> Result<(Option<Channel>, PatchAssembler), EngineError> {
        let profile = self.profile()?;
        let limit = self.clock.now() + self.timings.dump_limit;
        while channel.is_none() || !assembler.is_complete() {
            let quiet = (self.clock.now() + self.timings.dump_quiet).min(limit);
            match self.next_message(quiet)? {
                None => break,
                Some(Incoming::Dt1(packet)) => {
                    if packet.address() == profile.current_channel {
                        channel = Some(parse_current_channel(packet.data())?);
                        assembler = PatchAssembler::new(
                            &profile.format.patch_layout,
                            profile.format.temp_patch,
                        );
                    } else {
                        assembler.add(&packet);
                    }
                    self.unsolicited.push(packet);
                }
                Some(_) => {}
            }
        }
        Ok((channel, assembler))
    }

    pub(crate) fn read_current_channel(&mut self) -> Result<Channel, EngineError> {
        let profile = self.profile()?;
        let bytes = self.read_bytes(profile.read_current_channel_request())?;
        Ok(parse_current_channel(&bytes)?)
    }

    pub(crate) fn read_program_change_map(&mut self) -> Result<ProgramChangeMap, EngineError> {
        let profile = self.profile()?;
        let bytes = self.read_bytes(profile.read_program_change_map_request())?;
        Ok(ProgramChangeMap::parse(&bytes)?)
    }

    fn send_packets(
        &mut self,
        packets: &[Dt1],
        channel: Option<Channel>,
    ) -> Result<(), EngineError> {
        let profile = self.profile()?;
        for packet in packets {
            profile.check_write(packet)?;
        }
        for packet in packets {
            self.check_still_on(channel)?;
            tracing::debug!(%packet, "write");
            self.transport.send(&profile.encode_write(packet))?;
            self.drain(self.timings.packet_gap)?;
            self.check_still_on(channel)
                .map_err(EngineError::into_overwritten)?;
        }
        self.hold_off_program_change();
        Ok(())
    }

    fn hold_off_program_change(&mut self) {
        self.program_change_ready = Some(self.clock.now() + self.timings.program_change_holdoff);
        self.temp_sent_by_amp = false;
    }

    fn wait_for_program_change(&mut self, sink: &mut dyn FnMut(Event)) -> Result<(), EngineError> {
        let Some(ready) = self.program_change_ready else {
            return Ok(());
        };
        let wait = ready.saturating_duration_since(self.clock.now());
        if !wait.is_zero() {
            tracing::info!(
                millis = wait.as_millis(),
                "waiting for amp to accept program change"
            );
            let millis = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
            sink(Event::Progress(Stage::WaitingForAmp { millis }));
            self.drain(wait)?;
        }
        Ok(())
    }

    fn editor_mode_on(&mut self, sink: &mut dyn FnMut(Event)) -> Result<(), EngineError> {
        sink(Event::Progress(Stage::EditorMode));
        self.enter_editor_mode()
    }

    pub(crate) fn enter_editor_mode(&mut self) -> Result<(), EngineError> {
        let profile = self.profile()?;
        self.send_packets(&[profile.editor_mode_on()?], None)?;
        self.editor_mode = true;
        Ok(())
    }

    pub(crate) fn tap_tempo(&mut self, tap: TapTempo) -> Result<(), EngineError> {
        let profile = self.profile()?;
        self.send_packets(&[profile.tap_packet(tap)?], None)
    }

    pub(crate) fn leave_editor_mode(&mut self) -> Result<bool, EngineError> {
        if !self.editor_mode {
            return Ok(false);
        }
        let profile = self.profile()?;
        let packet = profile.editor_mode_off()?;
        profile.check_write(&packet)?;
        tracing::debug!(%packet, "write");
        self.transport.send(&profile.encode_write(&packet))?;
        self.editor_mode = false;
        Ok(true)
    }

    fn drain_until_quiet(&mut self) -> Result<bool, EngineError> {
        let started = self.clock.now();
        let limit = started + self.timings.store_quiet_limit;
        let mut absorbed = 0_usize;
        loop {
            let deadline = (self.clock.now() + self.timings.store_quiet).min(limit);
            match self.next_message(deadline)? {
                Some(Incoming::Dt1(packet)) => {
                    absorbed += 1;
                    self.unsolicited.push(packet);
                }
                Some(_) => absorbed += 1,
                None => {
                    let quiet = self.clock.now() < limit;
                    let millis = self.clock.now().duration_since(started).as_millis();
                    if quiet {
                        tracing::debug!(absorbed, millis, "port quiet");
                    } else {
                        tracing::warn!(absorbed, millis, "port still busy, going on");
                    }
                    return Ok(quiet);
                }
            }
            if self.clock.now() >= limit {
                tracing::warn!(absorbed, "port still busy, going on");
                return Ok(false);
            }
        }
    }

    pub(crate) fn wait_for_store(
        &mut self,
        channel: Channel,
        cancelled: &dyn Fn() -> bool,
        sink: &mut dyn FnMut(Event),
    ) -> Result<(), EngineError> {
        let visit = self.visit();
        let ready = self.program_change_ready.unwrap_or(self.clock.now());
        let mut wait = ready.saturating_duration_since(self.clock.now());
        if wait.is_zero() {
            return Ok(());
        }
        tracing::info!(%channel, millis = wait.as_millis(), "waiting for amp to accept a store");
        sink(Event::Progress(Stage::PreparingStore { channel }));
        while !wait.is_zero() {
            self.drain(wait.min(self.timings.backup_gap))?;
            self.check_same_visit(visit)?;
            if cancelled() {
                return Err(EngineError::Cancelled);
            }
            wait = ready.saturating_duration_since(self.clock.now());
        }
        Ok(())
    }

    pub(crate) fn store_to_channel(
        &mut self,
        channel: Channel,
        writes: &[Dt1],
        sink: &mut dyn FnMut(Event),
    ) -> Result<bool, EngineError> {
        let visit = self.visit();
        let profile = self.profile()?;
        let packet = profile.store_packet(channel)?;
        for write in writes.iter().chain([&packet]) {
            profile.check_write(write)?;
        }
        if !self.editor_mode {
            sink(Event::Progress(Stage::PreparingStore { channel }));
            sink(Event::Progress(Stage::EditorMode));
            self.enter_editor_mode()?;
            tracing::info!("editor mode turned on, waiting for the temp dump to end");
            self.drain_until_quiet()?;
        }
        sink(Event::Progress(Stage::Writing {
            packets: writes.len(),
        }));
        self.check_same_visit(visit)?;
        for write in writes {
            tracing::debug!(%write, "write");
            self.transport.send(&profile.encode_write(write))?;
            self.track_temp(write);
            self.drain(self.timings.packet_gap)?;
            self.check_same_visit(visit)
                .map_err(EngineError::into_overwritten)?;
        }
        sink(Event::Progress(Stage::StoringChannel { channel }));
        tracing::info!(%channel, %packet, "storing temp to channel, sent once");
        self.transport.send(&profile.encode_write(&packet))?;
        self.hold_off_program_change();
        let echo = self.wait_for_echo(packet.address())?;
        if let Some((reply, waited)) = &echo {
            tracing::info!(%channel, %reply, millis = waited.as_millis(), "store echo");
            self.collect_dump()?;
        } else {
            tracing::warn!(%channel, "no store echo from the Katana");
        }
        self.track_unsolicited();
        Ok(echo.is_some())
    }

    pub(crate) fn clear_temp(
        &mut self,
        channel: Option<Channel>,
        sink: &mut dyn FnMut(Event),
    ) -> Result<PatchImage, EngineError> {
        let profile = self.profile()?;
        let packet = profile.clear_packet()?;
        self.check_still_on(channel)?;
        if !self.editor_mode {
            sink(Event::Progress(Stage::EditorMode));
            self.enter_editor_mode()?;
            tracing::info!("editor mode turned on, waiting for the temp dump to end");
            self.drain_until_quiet()?;
        }
        self.wait_for_program_change(&mut |_| {})?;
        self.check_still_on(channel)?;
        tracing::info!(%packet, "clearing temp, sent once");
        self.transport.send(&profile.encode_write(&packet))?;
        self.temp = None;
        self.hold_off_program_change();
        let Some((reply, waited)) = self.wait_for_echo(packet.address())? else {
            tracing::warn!("no clear echo from the Katana");
            return Err(EngineError::ClearNotConfirmed);
        };
        tracing::info!(%reply, millis = waited.as_millis(), "clear echo");
        self.collect_dump()?;
        sink(Event::Progress(Stage::ReadingTemp));
        self.read_temp(channel)
    }

    fn wait_for_echo(&mut self, address: Address) -> Result<Option<(Dt1, Duration)>, EngineError> {
        let started = self.clock.now();
        let deadline = started + self.timings.command_echo_timeout;
        while let Some(message) = self.next_message(deadline)? {
            match message {
                Incoming::Dt1(reply) if reply.address() == address => {
                    let waited = self.clock.now().duration_since(started);
                    return Ok(Some((reply, waited)));
                }
                Incoming::Dt1(other) => self.unsolicited.push(other),
                _ => {}
            }
        }
        Ok(None)
    }

    fn collect_dump(&mut self) -> Result<(), EngineError> {
        let limit = self.clock.now() + self.timings.dump_limit;
        let mut absorbed = 0_usize;
        loop {
            let quiet = (self.clock.now() + self.timings.dump_quiet).min(limit);
            match self.next_message(quiet)? {
                None => break,
                Some(Incoming::Dt1(packet)) => {
                    absorbed += 1;
                    self.unsolicited.push(packet);
                }
                Some(_) => {}
            }
        }
        tracing::info!(absorbed, "dump collected");
        Ok(())
    }

    pub(crate) fn write_verified(
        &mut self,
        target: &PatchImage,
        offsets: Option<&[PatchOffset]>,
        channel: Option<Channel>,
        sink: &mut dyn FnMut(Event),
    ) -> Result<WriteOutcome, EngineError> {
        self.check_still_on(channel)?;
        let profile = self.profile()?;
        let conformed;
        let target = if offsets.is_some() {
            target
        } else {
            let mut image = target.clone();
            for change in ampghost_params::conform_to_official(&mut image)? {
                tracing::info!(
                    offset = %change.offset,
                    from = change.from,
                    to = change.to,
                    "normalised a fixed parameter to the official value"
                );
            }
            conformed = image;
            &conformed
        };
        self.editor_mode_on(sink)?;
        let sends_chain = offsets.is_none() && profile.has_complete_chain(target);
        let rules = if sends_chain {
            profile.whole_sound_rules()
        } else {
            profile.verify_rules
        };
        let mut plan = match offsets {
            Some(offsets) => profile.partial_write_plan(target, offsets)?,
            None => profile.full_write_plan(target)?,
        };
        if offsets.is_none() && !sends_chain {
            tracing::info!("the sound names no complete signal chain, the amp works it out");
            plan.extend(profile.chain_recompute_plan(target)?);
        }
        let mut packets = plan.len();
        sink(Event::Progress(Stage::Writing { packets }));
        self.send_packets(&plan, channel)?;
        self.drain(self.timings.settle)?;
        sink(Event::Progress(Stage::Verifying { attempt: 1 }));
        let actual = self.read_temp(channel)?;
        let report = verify_written(target, &actual, &rules, offsets);
        if report.is_ok() {
            return Ok(WriteOutcome {
                attempts: 1,
                packets,
                report,
                image: actual,
            });
        }
        let differing = report
            .mismatches
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        tracing::warn!(
            bytes = report.mismatches.len(),
            %differing,
            "verify mismatch, writing once more"
        );
        let rewritten = match offsets {
            Some(offsets) => offsets.to_vec(),
            None => ampghost_params::whole_value_offsets(&report.mismatch_offsets())?
                .into_iter()
                .chain(
                    profile
                        .write_order
                        .effect_chain
                        .offsets()
                        .filter(|_| sends_chain),
                )
                .collect(),
        };
        let retry = profile.partial_write_plan(target, &rewritten)?;
        packets += retry.len();
        sink(Event::Progress(Stage::Rewriting {
            bytes: report.mismatches.len(),
        }));
        self.send_packets(&retry, channel)?;
        self.drain(self.timings.settle)?;
        sink(Event::Progress(Stage::Verifying { attempt: 2 }));
        let actual = self.read_temp(channel)?;
        let report = verify_written(target, &actual, &profile.verify_rules, offsets);
        if report.is_ok() {
            if sends_chain && !verify(target, &actual, &rules).is_ok() {
                tracing::warn!("the amp keeps its own order of the blocks");
            }
            Ok(WriteOutcome {
                attempts: 2,
                packets,
                report,
                image: actual,
            })
        } else {
            Err(EngineError::VerifyFailed {
                mismatches: report.mismatches,
            })
        }
    }

    pub(crate) fn write_chain(
        &mut self,
        current: &PatchImage,
        pattern: u8,
        channel: Option<Channel>,
        sink: &mut dyn FnMut(Event),
    ) -> Result<(usize, PatchImage), EngineError> {
        let profile = self.profile()?;
        let plan = profile.chain_write_plan(current, pattern)?;
        self.editor_mode_on(sink)?;
        let packets = plan.len();
        sink(Event::Progress(Stage::Writing { packets }));
        self.send_packets(&plan, channel)?;
        self.drain(self.timings.settle)?;
        sink(Event::Progress(Stage::Verifying { attempt: 1 }));
        let actual = self.read_temp(channel)?;
        Ok((packets, actual))
    }

    pub(crate) fn switch_channel(
        &mut self,
        channel: Channel,
        sink: &mut dyn FnMut(Event),
    ) -> Result<SwitchOutcome, EngineError> {
        let profile = self.profile()?;
        if !profile.has_channel(channel) {
            return Err(EngineError::ChannelUnavailable(channel));
        }
        let map = self.read_program_change_map()?;
        let program = map.program(channel);
        tracing::info!(%channel, program, "program change map");
        let visit = self.visit();
        let mut actual = None;
        for attempt in 1..=self.timings.channel_attempts {
            if !self.temp_sent_by_amp {
                self.wait_for_program_change(sink)?;
            }
            self.check_same_visit(visit)?;
            sink(Event::Progress(Stage::ProgramChange { program, attempt }));
            self.transport.send(&program_change(program))?;
            self.hold_off_program_change();
            let assembler =
                PatchAssembler::new(&profile.format.patch_layout, profile.format.temp_patch);
            let (announced, assembler) = self.collect_switch_dump(None, assembler)?;
            let missing = assembler.missing();
            if announced == Some(channel)
                && let Ok(temp) = assembler.finish()
            {
                tracing::info!(%channel, attempt, "temp taken from the amp's own dump");
                self.hold_off_program_change();
                self.discard_superseded(profile.read_temp_request());
                self.temp = Some(temp.clone());
                self.temp_sent_by_amp = true;
                return Ok(SwitchOutcome {
                    channel,
                    program,
                    attempts: attempt,
                    reloaded: false,
                    temp,
                });
            }
            tracing::info!(
                %channel,
                ?announced,
                missing,
                "amp dump not usable, confirming the channel and reading temp"
            );
            self.drain(self.timings.channel_settle)?;
            sink(Event::Progress(Stage::ConfirmingChannel { attempt }));
            let current = self.read_current_channel()?;
            tracing::info!(%current, attempt, "channel readback");
            actual = Some(current);
            if current == channel {
                self.drain(self.timings.channel_settle)?;
                sink(Event::Progress(Stage::ReadingTemp));
                let temp = self.read_temp(Some(channel))?;
                return Ok(SwitchOutcome {
                    channel,
                    program,
                    attempts: attempt,
                    reloaded: false,
                    temp,
                });
            }
            tracing::warn!(%channel, %current, attempt, "program change not confirmed");
        }
        Err(EngineError::ChannelSelectFailed {
            wanted: channel,
            actual,
        })
    }

    pub(crate) fn bounce_channel(
        &mut self,
        channel: Channel,
        sink: &mut dyn FnMut(Event),
    ) -> Result<SwitchOutcome, EngineError> {
        let profile = self.profile()?;
        let other = profile
            .channels
            .iter()
            .copied()
            .find(|&candidate| candidate != channel)
            .ok_or(EngineError::ChannelUnavailable(channel))?;
        let map = self.read_program_change_map()?;
        let program = map.program(other);
        tracing::info!(%channel, %other, program, "bouncing through another channel");
        sink(Event::Progress(Stage::Bouncing { channel }));
        self.wait_for_program_change(sink)?;
        self.check_still_on(Some(channel))?;
        self.transport.send(&program_change(program))?;
        self.hold_off_program_change();
        self.drain(self.timings.channel_settle)?;
        self.check_still_on(Some(other))
            .or_else(|_| self.check_still_on(Some(channel)))?;
        let mut outcome = self.switch_channel(channel, sink)?;
        outcome.reloaded = true;
        Ok(outcome)
    }
}

fn verify_written(
    target: &PatchImage,
    actual: &PatchImage,
    rules: &VerifyRules,
    written: Option<&[PatchOffset]>,
) -> VerifyReport {
    let mut report = verify(target, actual, rules);
    if let Some(written) = written {
        let (missed, changed_elsewhere): (Vec<_>, Vec<_>) = report
            .mismatches
            .into_iter()
            .partition(|mismatch| written.contains(&mismatch.offset));
        if !changed_elsewhere.is_empty() {
            tracing::info!(
                bytes = changed_elsewhere.len(),
                differing = %describe(&changed_elsewhere),
                "the amp changed other values during the edit"
            );
        }
        report.mismatches = missed;
    }
    report
}

fn read_can_retry(error: &EngineError) -> bool {
    matches!(
        error,
        EngineError::Timeout { .. } | EngineError::Protocol(ProtocolError::IncompleteImage { .. })
    )
}

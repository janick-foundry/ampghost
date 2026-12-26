use std::rc::Rc;

use ampghost_engine::{Command, EngineError, ParamWrite, apply_param_writes};
use ampghost_protocol::{Channel, PatchImage, verify};

use crate::i18n::{tr, trf};
use crate::jobs::{FollowUp, Job};
use crate::library::shown_name;
use crate::report;

use super::Ui;
use super::channels::ChannelEntry;
use super::model::{BeforeDump, Parked, Playing, Source, Temp, Trial, editable_differs};
use super::sounds::{SoundView, TempRow};

impl Ui {
    pub(super) fn refresh_playing(&self) {
        self.refresh_header();
        self.refresh_channels();
        self.refresh_sounds();
        self.refresh_save_action();
    }

    fn refresh_channels(&self) {
        let storable = self.channel_with_stored_sound();
        let (entries, selected) = {
            let model = self.model.borrow();
            let name = |channel: Channel| {
                let stored = model
                    .stored
                    .as_ref()
                    .filter(|_| storable == Some(channel))
                    .map(PatchImage::name);
                stored.or_else(|| model.names.get(&channel).cloned())
            };
            let entries: Vec<ChannelEntry> = model
                .profile()
                .map_or(&[][..], |profile| profile.channels)
                .iter()
                .map(|&channel| ChannelEntry {
                    channel,
                    name: name(channel),
                })
                .collect();
            (entries, model.channel)
        };
        self.channels.show(&entries, selected);
    }

    pub(super) fn refresh_sounds(&self) {
        let presets = self.model.borrow().presets.clone();
        self.sounds.set_presets(&presets);
        self.sounds.show(&self.sound_view());
    }

    fn sound_view(&self) -> SoundView {
        let playing = self.playing();
        let temp = self.current_temp();
        let save_to = self.save_target();
        let model = self.model.borrow();
        let stored = model.stored.as_ref().map(|stored| match model.channel {
            Some(Channel::Panel) => tr("Panel"),
            _ => stored.name(),
        });
        let changed = if playing == Some(Playing::Temp) {
            model.playing_name().map(|name| (name, &model.source))
        } else {
            temp.as_ref()
                .map(|temp| (model.temp_name(temp), &temp.source))
        };
        let temp = changed.map(|(name, source)| TempRow {
            name,
            updates: match source {
                Source::Preset(key) => model.preset(key).map(shown_name),
                Source::Stored | Source::Unknown => None,
            },
        });
        SoundView {
            stored,
            temp,
            playing,
            save_to,
            save_interrupted: model.interrupted.is_some(),
        }
    }

    pub(super) fn play(self: &Rc<Self>, row: impl FnOnce(&Self)) {
        row(self);
        if !self.is_busy() {
            self.refresh_all();
        }
    }

    pub(super) fn enter_channel(self: &Rc<Self>, channel: Channel) {
        if self.model.borrow().channel == Some(channel) {
            self.play(Self::play_stored);
        } else {
            self.request_switch(channel);
        }
    }

    pub(super) fn play_stored(&self) {
        let Some(channel) = self.model.borrow().channel else {
            return;
        };
        let knobs_again =
            channel == Channel::Panel && self.can_play() && self.playing() == Some(Playing::Stored);
        if knobs_again || self.makes_way_for(&Playing::Stored) {
            self.send(Command::SwitchChannel(channel), Job::Switch(channel));
        }
    }

    pub(super) fn play_preset(&self, key: &str) {
        let Some(name) = self.model.borrow().preset(key).map(shown_name) else {
            return;
        };
        let key = key.to_owned();
        if self.makes_way_for(&Playing::Preset(key.clone())) {
            self.backup_then(FollowUp::ApplyPreset { key, name });
        }
    }

    pub(super) fn play_temp(&self) {
        if self.makes_way_for(&Playing::Temp) && self.model.borrow().waiting.is_some() {
            self.backup_then(FollowUp::PlayTemp);
        }
    }

    pub(super) fn can_play(&self) -> bool {
        self.can_write() && !self.is_blocked()
    }

    fn makes_way_for(&self, row: &Playing) -> bool {
        if !self.can_play() || self.playing().as_ref() == Some(row) {
            return false;
        }
        self.set_temp_aside();
        let only_unsent_edits_differ = self.in_flight.borrow().is_empty()
            && self.model.borrow().playing().as_ref() == Some(row);
        if only_unsent_edits_differ {
            tracing::info!(?row, "the amp plays this sound still, nothing to send");
            self.forget_unsent_edits();
        }
        !only_unsent_edits_differ
    }

    pub(super) fn write_waiting_temp(&self) {
        let waiting = {
            let model = self.model.borrow();
            model.waiting.as_ref().map(|temp| temp.image.clone())
        };
        if let Some(image) = waiting {
            let channel = self.channel();
            self.send(Command::WriteTemp { image, channel }, Job::PlayTemp);
        } else {
            tracing::info!("the waiting change is gone, nothing to play");
        }
    }

    pub(super) fn on_temp_played(&self, image: PatchImage) {
        self.forget_unsent_edits();
        {
            let mut model = self.model.borrow_mut();
            model.image = Some(image);
            if let Some(temp) = model.waiting.take() {
                model.baseline = Some(temp.baseline);
                model.source = temp.source;
            }
        }
        self.announce(&tr("Playing the unsaved change"));
    }

    pub(super) fn on_play_failed(&self, text: &str, error: &EngineError) {
        let untouched = matches!(
            error,
            EngineError::Store(_) | EngineError::PresetEncoding | EngineError::TempUnknown
        );
        if !untouched {
            self.forget_unsent_edits();
            self.model.borrow_mut().source = Source::Unknown;
        }
        self.toast(text);
        self.send(Command::ReadTemp, Job::ReadTemp);
    }

    pub(super) fn take_temp(&self) -> Option<Temp> {
        let temp = self.current_temp()?;
        let on_the_amp = !self.in_flight.borrow().is_empty()
            || self.model.borrow().playing() == Some(Playing::Temp);
        self.forget_unsent_edits();
        let mut model = self.model.borrow_mut();
        model.waiting = None;
        if on_the_amp {
            model.source = Source::Unknown;
        }
        Some(temp)
    }

    pub(super) fn playing(&self) -> Option<Playing> {
        let playing = self.model.borrow().playing()?;
        if self.pending.borrow().is_empty() && self.in_flight.borrow().is_empty() {
            Some(playing)
        } else {
            Some(Playing::Temp)
        }
    }

    pub(super) fn current_temp(&self) -> Option<Temp> {
        let edited = self.image_with_unsent_edits();
        let set_aside = self.jobs.borrow().iter().any(Job::replaces_playing);
        let model = self.model.borrow();
        if let Some(before) = &model.before_dump {
            return before.temp.clone();
        }
        if set_aside || model.trial != Trial::Idle {
            return model.waiting.clone();
        }
        let playing = edited.zip(model.baseline.clone());
        match playing {
            Some((image, baseline)) if model.row_of(&image) == Some(Playing::Temp) => Some(Temp {
                image,
                baseline,
                source: model.source.clone(),
            }),
            _ => model.waiting.clone(),
        }
    }

    pub(super) fn image_with_unsent_edits(&self) -> Option<PatchImage> {
        let image = self.model.borrow().image.clone()?;
        let mut edits = self.in_flight.borrow().clone();
        edits.extend(self.pending.borrow().iter());
        if edits.is_empty() {
            return Some(image);
        }
        let writes = edits
            .into_iter()
            .map(|(id, value)| ParamWrite {
                id: id.to_owned(),
                value,
            })
            .collect::<Vec<_>>();
        let links = self
            .profile()
            .map_or(&[][..], |profile| profile.verify_rules.linked_types);
        match apply_param_writes(self.table, &image, &writes, links) {
            Ok(edited) => Some(edited),
            Err(error) => {
                tracing::error!(%error, ?writes, "unsent edits could not be kept");
                Some(image)
            }
        }
    }

    pub(super) fn keep_unsent_edits(&self) {
        let edited = self.image_with_unsent_edits();
        self.model.borrow_mut().image = edited;
    }

    pub(super) fn on_channel_left(&self, job: Option<&Job>, error: &EngineError) {
        tracing::info!(?job, %error, "the channel change wins, nothing more was sent");
        self.model.borrow_mut().storing = None;
        let stores = matches!(job, Some(Job::StoreChannel(_) | Job::RestoreChannel(_)));
        if stores || self.requested_save().is_some() {
            self.abandon_save(&tr(
                "The channel changed on the Katana, nothing was written",
            ));
        }
        if matches!(error, EngineError::ChannelOverwritten { .. })
            && let Some(channel) = self.channel()
        {
            self.send(Command::ReloadChannel(channel), Job::Switch(channel));
        }
    }

    pub(super) fn settle(self: &Rc<Self>) {
        let moving = {
            let model = self.model.borrow();
            model.trial != Trial::Idle || model.before_dump.is_some()
        };
        if moving || self.is_busy() || self.playing() != Some(Playing::Temp) {
            return;
        }
        let replaced = {
            let mut model = self.model.borrow_mut();
            let waiting = model.waiting.take();
            let profile = model.profile();
            let plays = |temp: &Temp| {
                model
                    .image
                    .as_ref()
                    .is_some_and(|image| !editable_differs(profile, &temp.image, image))
            };
            waiting.filter(|temp| !plays(temp)).zip(model.channel)
        };
        if let Some((temp, channel)) = replaced {
            tracing::info!(name = %temp.image.name(), "another change replaces the waiting one");
            self.discard_parked(Parked { channel, temp });
        }
    }

    pub(super) fn set_temp_aside(&self) {
        let temp = self.current_temp();
        self.model.borrow_mut().waiting = temp;
        self.close_chain_offer();
    }

    pub(super) fn read_sounds(&self) {
        self.send(Command::ReadTemp, Job::ReadTemp);
        if let Some(channel) = self.channel_with_stored_sound() {
            self.send(Command::ReadStored(channel), Job::ReadStored(channel));
        }
    }

    pub(super) fn read_other_names(&self) {
        let current = self.channel_with_stored_sound();
        for channel in self.store_targets() {
            if Some(channel) != current {
                self.send(
                    Command::ReadStoredName(channel),
                    Job::ReadStoredName(channel),
                );
            }
        }
    }

    fn channel_with_stored_sound(&self) -> Option<Channel> {
        let channel = self.model.borrow().channel?;
        self.store_targets().contains(&channel).then_some(channel)
    }

    pub(super) fn on_temp_read(self: &Rc<Self>, image: PatchImage) {
        self.set_image(image);
        if self.model.borrow().baseline.is_some() {
            return;
        }
        match self.channel_with_stored_sound() {
            Some(channel) if self.jobs.borrow().contains(&Job::ReadStored(channel)) => {}
            Some(channel) => self.send(Command::ReadStored(channel), Job::ReadStored(channel)),
            None => self.start_from_stored(None),
        }
    }

    pub(super) fn on_stored_read(self: &Rc<Self>, channel: Channel, stored: PatchImage) {
        self.remember_name(channel, stored.name());
        if self.waits_for_stored(channel) {
            self.start_from_stored(Some(stored));
        } else if self.channel() == Some(channel) {
            self.model.borrow_mut().stored.get_or_insert(stored);
        }
    }

    pub(super) fn on_stored_unreadable(self: &Rc<Self>, channel: Channel, error: &EngineError) {
        self.toast(&trf(
            "Could not read the sound stored in {channel}: {error}",
            &[
                ("channel", channel.label()),
                ("error", &report::chain(error)),
            ],
        ));
        if self.waits_for_stored(channel) {
            self.start_from_stored(None);
        }
    }

    fn waits_for_stored(&self, channel: Channel) -> bool {
        let model = self.model.borrow();
        model.channel == Some(channel) && model.baseline.is_none()
    }

    pub(super) fn remember_name(&self, channel: Channel, name: String) {
        self.model.borrow_mut().names.insert(channel, name);
    }

    pub(super) fn on_channel_announced(&self, channel: Option<Channel>) {
        if self.model.borrow().channel == channel {
            self.remember_sound_before_dump();
            return;
        }
        self.park_sound();
        let mut model = self.model.borrow_mut();
        model.stored = None;
        model.channel = channel;
    }

    fn remember_sound_before_dump(&self) {
        let replaced_by_job = self
            .jobs
            .borrow()
            .iter()
            .any(|job| matches!(job, Job::Switch(_) | Job::ClearSound));
        if replaced_by_job {
            return;
        }
        let temp = self.current_temp();
        let mut borrowed = self.model.borrow_mut();
        let model = &mut *borrowed;
        if let (None, Some(image)) = (&model.before_dump, &model.image) {
            model.before_dump = Some(BeforeDump {
                image: image.clone(),
                temp,
            });
        }
    }

    pub(super) fn on_selected_channel_dumped(self: &Rc<Self>, dump: PatchImage) {
        let before = self.model.borrow_mut().before_dump.take();
        let reloaded = {
            let model = self.model.borrow();
            let profile = model.profile();
            let dumped = |image: &PatchImage| !editable_differs(profile, image, &dump);
            let unchanged = before.as_ref().is_some_and(|before| dumped(&before.image));
            !unchanged && model.stored.as_ref().is_some_and(dumped)
        };
        if !reloaded {
            self.adopt_image(dump);
            return;
        }
        self.forget_unsent_edits();
        {
            let mut model = self.model.borrow_mut();
            model.image = Some(dump.clone());
            if let Some(before) = before {
                model.waiting = before.temp;
            }
        }
        self.start_from_stored(Some(dump));
    }

    pub(super) fn forget_unsent_edits(&self) {
        self.cancel_write_timers();
        self.pending.borrow_mut().clear();
        self.in_flight.borrow_mut().clear();
    }

    pub(super) fn is_channel_settled(&self, channel: Channel) -> bool {
        let model = self.model.borrow();
        model.channel == Some(channel)
            && (model.baseline.is_some() || self.jobs.borrow().contains(&Job::ReadStored(channel)))
    }

    pub(super) fn on_channel_loaded(self: &Rc<Self>, channel: Channel, image: PatchImage) {
        self.forget_unsent_edits();
        {
            let mut model = self.model.borrow_mut();
            model.channel = Some(channel);
            model.image = Some(image.clone());
        }
        if self.channel_with_stored_sound().is_some() {
            self.remember_name(channel, image.name());
        }
        self.start_from_stored(Some(image));
    }

    pub(super) fn start_from_preset(&self, key: String, image: PatchImage) {
        self.forget_unsent_edits();
        let mut model = self.model.borrow_mut();
        model.baseline = Some(image.clone());
        model.image = Some(image);
        model.source = Source::Preset(key);
    }

    pub(super) fn start_from_saved_preset(&self, key: String) {
        let mut borrowed = self.model.borrow_mut();
        let model = &mut *borrowed;
        if model.baseline.is_some() {
            model.baseline.clone_from(&model.image);
            model.source = Source::Preset(key);
        }
    }

    pub(super) fn plays_tone(&self, tone: &PatchImage) -> bool {
        let model = self.model.borrow();
        model
            .profile()
            .zip(model.image.as_ref())
            .is_some_and(|(profile, image)| verify(tone, image, &profile.verify_rules).is_ok())
    }

    pub(super) fn park_sound(&self) {
        let temp = self.current_temp();
        self.forget_unsent_edits();
        let mut model = self.model.borrow_mut();
        model.end_trial();
        model.before_dump = None;
        model.stored = None;
        model.waiting = None;
        let source = std::mem::take(&mut model.source);
        let Some((baseline, image)) = model.baseline.take().zip(model.image.clone()) else {
            return;
        };
        let Some(channel) = model.channel else {
            tracing::info!(
                unsaved = temp.is_some(),
                "the channel is not known, nothing to come back to"
            );
            return;
        };
        tracing::info!(%channel, unsaved = temp.is_some(), "keeping the sound until the amp is read again");
        model.held = temp.map(|temp| Parked { channel, temp });
        model.last_played = Some(Parked {
            channel,
            temp: Temp {
                image,
                baseline,
                source,
            },
        });
    }

    pub(super) fn forget_sound(&self) {
        self.park_sound();
        let mut model = self.model.borrow_mut();
        model.image = None;
        model.names.clear();
    }

    pub(super) fn start_from_stored(self: &Rc<Self>, stored: Option<PatchImage>) {
        let read = stored.is_some();
        let dropped = {
            let mut borrowed = self.model.borrow_mut();
            let model = &mut *borrowed;
            let Some(stored) = stored.or_else(|| model.image.clone()) else {
                return;
            };
            model.baseline = Some(stored.clone());
            model.stored = Some(stored);
            model.source = Source::Stored;
            let Some(image) = model.image.clone() else {
                return;
            };
            let profile = model.profile();
            let current = model.channel;
            let plays = |parked: &Parked| {
                Some(parked.channel) == current
                    && !editable_differs(profile, &parked.temp.image, &image)
            };
            let held = model.held.take();
            let last_played = model.last_played.take();
            if !read || model.playing() != Some(Playing::Stored) {
                let known = [&held, &last_played]
                    .into_iter()
                    .flatten()
                    .find(|parked| plays(parked));
                if let Some(parked) = known {
                    model.resume(parked.temp.clone(), read);
                }
            }
            let playing = model.playing();
            let can_wait = playing != Some(Playing::Temp);
            let dropped = match held {
                Some(parked) if plays(&parked) => None,
                Some(parked) if Some(parked.channel) == current && can_wait => {
                    model.keep_waiting(parked.temp);
                    None
                }
                other => other,
            };
            tracing::info!(channel = ?current, ?playing, waiting = model.waiting.is_some(), "sound settled");
            dropped
        };
        if let Some(parked) = dropped {
            self.discard_parked(parked);
        }
    }
}

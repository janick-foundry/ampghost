use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use adw::prelude::*;
use ampghost_engine::{Command, EngineError, Event, PendingStore, Stage, StoreReport, StoredCheck};
use ampghost_protocol::{Channel, PatchImage, validate_patch_name};
use gtk::{gio, glib};

use crate::dialogs;
use crate::i18n::{tr, trf};
use crate::jobs::Job;
use crate::report;

use super::Ui;
use super::model::{Playing, Source, Temp, editable_differs};
use super::undo::Undo;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    Save,
    Check,
    Restore,
}

#[derive(Clone)]
enum Action {
    Close,
    ShowBackup(String),
    Check(PendingStore),
    Restore {
        pending: PendingStore,
        highlighted: bool,
    },
}

impl Action {
    fn response(&self) -> &'static str {
        match self {
            Self::Close => "close",
            Self::ShowBackup(_) => "show-backup",
            Self::Check(_) => "check",
            Self::Restore { .. } => "restore",
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Close => tr("Close"),
            Self::ShowBackup(_) => tr("Show Backup"),
            Self::Check(_) => tr("Check Channel"),
            Self::Restore { .. } => tr("Restore from Backup"),
        }
    }

    fn appearance(&self) -> adw::ResponseAppearance {
        match self {
            Self::Close => adw::ResponseAppearance::Suggested,
            Self::Restore {
                highlighted: true, ..
            } => adw::ResponseAppearance::Destructive,
            Self::ShowBackup(_) | Self::Check(_) | Self::Restore { .. } => {
                adw::ResponseAppearance::Default
            }
        }
    }
}

#[derive(Clone)]
struct StoreResult {
    title: String,
    body: String,
    actions: Vec<Action>,
}

struct Step {
    mark: gtk::Stack,
    detail: gtk::Label,
}

pub(super) struct Progress {
    dialog: adw::Dialog,
    steps: Vec<Step>,
    cancel: gtk::Button,
    origin: Origin,
    channel: Channel,
    current: Cell<usize>,
    wanted: RefCell<Option<PatchImage>>,
    change: RefCell<Option<Temp>>,
    backup: RefCell<Option<String>>,
    pending: RefCell<Option<PendingStore>>,
}

impl Progress {
    fn new(ui: &Rc<Ui>, origin: Origin, channel: Channel, title: &str) -> Self {
        let label = channel.label();
        let names = match origin {
            Origin::Save => vec![
                trf("Backing up {channel}…", &[("channel", label)]),
                tr("Writing…"),
                trf("Saving to {channel}…", &[("channel", label)]),
                tr("Verifying…"),
            ],
            Origin::Restore => vec![
                tr("Backing up current sound…"),
                tr("Writing…"),
                trf("Saving to {channel}…", &[("channel", label)]),
                tr("Verifying…"),
            ],
            Origin::Check => vec![trf("Checking {channel}…", &[("channel", label)])],
        };
        let title_label = gtk::Label::builder()
            .label(title)
            .wrap(true)
            .justify(gtk::Justification::Center)
            .css_classes(["title-3"])
            .build();
        let steps_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .build();
        let mut steps = Vec::new();
        for name in names {
            let (row, step) = step_row(&name);
            steps_box.append(&row);
            steps.push(step);
        }
        let note = gtk::Label::builder()
            .label(tr("Do not disconnect the Katana."))
            .wrap(true)
            .xalign(0.0)
            .css_classes(["dim-label"])
            .build();
        let cancel = cancel_button(ui, origin);
        let buttons = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .halign(gtk::Align::End)
            .build();
        buttons.append(&cancel);
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .margin_top(24)
            .margin_bottom(24)
            .margin_start(24)
            .margin_end(24)
            .build();
        content.append(&title_label);
        content.append(&steps_box);
        content.append(&note);
        content.append(&buttons);
        let dialog = adw::Dialog::builder()
            .child(&content)
            .content_width(460)
            .can_close(false)
            .title(title)
            .build();
        dialog.present(Some(&ui.window));
        let progress = Self {
            dialog,
            steps,
            cancel,
            origin,
            channel,
            current: Cell::new(0),
            wanted: RefCell::new(None),
            change: RefCell::new(None),
            backup: RefCell::new(None),
            pending: RefCell::new(None),
        };
        progress.mark(0, "active");
        progress
    }

    fn mark(&self, index: usize, state: &str) {
        if let Some(step) = self.steps.get(index) {
            step.mark.set_visible_child_name(state);
        }
    }

    fn advance(&self, index: usize) {
        let current = self.current.get();
        if index < current || index >= self.steps.len() {
            return;
        }
        for done in current..index {
            self.mark(done, "done");
            if let Some(step) = self.steps.get(done) {
                step.detail.set_text("");
            }
        }
        self.current.set(index);
        self.mark(index, "active");
    }

    fn detail(&self, index: usize, text: &str) {
        if let Some(step) = self.steps.get(index) {
            step.detail.set_text(text);
        }
    }

    fn stage(&self, stage: Stage) {
        match (self.origin, stage) {
            (Origin::Save, Stage::BackingUpChannel { done, total, .. }) => {
                self.advance(0);
                self.detail(
                    0,
                    &trf(
                        "{done} of {total}",
                        &[("done", &done.to_string()), ("total", &total.to_string())],
                    ),
                );
            }
            (Origin::Restore, Stage::BackingUpTemp) => self.advance(0),
            (
                Origin::Save | Origin::Restore,
                Stage::EditorMode
                | Stage::Writing { .. }
                | Stage::Verifying { .. }
                | Stage::Rewriting { .. },
            ) => {
                if self.current.get() < 2 {
                    self.advance(1);
                }
            }
            (Origin::Save | Origin::Restore, Stage::PreparingStore { channel }) => self.detail(
                self.current.get(),
                &trf(
                    "Waiting for the Katana before saving to {channel}…",
                    &[("channel", channel.label())],
                ),
            ),
            (Origin::Save | Origin::Restore, Stage::StoringChannel { .. }) => self.advance(2),
            (Origin::Save | Origin::Restore, Stage::CheckingChannel { done, total, .. }) => {
                self.advance(3);
                self.detail(
                    3,
                    &trf(
                        "{done} of {total}",
                        &[("done", &done.to_string()), ("total", &total.to_string())],
                    ),
                );
            }
            (Origin::Check, Stage::CheckingChannel { done, total, .. }) => self.detail(
                0,
                &trf(
                    "{done} of {total}",
                    &[("done", &done.to_string()), ("total", &total.to_string())],
                ),
            ),
            _ => {}
        }
    }

    fn close(&self) {
        self.dialog.set_can_close(true);
        self.dialog.force_close();
    }
}

fn step_row(name: &str) -> (gtk::Box, Step) {
    let mark = gtk::Stack::builder().hhomogeneous(true).build();
    mark.add_named(
        &gtk::Label::builder()
            .label("○")
            .css_classes(["dim-label"])
            .build(),
        Some("pending"),
    );
    mark.add_named(&adw::Spinner::new(), Some("active"));
    mark.add_named(
        &gtk::Image::from_icon_name("object-select-symbolic"),
        Some("done"),
    );
    mark.set_visible_child_name("pending");
    mark.set_size_request(16, 16);
    let text = gtk::Label::builder()
        .label(name)
        .xalign(0.0)
        .hexpand(true)
        .build();
    let detail = gtk::Label::builder()
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["dim-label", "status-label"])
        .build();
    let row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .build();
    row.append(&mark);
    row.append(&text);
    row.append(&detail);
    (row, Step { mark, detail })
}

fn cancel_button(ui: &Rc<Ui>, origin: Origin) -> gtk::Button {
    let cancel = gtk::Button::builder()
        .label(tr("Cancel"))
        .visible(origin == Origin::Save)
        .build();
    let cancel_ui = Rc::clone(ui);
    cancel.connect_clicked(move |button| {
        cancel_ui.cancel.store(true, Ordering::SeqCst);
        cancel_ui.save_cancelled.set(true);
        button.set_sensitive(false);
        tracing::info!("save to channel cancelled during the backup");
    });
    cancel
}

fn result_view(report: &StoreReport, origin: Origin) -> (String, String, Vec<Action>) {
    let pending = &report.pending;
    let channel = pending.channel;
    let label = channel.label();
    let key = pending.backup.clone();
    let sentence = check_sentence(channel, &report.check);
    let highlighted = report.check != StoredCheck::Saved;
    let show = Action::ShowBackup(key.clone());
    let check = Action::Check(pending.clone());
    let restore = Action::Restore {
        pending: pending.clone(),
        highlighted,
    };
    match (origin, &report.check) {
        (Origin::Save, StoredCheck::Unreadable(_)) => (
            tr("The Save Could Not Be Verified"),
            trf(
                "{channel} could not be read back after the save, the result is unknown. The previous content of {channel} is in the backup {file}.",
                &[("channel", label), ("file", &key)],
            ),
            vec![Action::Close, show, check, restore],
        ),
        (Origin::Save, StoredCheck::Unchanged) => (
            tr("The Katana Did Not Save the Sound"),
            format!("{}\n{}", sentence, trf("Backup: {file}", &[("file", &key)])),
            vec![
                Action::Close,
                show,
                check,
                Action::Restore {
                    pending: pending.clone(),
                    highlighted: false,
                },
            ],
        ),
        (Origin::Save, _) => (
            tr("The Stored Sound Does Not Match"),
            trf(
                "{channel} differs from the sound that was saved. The previous content of {channel} is in the backup {file}.",
                &[("channel", label), ("file", &key)],
            ),
            vec![Action::Close, show, check, restore],
        ),
        (Origin::Restore, _) => (
            tr("Restore Failed"),
            format!(
                "{}\n{}",
                sentence,
                trf(
                    "The backup {file} stays on this computer.",
                    &[("file", &key)]
                ),
            ),
            vec![Action::Close, show, check, restore],
        ),
        (Origin::Check, _) => (
            trf("Checked {channel}", &[("channel", label)]),
            format!("{}\n{}", sentence, trf("Backup: {file}", &[("file", &key)])),
            vec![Action::Close, show, check, restore],
        ),
    }
}

fn check_sentence(channel: Channel, check: &StoredCheck) -> String {
    let label = channel.label();
    match check {
        StoredCheck::Saved => trf(
            "{channel} now holds the new sound. The save went through.",
            &[("channel", label)],
        ),
        StoredCheck::Unchanged => trf(
            "{channel} is unchanged. Nothing was saved.",
            &[("channel", label)],
        ),
        StoredCheck::Unclear { .. } => trf(
            "{channel} matches neither the new sound nor the backup.",
            &[("channel", label)],
        ),
        StoredCheck::Unreadable(_) => trf(
            "{channel} could not be read, the result is unknown.",
            &[("channel", label)],
        ),
    }
}

impl Ui {
    pub(super) fn store_targets(&self) -> Vec<Channel> {
        let Some(profile) = self.profile() else {
            return Vec::new();
        };
        profile
            .channels
            .iter()
            .copied()
            .filter(|channel| profile.store_target(*channel).is_ok())
            .collect()
    }

    pub(super) fn save_target(&self) -> Option<Channel> {
        let playing = self.playing()?;
        let channel = self.model.borrow().channel?;
        (playing != Playing::Stored && self.store_targets().contains(&channel)).then_some(channel)
    }

    fn channel_to_save(&self) -> Option<Channel> {
        let free =
            self.can_write() && !self.is_blocked() && self.model.borrow().interrupted.is_none();
        self.save_target().filter(|_| free)
    }

    pub(super) fn refresh_save_action(&self) {
        if let Some(action) = self
            .window
            .lookup_action("save-to-channel")
            .and_then(|action| action.downcast::<gio::SimpleAction>().ok())
        {
            action.set_enabled(self.channel_to_save().is_some());
        }
    }

    pub(super) fn save_to_channel(self: &Rc<Self>) {
        if self.window.visible_dialog().is_some() {
            return;
        }
        let Some((channel, sound)) = self.channel_to_save().zip(self.image_with_unsent_edits())
        else {
            return;
        };
        let row = self.model.borrow().row_of(&sound);
        if row == Some(Playing::Stored) {
            tracing::info!(%channel, "the last edit brings back the stored sound, nothing to save");
            return;
        }
        let name = self.model.borrow().name_playing(&sound);
        if validate_patch_name(&name).is_err() {
            self.refuse_name(channel, &name);
            return;
        }
        tracing::info!(%channel, %name, "save to channel requested");
        self.cancel.store(false, Ordering::SeqCst);
        self.save_cancelled.set(false);
        self.closing.set(false);
        let shown = if name.is_empty() {
            tr("(no name)")
        } else {
            name
        };
        let title = trf(
            "Saving to {channel} – “{name}”",
            &[("channel", channel.label()), ("name", &shown)],
        );
        let progress = Progress::new(self, Origin::Save, channel, &title);
        *progress.wanted.borrow_mut() = Some(sound);
        *self.progress.borrow_mut() = Some(progress);
        self.flush_writes_now();
        self.start_requested_save();
    }

    fn refuse_name(&self, channel: Channel, name: &str) {
        tracing::warn!(%channel, %name, "the amp cannot show this name, nothing sent");
        let label = channel.label();
        dialogs::show_error(
            &self.window,
            &trf("Could not save to {channel}", &[("channel", label)]),
            &trf(
                "The Katana cannot show the name “{name}”. A name has up to 16 letters without accents, digits, spaces and ASCII symbols except ~.\nThe channel was not changed. Rename the preset, or save the sound as a new preset, and try again.",
                &[("name", name)],
            ),
        );
    }

    fn requested_save(&self) -> Option<Channel> {
        self.progress
            .borrow()
            .as_ref()
            .filter(|progress| progress.wanted.borrow().is_some())
            .map(|progress| progress.channel)
    }

    pub(super) fn start_requested_save(self: &Rc<Self>) {
        if !self.jobs.borrow().is_empty() {
            return;
        }
        let Some((channel, wanted)) = self.progress.borrow().as_ref().and_then(|progress| {
            let wanted = progress.wanted.borrow_mut().take()?;
            Some((progress.channel, wanted))
        }) else {
            return;
        };
        if self.save_cancelled.get() {
            self.on_save_cancelled(channel);
            return;
        }
        if self.model.borrow().channel != Some(channel) {
            self.on_save_overtaken(channel);
            return;
        }
        let shown = self.model.borrow().image.clone();
        let Some(confirmed) = shown.filter(|_| self.can_write()) else {
            self.abandon_save(&tr("Saving is not possible right now, nothing was written"));
            return;
        };
        if !self.plays_tone(&wanted) {
            tracing::warn!(%channel, "the sound read back is not the one the save was asked for");
            self.on_store_job_failed(channel, None, &EngineError::SoundChanged);
            return;
        }
        self.settle();
        let (row, change) = {
            let model = self.model.borrow();
            let row = model.playing();
            let baseline = model
                .baseline
                .clone()
                .filter(|_| row == Some(Playing::Temp));
            let change = baseline.map(|baseline| Temp {
                image: confirmed.clone(),
                baseline,
                source: model.source.clone(),
            });
            (row, change)
        };
        if let Some(progress) = self.progress.borrow().as_ref() {
            *progress.change.borrow_mut() = change;
        }
        let name = self.model.borrow().name_playing(&confirmed);
        tracing::info!(%channel, %name, ?row, "save to channel confirmed");
        self.send(
            Command::BackupChannel {
                channel,
                stamp: Self::timestamp(),
            },
            Job::BackupChannel {
                channel,
                name,
                confirmed,
            },
        );
    }

    pub(super) fn on_store_overtaken(self: &Rc<Self>, job: Option<&Job>) {
        self.model.borrow_mut().storing = None;
        match job {
            Some(Job::BackupChannel { channel, .. } | Job::StoreChannel(channel)) => {
                self.on_save_overtaken(*channel);
            }
            Some(Job::RestoreChannel(channel)) => self.on_restore_overtaken(*channel),
            _ => {
                if let Some(channel) = self.requested_save() {
                    self.on_save_overtaken(channel);
                }
            }
        }
    }

    fn on_save_overtaken(&self, channel: Channel) {
        self.abandon_save(&trf(
            "The channel changed on the Katana, nothing was saved to {channel}",
            &[("channel", channel.label())],
        ));
    }

    fn on_restore_overtaken(self: &Rc<Self>, channel: Channel) {
        let pending = self
            .progress
            .borrow()
            .as_ref()
            .and_then(|progress| progress.pending.take());
        let mut actions = vec![Action::Close];
        if let Some(pending) = pending {
            actions.push(Action::ShowBackup(pending.backup.clone()));
            actions.push(Action::Restore {
                pending,
                highlighted: false,
            });
        }
        self.progress_result(
            &tr("Restore Failed"),
            &trf(
                "The channel changed on the Katana before {channel} was restored. {channel} was not changed and keeps the saved sound.",
                &[("channel", channel.label())],
            ),
            actions,
        );
    }

    fn on_save_cancelled(&self, channel: Channel) {
        self.abandon_save(&trf(
            "Save to {channel} cancelled, nothing was written",
            &[("channel", channel.label())],
        ));
    }

    fn abandon_save(&self, reason: &str) {
        tracing::info!(reason, "save to channel abandoned");
        self.close_progress();
        self.toast(reason);
    }

    pub(super) fn on_store_event(self: &Rc<Self>, job: Option<&Job>, event: Event) {
        match event {
            Event::StoredName { channel, name } => self.remember_name(channel, name),
            Event::ChannelBackedUp { channel, key, name } => {
                self.on_channel_backed_up(job, channel, key, &name);
            }
            Event::StoreStarted(pending) => self.on_store_started(pending),
            Event::ChannelStored(report) => self.on_store_report(&report, Origin::Save),
            Event::ChannelChecked(report) => self.on_store_report(&report, Origin::Check),
            Event::ChannelRestored(report) => self.on_store_report(&report, Origin::Restore),
            other => tracing::debug!(event = ?other, "not a channel store event"),
        }
    }

    pub(super) fn on_channel_backed_up(
        self: &Rc<Self>,
        job: Option<&Job>,
        channel: Channel,
        key: String,
        stored_name: &str,
    ) {
        tracing::info!(%channel, %key, stored = %stored_name, "channel backed up");
        let Some(Job::BackupChannel {
            name, confirmed, ..
        }) = job
        else {
            return;
        };
        if let Some(progress) = self.progress.borrow().as_ref() {
            *progress.backup.borrow_mut() = Some(key.clone());
        }
        if self.save_cancelled.get() {
            self.on_save_cancelled(channel);
            return;
        }
        if self.model.borrow().channel != Some(channel) {
            self.on_save_overtaken(channel);
            return;
        }
        if !self.can_write() {
            self.abandon_save(&tr("Saving is not possible right now, nothing was written"));
            return;
        }
        if let Some(progress) = self.progress.borrow().as_ref() {
            progress.advance(1);
        }
        self.send(
            Command::StoreToChannel {
                channel,
                name: name.clone(),
                backup: key,
                confirmed: confirmed.clone(),
            },
            Job::StoreChannel(channel),
        );
    }

    pub(super) fn on_store_started(&self, pending: PendingStore) {
        tracing::info!(channel = %pending.channel, backup = %pending.backup, "store started");
        if let Some(progress) = self.progress.borrow().as_ref() {
            *progress.pending.borrow_mut() = Some(pending.clone());
            *progress.backup.borrow_mut() = Some(pending.backup.clone());
            progress.cancel.set_visible(false);
            progress.advance(1);
        }
        self.model.borrow_mut().storing = Some(pending);
    }

    pub(super) fn show_store_stage(&self, stage: Stage) {
        if let Some(progress) = self.progress.borrow().as_ref()
            && progress.wanted.borrow().is_none()
        {
            progress.stage(stage);
        }
    }

    fn close_progress(&self) {
        let progress = self.progress.borrow_mut().take();
        if let Some(progress) = progress {
            progress.close();
        }
        let result = self.store_result.borrow_mut().take();
        if let Some(result) = result {
            result.force_close();
        }
    }

    fn progress_result(self: &Rc<Self>, title: &str, body: &str, actions: Vec<Action>) {
        self.close_progress();
        self.present_result(StoreResult {
            title: title.to_owned(),
            body: body.to_owned(),
            actions,
        });
    }

    fn present_result(self: &Rc<Self>, result: StoreResult) {
        let dialog = adw::AlertDialog::new(Some(&result.title), Some(&result.body));
        for action in &result.actions {
            let response = action.response();
            dialog.add_response(response, &action.label());
            dialog.set_response_appearance(response, action.appearance());
        }
        dialog.set_default_response(Some(Action::Close.response()));
        dialog.set_close_response(Action::Close.response());
        let ui = Rc::downgrade(self);
        dialog.connect_response(None, move |dialog, response| {
            if let Some(ui) = ui.upgrade() {
                ui.on_result_response(dialog, response, &result);
            }
        });
        *self.store_result.borrow_mut() = Some(dialog.clone());
        dialog.present(Some(&self.window));
    }

    fn on_result_response(
        self: &Rc<Self>,
        dialog: &adw::AlertDialog,
        response: &str,
        result: &StoreResult,
    ) {
        self.store_result
            .borrow_mut()
            .take_if(|shown| &*shown == dialog);
        let chosen = result
            .actions
            .iter()
            .find(|action| action.response() == response);
        match chosen {
            Some(Action::ShowBackup(key)) => {
                self.show_backup(key);
                self.present_result(result.clone());
            }
            Some(Action::Check(pending)) => {
                if self.can_write() && !self.is_busy() {
                    self.check_channel(pending.clone());
                } else {
                    self.toast(&tr("Connect the Katana first"));
                    self.present_result(result.clone());
                }
            }
            Some(Action::Restore { pending, .. }) => {
                self.confirm_restore(pending.clone(), result.clone());
            }
            Some(Action::Close) | None => {}
        }
    }

    fn adopt_store_report(self: &Rc<Self>, report: &StoreReport, origin: Origin) {
        let channel = report.pending.channel;
        let intended = &report.pending.intended;
        let saved = report.check == StoredCheck::Saved;
        let current = self.model.borrow().channel == Some(channel);
        if saved {
            self.remember_name(channel, intended.name());
        }
        match origin {
            Origin::Save | Origin::Restore if saved && current => {
                self.set_image(intended.clone());
                self.start_from_stored(Some(intended.clone()));
            }
            Origin::Save => self.adopt_unsaved_sound(intended),
            Origin::Restore => self.adopt_image(intended.clone()),
            Origin::Check if saved && current => self.adopt_checked_sound(intended),
            Origin::Check => {}
        }
        if saved && current {
            self.compare_waiting_with(intended);
        }
    }

    fn adopt_unsaved_sound(&self, intended: &PatchImage) {
        let playing = self.model.borrow().playing();
        match playing {
            Some(Playing::Preset(key)) => self.start_from_preset(key, intended.clone()),
            _ => self.adopt_image(intended.clone()),
        }
    }

    fn compare_waiting_with(&self, stored: &PatchImage) {
        if let Some(waiting) = self.model.borrow_mut().waiting.as_mut()
            && waiting.source == Source::Stored
        {
            waiting.baseline = stored.clone();
        }
    }

    fn adopt_checked_sound(&self, stored: &PatchImage) {
        let mut borrowed = self.model.borrow_mut();
        let model = &mut *borrowed;
        model.stored = Some(stored.clone());
        let plays = model
            .image
            .as_ref()
            .is_some_and(|image| !editable_differs(model.profile(), image, stored));
        if plays || model.source == Source::Stored {
            model.baseline = Some(stored.clone());
            model.source = Source::Stored;
        }
    }

    pub(super) fn on_store_report(self: &Rc<Self>, report: &StoreReport, origin: Origin) {
        let pending = report.pending.clone();
        let channel = pending.channel;
        let label = channel.label();
        let key = pending.backup.clone();
        self.model.borrow_mut().storing = None;
        let resolved = self
            .model
            .borrow()
            .interrupted
            .as_ref()
            .filter(|interrupted| interrupted.channel == channel)
            .is_some_and(|interrupted| match origin {
                Origin::Check => {
                    interrupted.backup == key && !matches!(report.check, StoredCheck::Unreadable(_))
                }
                Origin::Restore => report.is_verified(),
                Origin::Save => false,
            });
        if resolved {
            tracing::info!(%channel, "interrupted save resolved");
            self.model.borrow_mut().interrupted = None;
            self.dismiss_latest_toast();
        }
        self.adopt_store_report(report, origin);
        if report.is_verified() && origin == Origin::Save {
            let change = self
                .progress
                .borrow()
                .as_ref()
                .and_then(|progress| progress.change.take());
            self.close_progress();
            self.show_saved(pending, change);
            self.refresh_all();
            return;
        }
        if report.is_verified() {
            self.close_progress();
            if origin == Origin::Restore {
                self.announce(&trf(
                    "{channel} restored from backup and verified",
                    &[("channel", label)],
                ));
            } else {
                self.show_checked(label, &key);
            }
            self.refresh_all();
            return;
        }
        let (title, body, actions) = result_view(report, origin);
        self.progress_result(&title, &body, actions);
        self.refresh_all();
    }

    fn show_checked(&self, label: &str, backup: &str) {
        let text = trf("Saved to {channel} and verified", &[("channel", label)]);
        let toast = adw::Toast::builder()
            .title(&text)
            .use_markup(false)
            .button_label(tr("Show Backup"))
            .action_name("win.show-backup")
            .action_target(&backup.to_variant())
            .timeout(10)
            .build();
        self.replace_toast(toast);
        self.announce(&text);
    }

    fn show_saved(self: &Rc<Self>, pending: PendingStore, temp: Option<Temp>) {
        let channel = pending.channel;
        tracing::info!(
            %channel,
            backup = %pending.backup,
            change = temp.is_some(),
            "sound saved to the channel"
        );
        let text = trf("Saved to {channel}", &[("channel", channel.label())]);
        self.announce(&text);
        if self.model.borrow().channel == Some(channel) {
            self.offer_undo(&text, Undo::Save { pending, temp });
        } else {
            self.toast(&text);
        }
    }

    pub(super) fn on_store_failed(self: &Rc<Self>, job: Option<&Job>, error: &EngineError) -> bool {
        let gone = error.is_disconnect();
        let text = report::chain(error);
        match job {
            Some(Job::ReadStoredName(channel)) => {
                tracing::warn!(%channel, error = %text, "stored name not read");
                true
            }
            Some(Job::WriteParams) => {
                let Some(channel) = self.requested_save() else {
                    return false;
                };
                if gone {
                    self.on_store_job_failed(channel, job, error);
                    return false;
                }
                self.keep_unsent_edits();
                self.drop_pending_writes("write failed");
                self.progress_result(
                    &trf(
                        "Could not save to {channel}",
                        &[("channel", channel.label())],
                    ),
                    &trf(
                        "The last change could not be written: {error}\nThe channel was not changed.",
                        &[("error", &text)],
                    ),
                    vec![Action::Close],
                );
                self.send(Command::ReadTemp, Job::ReadTemp);
                true
            }
            Some(Job::BackupChannel { channel, .. } | Job::StoreChannel(channel))
                if matches!(error, EngineError::Cancelled) =>
            {
                self.on_save_cancelled(*channel);
                true
            }
            Some(Job::BackupChannel { channel, .. }) => {
                let label = channel.label();
                if gone {
                    self.progress_result(
                        &tr("Connection Lost"),
                        &trf(
                            "The connection was lost while backing up {channel}. Nothing was changed.",
                            &[("channel", label)],
                        ),
                        vec![Action::Close],
                    );
                } else {
                    self.progress_result(
                        &trf("Could not back up {channel}", &[("channel", label)]),
                        &trf(
                            "Nothing was changed, the channel was not written: {error}",
                            &[("error", &text)],
                        ),
                        vec![Action::Close],
                    );
                }
                !gone
            }
            Some(Job::StoreChannel(channel) | Job::RestoreChannel(channel)) => {
                self.on_store_job_failed(*channel, job, error);
                !gone
            }
            Some(Job::CheckChannel(channel)) => {
                let pending = self
                    .progress
                    .borrow()
                    .as_ref()
                    .and_then(|progress| progress.pending.borrow().clone())
                    .or_else(|| self.model.borrow().interrupted.clone());
                let label = channel.label();
                let mut actions = vec![Action::Close];
                let mut body = trf(
                    "{channel} could not be read, the result is unknown.",
                    &[("channel", label)],
                );
                if let Some(pending) = pending {
                    body.push('\n');
                    body.push_str(&trf("Backup: {file}", &[("file", &pending.backup)]));
                    actions.push(Action::ShowBackup(pending.backup.clone()));
                    if !gone {
                        actions.push(Action::Check(pending.clone()));
                        actions.push(Action::Restore {
                            pending,
                            highlighted: true,
                        });
                    }
                }
                body.push('\n');
                body.push_str(&text);
                self.progress_result(
                    &trf("Checked {channel}", &[("channel", label)]),
                    &body,
                    actions,
                );
                !gone
            }
            _ => false,
        }
    }

    fn on_store_job_failed(
        self: &Rc<Self>,
        channel: Channel,
        job: Option<&Job>,
        error: &EngineError,
    ) {
        if matches!(error, EngineError::SoundChanged) && self.channel() != Some(channel) {
            self.on_save_overtaken(channel);
            return;
        }
        let gone = error.is_disconnect();
        let restoring = matches!(job, Some(Job::RestoreChannel(_)));
        let label = channel.label();
        let text = report::chain(error);
        let pending = self.model.borrow_mut().storing.take();
        let backup = self
            .progress
            .borrow()
            .as_ref()
            .and_then(|progress| progress.backup.borrow().clone());
        match pending {
            Some(pending) if gone => {
                let file = pending.backup.clone();
                self.model.borrow_mut().interrupted = Some(pending);
                self.progress_result(
                    &tr("Connection Lost"),
                    &trf(
                        "The connection was lost while saving to {channel}. The result is unknown. The backup {file} is kept.",
                        &[("channel", label), ("file", &file)],
                    ),
                    vec![Action::Close, Action::ShowBackup(file.clone())],
                );
                let toast = adw::Toast::builder()
                    .title(trf(
                        "Interrupted save to {channel}, the result is unknown",
                        &[("channel", label)],
                    ))
                    .use_markup(false)
                    .timeout(0)
                    .build();
                self.replace_toast(toast);
            }
            Some(pending) => {
                let file = pending.backup.clone();
                let title = if restoring {
                    tr("Restore Failed")
                } else {
                    tr("Save Failed")
                };
                self.progress_result(
                    &title,
                    &trf(
                        "{error}\nThe result is unknown. The backup {file} is kept.",
                        &[("error", &text), ("file", &file)],
                    ),
                    vec![
                        Action::Close,
                        Action::ShowBackup(file),
                        Action::Check(pending.clone()),
                        Action::Restore {
                            pending,
                            highlighted: true,
                        },
                    ],
                );
                self.send(Command::ReadTemp, Job::ReadTemp);
            }
            None => {
                let title = if restoring {
                    tr("Restore Failed")
                } else if gone {
                    tr("Connection Lost")
                } else {
                    trf("Could not save to {channel}", &[("channel", label)])
                };
                let body = if gone {
                    trf(
                        "The connection was lost before {channel} was written. The channel was not changed.",
                        &[("channel", label)],
                    )
                } else {
                    trf("The channel was not written: {error}", &[("error", &text)])
                };
                let mut actions = vec![Action::Close];
                if let Some(file) = backup {
                    actions.push(Action::ShowBackup(file));
                }
                self.progress_result(&title, &body, actions);
                if !gone {
                    self.send(Command::ReadTemp, Job::ReadTemp);
                }
            }
        }
        self.refresh_all();
    }

    pub(super) fn check_interrupted_save(self: &Rc<Self>) {
        let pending = self.model.borrow().interrupted.clone();
        if let Some(pending) = pending {
            tracing::info!(channel = %pending.channel, "checking the interrupted save after reconnecting");
            self.check_channel(pending);
        }
    }

    fn check_channel(self: &Rc<Self>, pending: PendingStore) {
        self.close_progress();
        let channel = pending.channel;
        let title = trf("Checking {channel}", &[("channel", channel.label())]);
        let progress = Progress::new(self, Origin::Check, channel, &title);
        *progress.pending.borrow_mut() = Some(pending.clone());
        *progress.backup.borrow_mut() = Some(pending.backup.clone());
        *self.progress.borrow_mut() = Some(progress);
        self.send(Command::CheckChannel(pending), Job::CheckChannel(channel));
    }

    fn confirm_restore(self: &Rc<Self>, pending: PendingStore, result: StoreResult) {
        let label = pending.channel.label();
        let dialog = adw::AlertDialog::new(
            Some(&trf(
                "Restore {channel} from Backup?",
                &[("channel", label)],
            )),
            Some(&trf(
                "{channel} gets the sound from {file} back. The current sound is replaced by the backup; it is backed up first.",
                &[("channel", label), ("file", &pending.backup)],
            )),
        );
        let restore_label = trf("Restore {channel}", &[("channel", label)]);
        dialog.add_responses(&[("cancel", &tr("Cancel")), ("restore", &restore_label)]);
        dialog.set_response_appearance("restore", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let ui = Rc::downgrade(self);
        dialog.connect_response(None, move |_, response| {
            let Some(ui) = ui.upgrade() else {
                return;
            };
            if response != "restore" || !ui.start_restore(pending.clone()) {
                ui.present_result(result.clone());
            }
        });
        dialog.present(Some(&self.window));
    }

    pub(super) fn start_restore(self: &Rc<Self>, pending: PendingStore) -> bool {
        if !self.can_play() {
            self.toast(&tr("Saving is not possible right now, nothing was written"));
            return false;
        }
        let channel = pending.channel;
        tracing::info!(%channel, backup = %pending.backup, "restore from backup confirmed");
        self.set_temp_aside();
        self.flush_writes_now();
        self.close_progress();
        let title = trf(
            "Restoring {channel} from Backup",
            &[("channel", channel.label())],
        );
        let progress = Progress::new(self, Origin::Restore, channel, &title);
        *progress.backup.borrow_mut() = Some(pending.backup.clone());
        *progress.pending.borrow_mut() = Some(pending.clone());
        *self.progress.borrow_mut() = Some(progress);
        self.send(
            Command::RestoreChannel {
                channel,
                backup: pending.backup,
                stamp: Self::timestamp(),
            },
            Job::RestoreChannel(channel),
        );
        true
    }

    pub(super) fn show_backup(&self, key: &str) {
        if ampghost_store::validate_key(key).is_err() {
            return;
        }
        let path = self.backups_dir.join(key);
        tracing::info!(path = %path.display(), "showing backup");
        let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(&path)));
        let toasts = self.toasts.clone();
        launcher.open_containing_folder(
            Some(&self.window),
            gio::Cancellable::NONE,
            move |result: Result<(), glib::Error>| {
                if let Err(error) = result {
                    tracing::warn!(%error, "could not show the backup");
                    toasts.add_toast(adw::Toast::new(&trf(
                        "Could not show the backup: {error}",
                        &[("error", &error.to_string())],
                    )));
                }
            },
        );
    }
}

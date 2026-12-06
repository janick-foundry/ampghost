use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use adw::prelude::*;
use ampghost_engine::{Command, EngineError, Event, PendingStore, Stage, StoreReport, StoredCheck};
use ampghost_protocol::{Channel, PatchImage};
use gtk::{gio, glib};

use crate::dialogs;
use crate::i18n::{tr, trf};
use crate::jobs::Job;
use crate::report;

use super::Ui;
use super::model::editable_differs;

const SAVE_TARGETS_PER_ROW: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    Save,
    Check,
    Restore,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum NameState {
    Loading,
    Known(String),
    Failed,
}

struct SaveState {
    dialog: adw::AlertDialog,
    selected: Cell<Option<Channel>>,
    names: RefCell<BTreeMap<Channel, NameState>>,
    stored: gtk::Label,
    retry: gtk::Button,
    name_ok: Cell<bool>,
}

impl SaveState {
    fn ready(&self) -> Option<Channel> {
        self.selected
            .get()
            .filter(|channel| matches!(self.names.borrow().get(channel), Some(NameState::Known(_))))
    }

    fn sync(&self) {
        let choice = self.selected.get();
        let state = choice.and_then(|channel| self.names.borrow().get(&channel).cloned());
        let (text, failed) = match (choice, state) {
            (None, _) => (tr("Choose a channel to save to."), false),
            (Some(_), None | Some(NameState::Loading)) => (tr("Loading…"), false),
            (Some(_), Some(NameState::Known(name))) => {
                let name = name.trim_end().to_owned();
                let shown = if name.is_empty() {
                    tr("(no name)")
                } else {
                    name
                };
                (trf("Replaces: {name}", &[("name", &shown)]), false)
            }
            (Some(_), Some(NameState::Failed)) => (tr("Could not read the channel name."), true),
        };
        self.stored.set_text(&text);
        self.retry.set_visible(failed);
        let label = choice.map_or_else(
            || tr("Save"),
            |channel| trf("Save to {channel}", &[("channel", channel.label())]),
        );
        self.dialog.set_response_label("save", &label);
        self.dialog
            .set_response_enabled("save", self.ready().is_some() && self.name_ok.get());
    }
}

pub(super) struct SaveDialog {
    state: Rc<SaveState>,
}

impl SaveDialog {
    fn set_name(&self, channel: Channel, state: NameState) {
        self.state.names.borrow_mut().insert(channel, state);
        self.state.sync();
    }
}

fn save_alert() -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(
        Some(&tr("Save to Channel")),
        Some(&tr(
            "Saves the current sound to the selected channel on your Katana. The previous sound is backed up first, so you can always restore it.",
        )),
    );
    dialog.set_prefer_wide_layout(true);
    dialog.add_responses(&[("cancel", &tr("Cancel")), ("save", &tr("Save"))]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    dialog
}

fn save_content(
    entry: &gtk::Entry,
    hint: &gtk::Label,
    row: &gtk::Box,
    note: Option<String>,
    state: &SaveState,
) -> gtk::Box {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .build();
    let heading = |text: &str| {
        gtk::Label::builder()
            .label(text)
            .xalign(0.0)
            .margin_top(6)
            .css_classes(["heading"])
            .build()
    };
    content.append(&heading(&tr("Name")));
    content.append(entry);
    content.append(hint);
    content.append(&heading(&tr("Channel")));
    content.append(row);
    if let Some(note) = note {
        content.append(
            &gtk::Label::builder()
                .label(&note)
                .xalign(0.0)
                .css_classes(["caption", "dim-label"])
                .build(),
        );
    }
    content.append(&state.stored);
    content.append(&state.retry);
    content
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
    current: Cell<usize>,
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
            current: Cell::new(0),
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
        if index > 0 {
            self.cancel.set_visible(false);
        }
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
            (
                Origin::Save | Origin::Restore,
                Stage::PreparingStore { .. } | Stage::StoringChannel { .. },
            ) => self.advance(2),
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
    fn store_targets(&self) -> Vec<Channel> {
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

    fn can_save_to_channel(&self) -> bool {
        self.can_write()
            && !self.is_busy()
            && self.model.borrow().interrupted.is_none()
            && self.profile().is_some()
            && !self.store_targets().is_empty()
    }

    pub(super) fn refresh_save_action(&self, writable: bool, busy: bool) {
        let interrupted = self.model.borrow().interrupted.is_some();
        let enabled = writable && !busy && !interrupted && self.profile().is_some();
        if let Some(action) = self
            .window
            .lookup_action("save-to-channel")
            .and_then(|action| action.downcast::<gio::SimpleAction>().ok())
        {
            action.set_enabled(enabled);
        }
        let tooltip = if !writable {
            tr("Connect the Katana first")
        } else if busy {
            tr("Wait for the current operation to finish")
        } else if interrupted {
            tr("Resolve the interrupted save first")
        } else {
            tr("Save the current sound to a channel on the Katana")
        };
        self.save_button.set_tooltip_text(Some(&tooltip));
        if !writable {
            self.close_save_dialog("the Katana is gone");
        }
    }

    pub(super) fn close_save_dialog(&self, reason: &str) -> bool {
        let open = self
            .save_dialog
            .borrow()
            .as_ref()
            .map(|dialog| dialog.state.dialog.clone());
        let Some(dialog) = open else {
            return false;
        };
        tracing::info!(reason, "closing the save dialog");
        dialog.force_close();
        true
    }

    pub(super) fn prompt_save_to_channel(self: &Rc<Self>) {
        if !self.can_save_to_channel() {
            return;
        }
        self.flush_writes_now();
        let (current_name, current_channel) = {
            let model = self.model.borrow();
            (
                model.image.as_ref().map_or_default(PatchImage::name),
                model.channel,
            )
        };
        let targets = self.store_targets();
        let preselected = current_channel.filter(|channel| targets.contains(channel));
        let dialog = save_alert();
        let state = Rc::new(SaveState {
            dialog: dialog.clone(),
            selected: Cell::new(None),
            names: RefCell::new(BTreeMap::new()),
            stored: gtk::Label::builder()
                .xalign(0.0)
                .wrap(true)
                .css_classes(["dim-label"])
                .build(),
            retry: gtk::Button::builder()
                .label(tr("Try Again"))
                .halign(gtk::Align::Start)
                .visible(false)
                .build(),
            name_ok: Cell::new(false),
        });
        let entry = dialogs::patch_name_entry(current_name.trim_end(), false);
        let hint = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["caption", "dim-label"])
            .build();
        let (row, note, preselect) = self.target_row(&state, &targets, preselected);
        let retry_ui = Rc::clone(self);
        let retry_state = Rc::clone(&state);
        state.retry.connect_clicked(move |_| {
            if let Some(channel) = retry_state.selected.get() {
                retry_ui.read_stored_name(channel, true);
            }
        });
        dialog.set_extra_child(Some(&save_content(&entry, &hint, &row, note, &state)));
        let entry_state = Rc::clone(&state);
        let check_entry = move |entry: &gtk::Entry| {
            entry_state
                .name_ok
                .set(dialogs::show_name_hint(entry, &hint));
            entry_state.sync();
        };
        check_entry(&entry);
        entry.connect_changed(check_entry);
        self.connect_save_response(&state, &entry);
        *self.save_dialog.borrow_mut() = Some(SaveDialog {
            state: Rc::clone(&state),
        });
        if let Some(button) = preselect.as_ref() {
            button.set_active(true);
        }
        state.sync();
        dialog.present(Some(&self.window));
        if let Some(button) = preselect {
            button.grab_focus();
        }
    }

    fn target_row(
        self: &Rc<Self>,
        state: &Rc<SaveState>,
        targets: &[Channel],
        preselected: Option<Channel>,
    ) -> (gtk::Box, Option<String>, Option<gtk::ToggleButton>) {
        let channels = self.profile().map_or(&[][..], |profile| profile.channels);
        let grid = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .halign(gtk::Align::Center)
            .build();
        let [bank_a, bank_b] = [
            channels
                .iter()
                .copied()
                .filter(|channel| {
                    matches!(
                        channel,
                        Channel::A1 | Channel::A2 | Channel::A3 | Channel::A4
                    )
                })
                .collect::<Vec<_>>(),
            channels
                .iter()
                .copied()
                .filter(|channel| {
                    matches!(
                        channel,
                        Channel::B1 | Channel::B2 | Channel::B3 | Channel::B4
                    )
                })
                .collect::<Vec<_>>(),
        ];
        let rows = if bank_a.len() + bank_b.len() <= SAVE_TARGETS_PER_ROW {
            vec![[bank_a, bank_b].concat()]
        } else {
            vec![bank_a, bank_b]
        };
        let mut leader: Option<gtk::ToggleButton> = None;
        let mut preselect = None;
        let mut note = None;
        for channels in rows {
            if channels.is_empty() {
                continue;
            }
            let row = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .homogeneous(true)
                .css_classes(["linked", "channel-row", "save-target-row"])
                .build();
            for channel in channels {
                let button = gtk::ToggleButton::builder()
                    .label(channel.label())
                    .css_classes(["channel-button"])
                    .build();
                if targets.contains(&channel) {
                    if let Some(leader) = leader.as_ref() {
                        button.set_group(Some(leader));
                    } else {
                        leader = Some(button.clone());
                    }
                    button.set_tooltip_text(Some(&trf(
                        "Save to {channel}",
                        &[("channel", channel.label())],
                    )));
                    let toggle_ui = Rc::clone(self);
                    let toggle_state = Rc::clone(state);
                    button.connect_toggled(move |button| {
                        if button.is_active() {
                            toggle_state.selected.set(Some(channel));
                            toggle_ui.read_stored_name(channel, false);
                            toggle_state.sync();
                        }
                    });
                    if Some(channel) == preselected {
                        preselect = Some(button.clone());
                    }
                } else {
                    let text = trf("Cannot save to {channel}", &[("channel", channel.label())]);
                    button.set_sensitive(false);
                    button.set_focusable(false);
                    button.set_tooltip_text(Some(&text));
                    note.get_or_insert(text);
                }
                row.append(&button);
            }
            grid.append(&row);
        }
        (grid, note, preselect)
    }

    fn connect_save_response(self: &Rc<Self>, state: &Rc<SaveState>, entry: &gtk::Entry) {
        let response_ui = Rc::clone(self);
        let response_entry = entry.clone();
        let response_state = Rc::clone(state);
        state.dialog.connect_response(None, move |_, response| {
            response_ui.save_dialog.borrow_mut().take();
            if response != "save" {
                tracing::info!("save to channel dismissed, nothing sent");
                return;
            }
            let text = response_entry.text();
            let name = text.trim_end().to_owned();
            if let Some(channel) = response_state.ready()
                && ampghost_protocol::validate_patch_name(&name).is_ok()
            {
                response_ui.start_save(channel, name);
            }
        });
        let closed_ui = Rc::clone(self);
        state.dialog.connect_closed(move |_| {
            closed_ui.save_dialog.borrow_mut().take();
        });
    }

    fn read_stored_name(self: &Rc<Self>, channel: Channel, again: bool) {
        let state = self
            .save_dialog
            .borrow()
            .as_ref()
            .and_then(|dialog| dialog.state.names.borrow().get(&channel).cloned());
        let wanted = match state {
            None => true,
            Some(NameState::Failed) => again,
            Some(NameState::Loading | NameState::Known(_)) => false,
        };
        if !wanted {
            return;
        }
        if let Some(dialog) = self.save_dialog.borrow().as_ref() {
            dialog
                .state
                .names
                .borrow_mut()
                .insert(channel, NameState::Loading);
        }
        self.send(
            Command::ReadStoredName(channel),
            Job::ReadStoredName(channel),
        );
    }

    pub(super) fn on_store_event(self: &Rc<Self>, job: Option<&Job>, event: Event) {
        match event {
            Event::StoredName { channel, name } => self.on_stored_name(channel, Ok(name)),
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

    pub(super) fn on_stored_name(&self, channel: Channel, name: Result<String, String>) {
        let state = match name {
            Ok(name) => NameState::Known(name),
            Err(error) => {
                tracing::warn!(%channel, %error, "stored name not read");
                NameState::Failed
            }
        };
        if let Some(dialog) = self.save_dialog.borrow().as_ref() {
            dialog.set_name(channel, state);
        }
    }

    fn start_save(self: &Rc<Self>, channel: Channel, name: String) {
        let shown = self.model.borrow().image.clone();
        let Some(confirmed) = shown.filter(|_| self.can_save_to_channel()) else {
            self.toast(&tr("Saving is not possible right now, nothing was written"));
            return;
        };
        tracing::info!(%channel, %name, "save to channel confirmed");
        self.cancel.store(false, Ordering::SeqCst);
        self.save_cancelled.set(false);
        let title = trf(
            "Saving to {channel} – “{name}”",
            &[("channel", channel.label()), ("name", &name)],
        );
        let progress = Progress::new(self, Origin::Save, channel, &title);
        *self.progress.borrow_mut() = Some(progress);
        let stamp = Self::timestamp();
        self.send(
            Command::BackupChannel { channel, stamp },
            Job::BackupChannel {
                channel,
                name,
                confirmed,
            },
        );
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
            self.close_progress();
            self.toast(&trf(
                "Save to {channel} cancelled, nothing was written",
                &[("channel", channel.label())],
            ));
            return;
        }
        if !self.can_write() {
            self.close_progress();
            self.toast(&tr("Saving is not possible right now, nothing was written"));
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
            progress.advance(1);
        }
        self.model.borrow_mut().storing = Some(pending);
    }

    pub(super) fn show_store_stage(&self, stage: Stage) {
        if let Some(progress) = self.progress.borrow().as_ref() {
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

    fn adopt_store_temp(&self, report: &StoreReport, origin: Origin) {
        let pending = &report.pending;
        let current = self.model.borrow().channel == Some(pending.channel);
        let saved = report.check == StoredCheck::Saved;
        match origin {
            Origin::Save | Origin::Restore => {
                if saved && current {
                    self.set_clean_image(pending.intended.clone());
                } else {
                    self.adopt_image(pending.intended.clone());
                }
            }
            Origin::Check => {
                let profile = self.profile();
                let mut model = self.model.borrow_mut();
                let same = model
                    .image
                    .as_ref()
                    .is_some_and(|image| !editable_differs(profile, image, &pending.intended));
                if saved && current && same {
                    let model = &mut *model;
                    model.baseline.clone_from(&model.image);
                }
            }
        }
    }

    pub(super) fn on_store_report(self: &Rc<Self>, report: &StoreReport, origin: Origin) {
        let pending = report.pending.clone();
        let channel = pending.channel;
        let label = channel.label();
        let key = pending.backup.clone();
        {
            let mut model = self.model.borrow_mut();
            model.storing = None;
            if origin == Origin::Check
                && !matches!(report.check, StoredCheck::Unreadable(_))
                && model.interrupted.as_ref().is_some_and(|interrupted| {
                    interrupted.channel == channel && interrupted.backup == key
                })
            {
                tracing::info!(%channel, "interrupted save resolved by reading the channel");
                model.interrupted = None;
            }
        }
        self.adopt_store_temp(report, origin);
        if report.is_verified() {
            self.close_progress();
            let text = if origin == Origin::Restore {
                trf(
                    "{channel} restored from backup and verified",
                    &[("channel", label)],
                )
            } else {
                trf("Saved to {channel} and verified", &[("channel", label)])
            };
            let toast = adw::Toast::builder()
                .title(&text)
                .use_markup(false)
                .button_label(tr("Show Backup"))
                .action_name("win.show-backup")
                .action_target(&key.to_variant())
                .timeout(10)
                .build();
            self.toasts.add_toast(toast);
            self.window
                .upcast_ref::<gtk::Widget>()
                .announce(&text, gtk::AccessibleAnnouncementPriority::Medium);
            self.refresh_all();
            return;
        }
        let (title, body, actions) = result_view(report, origin);
        self.progress_result(&title, &body, actions);
        self.refresh_all();
    }

    pub(super) fn on_store_failed(self: &Rc<Self>, job: Option<&Job>, error: &EngineError) -> bool {
        let gone = error.is_disconnect();
        let text = report::chain(error);
        match job {
            Some(Job::ReadStoredName(channel)) => {
                self.on_stored_name(*channel, Err(text));
                true
            }
            Some(Job::BackupChannel { channel, .. }) => {
                let label = channel.label();
                if matches!(error, EngineError::Cancelled) {
                    self.close_progress();
                    self.toast(&trf(
                        "Save to {channel} cancelled, nothing was written",
                        &[("channel", label)],
                    ));
                } else if gone {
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
                self.toasts.add_toast(toast);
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

    fn start_restore(self: &Rc<Self>, pending: PendingStore) -> bool {
        if !self.can_write() || self.is_busy() {
            self.toast(&tr("Saving is not possible right now, nothing was written"));
            return false;
        }
        let channel = pending.channel;
        tracing::info!(%channel, backup = %pending.backup, "restore from backup confirmed");
        self.flush_writes_now();
        self.close_progress();
        let title = trf(
            "Restoring {channel} from Backup",
            &[("channel", channel.label())],
        );
        let progress = Progress::new(self, Origin::Restore, channel, &title);
        *progress.backup.borrow_mut() = Some(pending.backup.clone());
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

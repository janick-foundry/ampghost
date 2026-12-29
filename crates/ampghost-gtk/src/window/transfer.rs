use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use ampghost_engine::{Command, EngineError, ImportedPreset, WriteOutcome};
use ampghost_protocol::PatchImage;
use ampghost_store::{FullBackup, TSL_MAX_PATCHES};
use anyhow::Result;
use gtk::{gio, glib};

use crate::add_presets;
use crate::dialogs::{self, Conflict, ImportChoice};
use crate::files::{self, ToneFile};
use crate::i18n::{tr, trf};
use crate::jobs::{FollowUp, Job};
use crate::library::{numbered_name, shown_name};
use crate::report;

use super::Ui;
use super::model::{Cleared, Playing, Trial};
use super::undo::Undo;

const SAVE_PANEL_ADDS_ENDING: bool = cfg!(target_os = "macos");

struct BatchItem {
    position: usize,
    image: PatchImage,
    name: String,
    note: Option<String>,
}

struct Planned {
    preset: ImportedPreset,
    tone: PatchImage,
}

#[derive(Default)]
struct Batch {
    pending: VecDeque<BatchItem>,
    planned: Vec<Planned>,
    taken: Vec<(String, Option<String>)>,
    total: usize,
    skipped: usize,
    failed: usize,
}

impl Batch {
    fn drop_planned(&mut self, name: &str) -> Option<String> {
        let position = self
            .planned
            .iter()
            .position(|planned| planned.preset.name.eq_ignore_ascii_case(name))?;
        self.planned.remove(position).preset.replace
    }

    fn plan(&mut self, item: BatchItem, replace: Option<String>) {
        let mut image = item.image.clone();
        if let Err(error) = image.set_name(&item.name) {
            tracing::warn!(name = %item.name, %error, "imported patch name rejected");
            self.failed += 1;
            return;
        }
        self.taken.push((item.name.clone(), None));
        self.planned.push(Planned {
            preset: ImportedPreset {
                name: item.name,
                image,
                note: item.note,
                replace,
            },
            tone: item.image,
        });
    }
}

pub(super) fn display_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

impl Ui {
    pub(super) fn timestamp() -> String {
        glib::DateTime::now_local()
            .and_then(|now| now.format("%Y%m%d-%H%M%S"))
            .map_or_else(|_| "now".to_owned(), |text| text.to_string())
    }

    pub(super) fn backup_then(&self, follow_up: FollowUp) -> String {
        let channel = self.channel();
        let reason = match follow_up {
            FollowUp::ApplyPreset { .. } => "preset",
            FollowUp::PlayTemp => "temp",
            FollowUp::SendTone { .. } => "import",
        };
        let key = format!("auto-before-{reason}-{}.syx", Self::timestamp());
        self.send(
            Command::BackupTemp {
                key: key.clone(),
                channel,
            },
            Job::Backup(follow_up),
        );
        key
    }

    pub(super) fn run_follow_up(&self, follow_up: FollowUp) {
        let channel = self.channel();
        match follow_up {
            FollowUp::ApplyPreset { key, name } => {
                self.send(
                    Command::ApplyPreset { key, channel },
                    Job::ApplyPreset(name),
                );
            }
            FollowUp::PlayTemp => self.write_waiting_temp(),
            FollowUp::SendTone { image, name } => {
                self.send(Command::WriteTemp { image, channel }, Job::SendTone(name));
            }
        }
    }

    pub(super) fn prompt_clear_sound(self: &Rc<Self>) {
        if !self.can_write() || self.is_busy() {
            return;
        }
        let ui = Rc::clone(self);
        dialogs::confirm_clear(&self.window, move || {
            if !ui.can_write() || ui.is_busy() {
                ui.toast(&tr("The amp is busy, try again"));
                return;
            }
            ui.set_temp_aside();
            ui.drop_pending_writes("clearing the sound");
            let channel = ui.channel();
            ui.send(Command::ClearTemp { channel }, Job::ClearSound);
        });
    }

    pub(super) fn on_cleared(self: &Rc<Self>, backup: String, image: PatchImage) {
        tracing::info!(%backup, "temp cleared");
        let cleared = self.count_as_cleared(backup, &image);
        self.on_temp_read(image);
        let title = tr("Sound cleared");
        self.announce(&title);
        if let Some(cleared) = cleared {
            self.offer_undo(&title, Undo::Clear(cleared));
        }
    }

    fn count_as_cleared(&self, backup: String, image: &PatchImage) -> Option<Cleared> {
        let mut model = self.model.borrow_mut();
        let cleared = Cleared {
            channel: model.channel?,
            backup,
            baseline: model.baseline.clone()?,
            source: model.source.clone(),
            waiting: model.waiting.clone(),
            replaced_by: image.clone(),
        };
        model.count_as_change_of_stored();
        if model.row_of(image) == Some(Playing::Temp) {
            model.waiting = None;
        }
        Some(cleared)
    }

    pub(super) fn restore_sound(&self, backup: String) {
        let channel = self.channel();
        self.send(
            Command::RestoreBackup {
                key: backup,
                channel,
            },
            Job::RestoreSound,
        );
    }

    pub(super) fn on_restored(&self, key: &str, outcome: WriteOutcome) {
        self.set_image(outcome.image);
        tracing::info!(%key, "restored to temp");
        self.announce(&tr("Put back the previous sound"));
    }

    pub(super) fn on_clear_failed(&self, job: &Job, error: &EngineError) {
        let reason = report::chain(error);
        let text = if *job == Job::ClearSound {
            trf("Could not clear the sound: {error}", &[("error", &reason)])
        } else {
            trf(
                "Could not put the sound back: {error}",
                &[("error", &reason)],
            )
        };
        self.on_play_failed(&text, error);
    }

    pub(super) fn file_filter(name: &str, suffix: &str) -> (gio::ListStore, gtk::FileFilter) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some(name));
        filter.add_suffix(suffix);
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        (filters, filter)
    }

    pub(super) fn save_dialog(
        self: &Rc<Self>,
        title: &str,
        name: &str,
        (kind, ending): (&str, &str),
        on_path: impl FnOnce(&Rc<Self>, PathBuf) + 'static,
    ) {
        let (filters, default) = Self::file_filter(kind, ending);
        let initial = if SAVE_PANEL_ADDS_ENDING {
            name.to_owned()
        } else {
            format!("{name}.{ending}")
        };
        let dialog = gtk::FileDialog::builder()
            .title(title)
            .modal(true)
            .initial_name(initial)
            .filters(&filters)
            .default_filter(&default)
            .build();
        let ui = Rc::clone(self);
        dialog.save(
            Some(&self.window),
            gio::Cancellable::NONE,
            move |result| match result.map(|file| file.path()) {
                Ok(Some(path)) => on_path(&ui, path),
                Ok(None) => ui.toast(&tr("Choose a local file")),
                Err(error) => tracing::debug!(%error, "save dialog closed"),
            },
        );
    }

    pub(super) fn run_blocking<T: Send + 'static>(
        self: &Rc<Self>,
        work: impl FnOnce() -> Result<T> + Send + 'static,
        done: impl FnOnce(&Rc<Self>, Result<T>) + 'static,
    ) {
        let ui = Rc::clone(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(work)
                .await
                .map_err(|_| anyhow::anyhow!("the file worker stopped unexpectedly"))
                .and_then(|result| result);
            done(&ui, result);
        });
    }

    pub(super) fn choose_backup_file(self: &Rc<Self>) {
        if !self.can_write() || self.is_busy() {
            return;
        }
        let stamp = glib::DateTime::now_local()
            .and_then(|now| now.format("%Y%m%d-%H%M"))
            .map_or_else(|_| "now".to_owned(), |text| text.to_string());
        self.save_dialog(
            &tr("Back Up Amp"),
            &format!("katana-backup-{stamp}"),
            (&tr("BOSS TONE STUDIO backup (.alb)"), "alb"),
            |ui, path| {
                if !ui.can_write() || ui.is_busy() {
                    ui.toast(&tr("The amp is busy, try again"));
                    return;
                }
                ui.flush_writes_now();
                ui.send(Command::ReadFullBackup, Job::BackupAmp(path));
            },
        );
    }

    pub(super) fn write_backup(self: &Rc<Self>, path: PathBuf, backup: FullBackup) {
        let target = path.clone();
        self.run_blocking(
            move || files::save_backup(&target, &backup),
            move |ui, result| match result {
                Ok(rows) => ui.toast(&trf(
                    "Amp backed up to {file} ({rows} stored patches)",
                    &[("file", &display_name(&path)), ("rows", &rows.to_string())],
                )),
                Err(error) => dialogs::show_error(
                    &ui.window,
                    &tr("Amp Backup Failed"),
                    &trf(
                        "The amp was read but the file could not be written: {error}",
                        &[("error", &format!("{error:#}"))],
                    ),
                ),
            },
        );
    }

    pub(super) fn choose_tone_file(self: &Rc<Self>) {
        let (filters, default) = Self::file_filter(&tr("BOSS TONE STUDIO liveset (.tsl)"), "tsl");
        let dialog = gtk::FileDialog::builder()
            .title(tr("Import Preset"))
            .modal(true)
            .filters(&filters)
            .default_filter(&default)
            .build();
        let ui = Rc::clone(self);
        let opened_from = self.window.visible_dialog();
        dialog.open(
            Some(&self.window),
            gio::Cancellable::NONE,
            move |result| match result {
                Ok(file) => {
                    if let Some(dialog) = opened_from {
                        dialog.close();
                    }
                    match file.path() {
                        Some(path) => ui.load_tone_file(path),
                        None => ui.toast(&tr("Choose a local file")),
                    }
                }
                Err(error) => tracing::debug!(%error, "open dialog closed"),
            },
        );
    }

    pub(super) fn open_tone_file(self: &Rc<Self>, file: &gio::File) {
        add_presets::close(&self.window);
        let Some(path) = file.path() else {
            self.toast(&tr("Choose a local file"));
            return;
        };
        tracing::info!(path = %path.display(), "file opened from outside");
        self.opened_file.replace(Some(path));
        self.import_opened_file();
    }

    pub(super) fn connect_opened_file(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.window.connect_visible_dialog_notify(move |_| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.import_opened_file();
                }
            });
        });
    }

    pub(super) fn import_opened_file(self: &Rc<Self>) {
        if !self.can_write()
            || self.is_busy()
            || self.window.visible_dialog().is_some()
            || self.model.borrow().trial != Trial::Idle
        {
            return;
        }
        let opened = self.opened_file.take();
        if let Some(path) = opened {
            self.load_tone_file(path);
        }
    }

    pub(super) fn load_tone_file(self: &Rc<Self>, path: PathBuf) {
        let Some(profile) = self.profile() else {
            self.toast(&tr("Connect the Katana first"));
            return;
        };
        let format = profile.format;
        let source = path.clone();
        self.run_blocking(
            move || files::load_tones(&source, format),
            move |ui, result| match result {
                Ok(file) if file.tones.is_empty() => ui.toast(&tr("The file holds no patches")),
                Ok(file) => ui.prompt_tone(file),
                Err(error) => dialogs::show_error(
                    &ui.window,
                    &tr("Cannot Import Preset"),
                    &trf(
                        "{file}: {error}",
                        &[
                            ("file", &display_name(&path)),
                            ("error", &format!("{error:#}")),
                        ],
                    ),
                ),
            },
        );
    }

    pub(super) fn prompt_tone(self: &Rc<Self>, file: ToneFile) {
        let tones: Rc<Vec<Option<(PatchImage, String)>>> = Rc::new(
            file.tones
                .iter()
                .map(|tone| {
                    tone.loaded
                        .as_ref()
                        .ok()
                        .map(|(image, _)| (image.clone(), tone.memo.clone()))
                })
                .collect(),
        );
        let try_ui = Rc::clone(self);
        let try_tones = Rc::clone(&tones);
        let choice_ui = Rc::clone(self);
        let cancel_ui = Rc::clone(self);
        let actions = dialogs::ImportActions {
            can_try: self.can_write(),
            on_try: Box::new(move |index| {
                if let Some(Some((image, _))) = try_tones.get(index) {
                    try_ui.try_tone(image.clone());
                }
            }),
            on_choice: Box::new(move |index, choice| match choice {
                ImportChoice::Save { name, note } => {
                    if let Some(Some((image, _))) = tones.get(index) {
                        choice_ui.save_imported(image.clone(), &name, note);
                    }
                }
                ImportChoice::SaveAll => choice_ui.save_all(&tones),
            }),
            on_cancel: Box::new(move || cancel_ui.cancel_trial()),
        };
        dialogs::import_preset(&self.window, file, actions);
    }

    fn try_tone(&self, image: PatchImage) {
        if !self.can_write() || self.is_busy() {
            self.toast(&tr("The amp is busy, try again"));
            return;
        }
        let name = image.name().trim().to_owned();
        let label = if name.is_empty() {
            tr("Imported preset")
        } else {
            name
        };
        let tried = matches!(self.model.borrow().trial, Trial::Tried(_));
        if tried {
            let channel = self.channel();
            self.send(Command::WriteTemp { image, channel }, Job::SendTone(label));
        } else {
            self.set_temp_aside();
            self.model.borrow_mut().trial = Trial::BackingUp;
            self.flush_writes_now();
            self.backup_then(FollowUp::SendTone { image, name: label });
        }
    }

    pub(super) fn on_backed_up(&self, job: Option<Job>, key: String) {
        let Some(Job::Backup(follow_up)) = job else {
            tracing::info!(%key, "temp backed up");
            return;
        };
        if matches!(follow_up, FollowUp::SendTone { .. }) {
            let mut model = self.model.borrow_mut();
            if model.trial != Trial::BackingUp {
                tracing::info!(%key, "the trial ended before the tone was sent");
                return;
            }
            model.trial = Trial::Tried(key);
        }
        self.run_follow_up(follow_up);
    }

    pub(super) fn cancel_trial(&self) {
        let trial = std::mem::take(&mut self.model.borrow_mut().trial);
        if let Trial::Tried(backup) = trial {
            self.restore_sound(backup);
        }
    }

    fn save_all(self: &Rc<Self>, tones: &[Option<(PatchImage, String)>]) {
        let taken = self
            .model
            .borrow()
            .presets
            .iter()
            .map(|entry| (shown_name(entry), Some(entry.key.clone())))
            .collect();
        let mut batch = Batch {
            total: tones.len(),
            taken,
            ..Batch::default()
        };
        for (position, tone) in tones.iter().enumerate() {
            let Some((image, memo)) = tone else {
                batch.failed += 1;
                continue;
            };
            let name = image.name().trim_end().to_owned();
            let name = if name.trim().is_empty() {
                trf(
                    "Imported {number}",
                    &[("number", &(position + 1).to_string())],
                )
            } else {
                name
            };
            batch.pending.push_back(BatchItem {
                position,
                image: image.clone(),
                name,
                note: (!memo.is_empty()).then(|| memo.clone()),
            });
        }
        self.continue_batch(batch);
    }

    fn continue_batch(self: &Rc<Self>, mut batch: Batch) {
        while let Some(item) = batch.pending.pop_front() {
            let clash = batch
                .taken
                .iter()
                .position(|(name, _)| name.eq_ignore_ascii_case(&item.name));
            let Some(clash) = clash else {
                batch.plan(item, None);
                continue;
            };
            let names: Vec<String> = batch.taken.iter().map(|(name, _)| name.clone()).collect();
            let numbered = numbered_name(&item.name, &names);
            let title = item.name.clone();
            let offered = numbered.clone();
            let prompt = dialogs::ConflictPrompt {
                name: &title,
                numbered: offered.as_deref(),
                progress: Some((item.position + 1, batch.total)),
            };
            let ui = Rc::clone(self);
            let state = RefCell::new(Some((batch, item)));
            dialogs::resolve_conflict(&self.window, &prompt, move |choice| {
                let Some((mut batch, mut item)) = state.borrow_mut().take() else {
                    return;
                };
                match choice {
                    Conflict::Replace => {
                        let (_, existing) = batch.taken.remove(clash);
                        let target = match existing {
                            Some(key) => Some(key),
                            None => batch.drop_planned(&item.name),
                        };
                        batch.plan(item, target);
                    }
                    Conflict::KeepBoth => match numbered.clone() {
                        Some(numbered) => {
                            item.name = numbered;
                            batch.plan(item, None);
                        }
                        None => batch.skipped += 1,
                    },
                    Conflict::Skip => batch.skipped += 1,
                    Conflict::Cancel => {
                        ui.toast(&tr("Import cancelled, nothing was saved"));
                        ui.cancel_trial();
                        return;
                    }
                }
                ui.continue_batch(batch);
            });
            return;
        }
        self.finish_batch(batch);
    }

    fn finish_batch(&self, batch: Batch) {
        if batch.planned.is_empty() {
            self.toast(&tr("Nothing was saved"));
            self.cancel_trial();
            return;
        }
        if !self.library_ready() {
            return;
        }
        self.commit_deletion();
        self.model.borrow_mut().end_trial();
        let (presets, tones): (Vec<_>, Vec<_>) = batch
            .planned
            .into_iter()
            .map(|planned| {
                let tone = (planned.preset.name.clone(), planned.tone);
                (planned.preset, tone)
            })
            .unzip();
        let replaced = presets
            .iter()
            .filter_map(|preset| preset.replace.clone())
            .collect();
        self.send(
            Command::SaveImportedPresets(presets),
            Job::SaveTones {
                tones,
                replaced,
                skipped: batch.skipped,
                failed: batch.failed,
            },
        );
    }

    fn save_imported(self: &Rc<Self>, image: PatchImage, name: &str, note: Option<String>) {
        let ui = Rc::clone(self);
        self.place_preset(name, move |name, replace| {
            if !ui.library_ready() {
                return;
            }
            let mut renamed = image.clone();
            if let Err(error) = renamed.set_name(&name) {
                ui.toast(&report::chain(&error));
                ui.cancel_trial();
                return;
            }
            ui.commit_deletion();
            ui.model.borrow_mut().end_trial();
            ui.send(
                Command::SaveImportedPreset {
                    name: name.clone(),
                    image: renamed,
                    note: note.clone(),
                    replace,
                },
                Job::SaveTone {
                    name,
                    image: image.clone(),
                },
            );
        });
    }

    pub(super) fn prompt_export(self: &Rc<Self>) {
        let presets = self.model.borrow().presets.clone();
        if presets.is_empty() {
            self.toast(&tr("No presets yet"));
            return;
        }
        let ui = Rc::clone(self);
        dialogs::choose_export(
            &self.window,
            &presets,
            TSL_MAX_PATCHES,
            move |keys, name| {
                ui.save_dialog(
                    &tr("Export Presets"),
                    &name.replace(['/', '\\'], "-"),
                    (&tr("BOSS TONE STUDIO liveset (.tsl)"), "tsl"),
                    move |ui, path| {
                        if !ui.library_ready() {
                            return;
                        }
                        ui.send(
                            Command::ExportLiveset { keys, name },
                            Job::ExportPresets(path),
                        );
                    },
                );
            },
        );
    }

    pub(super) fn write_liveset(self: &Rc<Self>, path: PathBuf, text: String, patches: usize) {
        let target = path.clone();
        self.run_blocking(
            move || files::write_atomic(&target, text.as_bytes()),
            move |ui, result| match result {
                Ok(()) => ui.toast(&trf(
                    "Exported {count} preset(s) to {file}",
                    &[
                        ("count", &patches.to_string()),
                        ("file", &display_name(&path)),
                    ],
                )),
                Err(error) => {
                    dialogs::show_error(&ui.window, &tr("Export Failed"), &format!("{error:#}"));
                }
            },
        );
    }
}

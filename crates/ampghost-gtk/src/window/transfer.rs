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

use crate::dialogs::{self, Conflict, ImportChoice};
use crate::files::{self, ToneFile};
use crate::i18n::{tr, trf};
use crate::jobs::{FollowUp, Job};
use crate::library::{numbered_name, shown_name};
use crate::report;

use super::Ui;
use super::model::Trial;

struct BatchItem {
    position: usize,
    image: PatchImage,
    name: String,
    note: Option<String>,
}

#[derive(Default)]
struct Batch {
    pending: VecDeque<BatchItem>,
    planned: Vec<ImportedPreset>,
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
            .position(|planned| planned.name.eq_ignore_ascii_case(name))?;
        self.planned.remove(position).replace
    }

    fn plan(&mut self, item: BatchItem, replace: Option<String>) {
        let mut image = item.image;
        if let Err(error) = image.set_name(&item.name) {
            tracing::warn!(name = %item.name, %error, "imported patch name rejected");
            self.failed += 1;
            return;
        }
        self.taken.push((item.name.clone(), None));
        self.planned.push(ImportedPreset {
            name: item.name,
            image,
            note: item.note,
            replace,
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
        self.flush_writes_now();
        let reason = match follow_up {
            FollowUp::ApplyPreset { .. } => "preset",
            FollowUp::PutBack(_) => "put-back",
            FollowUp::SendTone { .. } => "import",
        };
        let key = format!("auto-before-{reason}-{}.syx", Self::timestamp());
        self.send(
            Command::BackupTemp { key: key.clone() },
            Job::Backup(follow_up),
        );
        key
    }

    pub(super) fn run_follow_up(&self, follow_up: FollowUp) {
        match follow_up {
            FollowUp::ApplyPreset { key, name } => {
                self.send(Command::ApplyPreset { key }, Job::ApplyPreset(name));
            }
            FollowUp::PutBack(image) => self.send(Command::WriteTemp(image), Job::PutBack),
            FollowUp::SendTone { image, name } => {
                self.send(Command::WriteTemp(image), Job::SendTone(name));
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
            ui.drop_pending_writes("clearing the sound");
            ui.send(Command::ClearTemp, Job::ClearSound);
        });
    }

    pub(super) fn on_cleared(&self, key: &str, image: PatchImage) {
        self.set_image(image);
        tracing::info!(%key, "temp cleared");
        let title = tr("Sound cleared");
        self.window
            .upcast_ref::<gtk::Widget>()
            .announce(&title, gtk::AccessibleAnnouncementPriority::Medium);
        let toast = adw::Toast::builder()
            .title(&title)
            .use_markup(false)
            .button_label(tr("Undo"))
            .action_name("win.undo-clear")
            .action_target(&key.to_variant())
            .timeout(10)
            .build();
        self.toasts.add_toast(toast);
    }

    pub(super) fn undo_clear(&self, key: String) {
        if !self.can_write() || self.is_busy() {
            return;
        }
        self.drop_pending_writes("undoing the clear");
        self.send(Command::RestoreBackup { key }, Job::UndoClear);
    }

    pub(super) fn on_restored(&self, job: Option<&Job>, key: &str, outcome: WriteOutcome) {
        if job == Some(&Job::UndoClear) {
            self.set_image(outcome.image);
        } else {
            self.set_clean_image(outcome.image);
        }
        tracing::info!(%key, "restored to temp");
        if job == Some(&Job::RestoreTone) {
            self.toast(&tr("Put back the sound from before the import"));
        }
    }

    pub(super) fn on_clear_failed(&self, job: &Job, error: &EngineError) {
        let text = if *job == Job::UndoClear {
            trf(
                "Could not put the sound back: {error}",
                &[("error", &report::chain(error))],
            )
        } else {
            trf(
                "Could not clear the sound: {error}",
                &[("error", &report::chain(error))],
            )
        };
        self.toast(&text);
        self.send(Command::ReadTemp, Job::ReadTemp);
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
        initial: &str,
        filter: (&str, &str),
        on_path: impl FnOnce(&Rc<Self>, PathBuf) + 'static,
    ) {
        let (filters, default) = Self::file_filter(filter.0, filter.1);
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
            &format!("katana-backup-{stamp}.alb"),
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
        dialog.open(
            Some(&self.window),
            gio::Cancellable::NONE,
            move |result| match result.map(|file| file.path()) {
                Ok(Some(path)) => ui.load_tone_file(path),
                Ok(None) => ui.toast(&tr("Choose a local file")),
                Err(error) => tracing::debug!(%error, "open dialog closed"),
            },
        );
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
        self.model.borrow_mut().trial = Trial::Open;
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
            on_choice: Box::new(move |index, choice| {
                choice_ui.model.borrow_mut().trial.close(false);
                match choice {
                    ImportChoice::Save { name, note } => {
                        if let Some(Some((image, _))) = tones.get(index) {
                            choice_ui.save_imported(image.clone(), &name, note);
                        }
                    }
                    ImportChoice::SaveAll => choice_ui.save_all(&tones),
                }
            }),
            on_cancel: Box::new(move || {
                let restore = cancel_ui.model.borrow_mut().trial.close(true);
                if let Some(key) = restore {
                    cancel_ui.send(Command::RestoreBackup { key }, Job::RestoreTone);
                }
            }),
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
            self.send(Command::WriteTemp(image), Job::SendTone(label));
        } else {
            self.model.borrow_mut().trial = Trial::BackingUp;
            self.backup_then(FollowUp::SendTone { image, name: label });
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
            return;
        }
        if !self.library_ready() {
            return;
        }
        self.send(
            Command::SaveImportedPresets(batch.planned),
            Job::SaveTones {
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
                return;
            }
            ui.send(
                Command::SaveImportedPreset {
                    name: name.clone(),
                    image: renamed,
                    note: note.clone(),
                    replace,
                },
                Job::SaveTone(name),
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
                let initial = format!("{}.tsl", name.replace(['/', '\\'], "-"));
                ui.save_dialog(
                    &tr("Export Presets"),
                    &initial,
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

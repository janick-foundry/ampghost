use std::rc::Rc;

use adw::prelude::*;
use ampghost_engine::{Command, DeviceInfo, EngineError, PresetEntry};
use ampghost_protocol::PatchImage;
use gtk::{gio, glib};

use crate::dialogs::{self, Conflict};
use crate::i18n::{tr, trf};
use crate::jobs::Job;
use crate::library::{numbered_name, same_name, shown_name};
use crate::report;

use super::Ui;
use super::model::{Playing, Source};

type SoundHandler = fn(&Rc<Ui>);

type KeyHandler = fn(&Rc<Ui>, &str);

const SOUND_ACTIONS: [(&str, SoundHandler); 5] = [
    ("save-preset", Ui::new_preset_from_playing),
    ("new-preset-from-stored", Ui::new_preset_from_stored),
    ("new-preset-from-temp", Ui::new_preset_from_temp),
    ("update-preset", Ui::update_preset),
    ("discard-temp", Ui::discard_temp),
];

const PRESET_ACTIONS: [(&str, KeyHandler); 2] = [
    ("edit-preset", Ui::prompt_edit_preset),
    ("delete-preset", Ui::delete_preset),
];

pub(super) fn install_actions(ui: &Rc<Ui>) {
    for (name, handler) in SOUND_ACTIONS {
        let action = gio::SimpleAction::new(name, None);
        let handler_ui = Rc::clone(ui);
        action.connect_activate(move |_, _| handler(&handler_ui));
        ui.window.add_action(&action);
    }
    for (name, handler) in PRESET_ACTIONS {
        let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
        let handler_ui = Rc::clone(ui);
        action.connect_activate(move |_, parameter| {
            if let Some(key) = parameter.and_then(glib::Variant::get::<String>) {
                handler(&handler_ui, &key);
            }
        });
        ui.window.add_action(&action);
    }
}

impl Ui {
    pub(super) fn refresh_preset_actions(&self) {
        let enabled = self.can_play();
        let names = SOUND_ACTIONS
            .iter()
            .map(|(name, _)| *name)
            .chain(PRESET_ACTIONS.iter().map(|(name, _)| *name));
        for name in names {
            if let Some(action) = self
                .window
                .lookup_action(name)
                .and_then(|action| action.downcast::<gio::SimpleAction>().ok())
            {
                action.set_enabled(enabled);
            }
        }
    }

    fn new_preset_from_stored(self: &Rc<Self>) {
        let stored = self.model.borrow().stored.clone();
        if let Some(image) = stored {
            self.prompt_new_preset(&image.name(), image);
        }
    }

    fn new_preset_from_temp(self: &Rc<Self>) {
        if let Some(temp) = self.current_temp() {
            let name = self.model.borrow().temp_name(&temp);
            self.prompt_new_preset(&name, temp.image);
        }
    }

    fn new_preset_from_playing(self: &Rc<Self>) {
        if let Some(image) = self.image_with_unsent_edits() {
            let name = self.model.borrow().playing_name().unwrap_or_default();
            self.prompt_new_preset(&name, image);
        }
    }

    fn prompt_new_preset(self: &Rc<Self>, suggestion: &str, image: PatchImage) {
        if !self.can_play() || self.window.visible_dialog().is_some() {
            return;
        }
        let ui = Rc::clone(self);
        let draft = dialogs::NewPreset {
            title: &tr("Save as New Preset"),
            body: &tr("The preset is stored on this computer. Amp channels are not changed."),
            name: suggestion,
            note: "",
        };
        dialogs::ask_new_preset(&self.window, &draft, move |name, note| {
            let save_ui = Rc::clone(&ui);
            let image = image.clone();
            ui.place_preset(&name, move |name, replace| {
                save_ui.save_preset(name, image.clone(), note.clone(), replace);
            });
        });
    }

    fn update_preset(self: &Rc<Self>) {
        if !self.can_play() {
            return;
        }
        let Some(temp) = self.current_temp() else {
            return;
        };
        let Source::Preset(key) = temp.source else {
            return;
        };
        let name = self
            .model
            .borrow()
            .preset(&key)
            .map(|entry| entry.name.trim_end().to_owned());
        if let Some(name) = name {
            self.save_preset(name, temp.image, None, Some(key));
        }
    }

    fn save_preset(
        &self,
        name: String,
        image: PatchImage,
        note: Option<String>,
        replace: Option<String>,
    ) {
        if !self.library_ready() {
            return;
        }
        self.commit_deletion();
        self.flush_writes_now();
        self.send(
            Command::SaveImportedPreset {
                name: name.clone(),
                image: image.clone(),
                note,
                replace,
            },
            Job::SavePreset { name, image },
        );
    }

    pub(super) fn on_preset_saved(&self, job: Option<&Job>, key: &str, name: &str) {
        let replaced_playing = self.playing() == Some(Playing::Preset(key.to_owned()));
        let text = trf("Saved preset “{name}”", &[("name", name)]);
        let plays = match job {
            Some(Job::SavePreset { image, .. } | Job::SaveTone { image, .. }) => {
                self.adopt_saved_tone(key, name, image)
            }
            _ => false,
        };
        match job {
            _ if plays => self.announce(&text),
            Some(Job::SavePreset { image, .. }) => {
                self.play_new_content(key, image, replaced_playing);
                self.announce(&text);
            }
            _ => self.toast(&text),
        }
        self.send(Command::ListPresets, Job::ListPresets);
    }

    fn adopt_saved_tone(&self, key: &str, name: &str, tone: &PatchImage) -> bool {
        self.list_saved_preset(key, name);
        self.forget_preset(key);
        let plays = self.plays_tone(tone);
        if plays {
            self.start_from_saved_preset(key.to_owned());
        }
        plays
    }

    pub(super) fn on_batch_saved(&self, job: Option<&Job>, keys: &[String]) {
        let mut parts = vec![trf(
            "Presets saved: {count}",
            &[("count", &keys.len().to_string())],
        )];
        if let Some(Job::SaveTones {
            tones,
            skipped,
            failed,
            ..
        }) = job
        {
            for (key, (name, tone)) in keys.iter().zip(tones) {
                self.adopt_saved_tone(key, name, tone);
            }
            if *skipped > 0 {
                parts.push(trf("Skipped: {count}", &[("count", &skipped.to_string())]));
            }
            if *failed > 0 {
                parts.push(trf(
                    "Could not be imported: {count}",
                    &[("count", &failed.to_string())],
                ));
            }
        }
        self.toast(&parts.join(". "));
        self.send(Command::ListPresets, Job::ListPresets);
    }

    pub(super) fn on_batch_failed(&self, replaced: &[String], error: &EngineError) {
        for key in replaced {
            self.forget_preset(key);
        }
        self.on_library_failed(&trf(
            "Saving stopped at an error, the presets before it were saved: {error}",
            &[("error", &report::chain(error))],
        ));
    }

    fn play_new_content(&self, key: &str, image: &PatchImage, replaced_playing: bool) {
        {
            let mut model = self.model.borrow_mut();
            model.waiting.take_if(|temp| temp.image == *image);
            if replaced_playing {
                model.source = Source::Unknown;
            }
        }
        self.play_preset(key);
    }

    fn list_saved_preset(&self, key: &str, name: &str) {
        let mut model = self.model.borrow_mut();
        if model.preset(key).is_some() {
            return;
        }
        let device = model
            .device
            .as_ref()
            .map_or_else(String::new, DeviceInfo::model_name);
        model.add_preset(PresetEntry {
            key: key.to_owned(),
            name: name.to_owned(),
            model: device,
            created: String::new(),
            note: None,
        });
    }

    pub(super) fn on_presets_listed(self: &Rc<Self>, mut entries: Vec<PresetEntry>) {
        entries.retain(|entry| !self.is_deleted(&entry.key));
        self.model.borrow_mut().presets = entries;
        self.refresh_sounds();
    }

    fn prompt_edit_preset(self: &Rc<Self>, key: &str) {
        if !self.can_play() {
            return;
        }
        let (entry, taken) = {
            let model = self.model.borrow();
            let Some(entry) = model.preset(key).cloned() else {
                return;
            };
            let taken = model
                .presets
                .iter()
                .filter(|other| other.key != key)
                .map(shown_name)
                .collect();
            (entry, taken)
        };
        let current = entry.note.clone().unwrap_or_default();
        let shown = shown_name(&entry);
        let ui = Rc::clone(self);
        dialogs::edit_preset(&self.window, &entry, &current, taken, move |edit| {
            if !ui.library_ready() {
                return;
            }
            ui.commit_deletion();
            let name = edit.name.clone().unwrap_or_else(|| shown.clone());
            ui.send(Command::EditPreset(edit), Job::EditPreset(name));
        });
    }

    pub(super) fn on_library_failed(&self, text: &str) {
        self.toast(text);
        self.send(Command::ListPresets, Job::ListPresets);
    }

    pub(super) fn on_preset_edited(&self) {
        self.announce(&tr("Preset saved"));
        self.send(Command::ListPresets, Job::ListPresets);
    }

    pub(super) fn place_preset(
        self: &Rc<Self>,
        name: &str,
        save: impl Fn(String, Option<String>) + 'static,
    ) {
        let (existing, numbered) = {
            let model = self.model.borrow();
            let existing = model
                .presets
                .iter()
                .find(|entry| same_name(entry, name))
                .map(|entry| entry.key.clone());
            let taken: Vec<String> = model.presets.iter().map(shown_name).collect();
            (existing, numbered_name(name, &taken))
        };
        let Some(existing) = existing else {
            save(name.to_owned(), None);
            return;
        };
        let ui = Rc::clone(self);
        let original = name.to_owned();
        let keep = numbered.clone();
        let prompt = dialogs::ConflictPrompt {
            name,
            numbered: numbered.as_deref(),
            progress: None,
        };
        dialogs::resolve_conflict(&self.window, &prompt, move |choice| match choice {
            Conflict::Replace => save(original.clone(), Some(existing.clone())),
            Conflict::KeepBoth => {
                if let Some(numbered) = keep.clone() {
                    save(numbered, None);
                }
            }
            Conflict::Skip | Conflict::Cancel => ui.cancel_trial(),
        });
    }
}

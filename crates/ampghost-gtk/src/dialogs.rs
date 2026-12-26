use adw::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

use ampghost_engine::{BASE_APP_ID, PresetEdit, PresetEntry};
use ampghost_params::SOURCE_ATTRIBUTION;
use ampghost_protocol::{Channel, PATCH_NAME_LEN, is_patch_name_char, validate_patch_name};

use crate::files::ToneFile;
use crate::i18n::{tr, trf};
use crate::library::{first_line, shown_name};

const LUCIDE_LICENSE: &str = include_str!("../data/icons/LICENSE-lucide");
const ADWAITA_LICENSE: &str = include_str!("../data/icons/LICENSE-adwaita");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchChoice {
    Switch,
    SaveFirst,
}

pub fn confirm_switch(
    parent: &impl IsA<gtk::Widget>,
    channel: Channel,
    on_choice: impl Fn(SwitchChoice) + 'static,
) {
    let label = channel.label();
    let dialog = adw::AlertDialog::new(
        Some(&trf("Switch to {channel}?", &[("channel", label)])),
        Some(&trf(
            "The amp loads the sound stored in {channel}. Unsaved changes to the current sound will be lost.",
            &[("channel", label)],
        )),
    );
    dialog.add_responses(&[
        ("cancel", &tr("Cancel")),
        ("save", &tr("Save as Preset First…")),
        ("switch", &tr("Switch")),
    ]);
    dialog.set_response_appearance("switch", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    dialog.connect_response(None, move |_, response| match response {
        "switch" => on_choice(SwitchChoice::Switch),
        "save" => on_choice(SwitchChoice::SaveFirst),
        _ => {}
    });
    dialog.present(Some(parent));
}

pub struct NewPreset<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub name: &'a str,
    pub note: &'a str,
}

pub fn ask_new_preset(
    parent: &impl IsA<gtk::Widget>,
    draft: &NewPreset<'_>,
    on_save: impl Fn(String, Option<String>) + 'static,
) {
    let dialog = adw::AlertDialog::new(Some(draft.title), Some(draft.body));
    dialog.set_prefer_wide_layout(true);
    let patch = patch_name_entry(draft.name.trim_end(), true);
    let hint = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .css_classes(["caption", "dim-label"])
        .build();
    let note = note_view(draft.note.trim());
    dialog.set_extra_child(Some(&preset_form_content(&patch, &hint, &note, None)));
    dialog.add_responses(&[("cancel", &tr("Cancel")), ("save", &tr("Save"))]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    let sync_dialog = dialog.clone();
    let sync_hint = hint.clone();
    let sync = move |entry: &gtk::Entry| {
        let valid = show_name_hint(entry, &sync_hint);
        sync_dialog.set_response_enabled("save", valid);
    };
    sync(&patch);
    patch.connect_changed(sync);
    let response_patch = patch.clone();
    dialog.connect_response(None, move |_, response| {
        if response != "save" {
            return;
        }
        let name = response_patch.text().trim_end().to_owned();
        let text = text_of(&note);
        if !name.trim().is_empty() && validate_patch_name(&name).is_ok() {
            on_save(name, (!text.is_empty()).then_some(text));
        }
    });
    dialog.present(Some(parent));
    patch.grab_focus();
}

fn text_of(view: &gtk::TextView) -> String {
    let buffer = view.buffer();
    buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), false)
        .trim()
        .to_owned()
}

struct EditForm {
    key: String,
    taken: Vec<String>,
    original_patch: String,
    original_note: String,
    amp_ready: bool,
    patch: gtk::Entry,
    patch_hint: gtk::Label,
    note: gtk::TextView,
    replace: adw::SwitchRow,
}

impl EditForm {
    fn patch_text(&self) -> String {
        self.patch.text().trim_end().to_owned()
    }

    fn note_text(&self) -> String {
        text_of(&self.note)
    }

    fn clashes(&self) -> bool {
        let patch = self.patch_text();
        patch != self.original_patch
            && self
                .taken
                .iter()
                .any(|other| other.eq_ignore_ascii_case(&patch))
    }

    fn edit(&self) -> Option<PresetEdit> {
        if self.clashes() {
            return None;
        }
        let patch = self.patch_text();
        let note = self.note_text();
        let replace_sound = self.amp_ready && self.replace.is_active();
        let patch_changed = patch != self.original_patch;
        let note_changed = note != self.original_note;
        let changed = patch_changed || note_changed || replace_sound;
        if patch.trim().is_empty() || validate_patch_name(&patch).is_err() || !changed {
            return None;
        }
        Some(PresetEdit {
            key: self.key.clone(),
            name: patch_changed.then_some(patch),
            note: note_changed.then_some(note),
            replace_sound,
        })
    }
}

fn note_view(current: &str) -> gtk::TextView {
    let view = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .accepts_tab(false)
        .top_margin(8)
        .bottom_margin(8)
        .left_margin(8)
        .right_margin(8)
        .build();
    view.buffer().set_text(current);
    view.update_property(&[gtk::accessible::Property::Label(&tr("Note"))]);
    view
}

fn preset_form_content(
    patch: &gtk::Entry,
    hint: &gtk::Label,
    note: &gtk::TextView,
    replace: Option<&adw::SwitchRow>,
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
    content.append(patch);
    content.append(hint);
    content.append(&heading(&tr("Note")));
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_height(NOTE_MIN_HEIGHT)
        .max_content_height(NOTE_MAX_HEIGHT)
        .propagate_natural_height(true)
        .child(note)
        .build();
    content.append(&gtk::Frame::builder().child(&scroller).build());
    content.append(
        &gtk::Label::builder()
            .label(tr("Optional. Shown under the name in the preset list."))
            .xalign(0.0)
            .wrap(true)
            .css_classes(["caption", "dim-label"])
            .build(),
    );
    if let Some(replace) = replace {
        let options = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .margin_top(12)
            .css_classes(["boxed-list"])
            .build();
        options.append(replace);
        content.append(&options);
    }
    content
}

const NOTE_MIN_HEIGHT: i32 = 96;

const NOTE_MAX_HEIGHT: i32 = 240;

pub fn edit_preset(
    parent: &impl IsA<gtk::Widget>,
    preset: &PresetEntry,
    note: &str,
    taken: Vec<String>,
    amp_ready: bool,
    on_save: impl Fn(PresetEdit) + 'static,
) {
    let dialog = adw::AlertDialog::new(
        Some(&tr("Edit Preset")),
        Some(&tr(
            "Changes the preset on this computer. Amp channels are not changed.",
        )),
    );
    dialog.set_prefer_wide_layout(true);
    let replace = adw::SwitchRow::builder()
        .title(tr("Replace sound with the current amp sound"))
        .sensitive(amp_ready)
        .build();
    if !amp_ready {
        replace.set_subtitle(&tr("Connect the Katana to use its current sound."));
    }
    let form = Rc::new(EditForm {
        key: preset.key.clone(),
        taken,
        original_patch: preset.name.trim_end().to_owned(),
        original_note: note.trim().to_owned(),
        amp_ready,
        patch: patch_name_entry(preset.name.trim_end(), true),
        patch_hint: gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["caption", "dim-label"])
            .build(),
        note: note_view(note.trim()),
        replace,
    });
    dialog.set_extra_child(Some(&preset_form_content(
        &form.patch,
        &form.patch_hint,
        &form.note,
        Some(&form.replace),
    )));
    dialog.add_responses(&[("cancel", &tr("Cancel")), ("save", &tr("Save"))]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    let sync = {
        let form = Rc::clone(&form);
        let dialog = dialog.clone();
        move || {
            show_name_hint(&form.patch, &form.patch_hint);
            if form.clashes() {
                form.patch.add_css_class("error");
                form.patch_hint.remove_css_class("dim-label");
                form.patch_hint.add_css_class("error");
                form.patch_hint.set_text(&trf(
                    "A preset named “{name}” already exists.",
                    &[("name", &form.patch_text())],
                ));
            }
            dialog.set_response_enabled("save", form.edit().is_some());
        }
    };
    sync();
    let sync = Rc::new(sync);
    let patch_sync = Rc::clone(&sync);
    form.patch.connect_changed(move |_| patch_sync());
    let note_sync = Rc::clone(&sync);
    form.note.buffer().connect_changed(move |_| note_sync());
    let switch_sync = Rc::clone(&sync);
    form.replace.connect_active_notify(move |_| switch_sync());
    let response_form = Rc::clone(&form);
    dialog.connect_response(None, move |_, response| {
        if response == "save"
            && let Some(edit) = response_form.edit()
        {
            on_save(edit);
        }
    });
    dialog.present(Some(parent));
    form.patch.grab_focus();
}

pub fn patch_name_entry(current: &str, activates_default: bool) -> gtk::Entry {
    let entry = gtk::Entry::builder()
        .text(current)
        .max_length(i32::try_from(PATCH_NAME_LEN).unwrap_or(i32::MAX))
        .activates_default(activates_default)
        .placeholder_text(tr("Patch Name"))
        .build();
    entry.update_property(&[gtk::accessible::Property::Label(&tr("Patch Name"))]);
    entry
}

pub fn show_name_hint(entry: &gtk::Entry, hint: &gtk::Label) -> bool {
    let text = entry.text();
    let name = text.trim_end();
    let mut rejected = Vec::new();
    for character in name
        .chars()
        .filter(|character| !is_patch_name_char(*character))
    {
        if !rejected.contains(&character) {
            rejected.push(character);
        }
    }
    if rejected.is_empty() {
        entry.remove_css_class("error");
        hint.remove_css_class("error");
        hint.add_css_class("dim-label");
        hint.set_text(&trf(
            "{count} of {max} characters",
            &[
                ("count", &name.chars().count().to_string()),
                ("max", &PATCH_NAME_LEN.to_string()),
            ],
        ));
    } else {
        let listed = rejected
            .iter()
            .map(char::to_string)
            .collect::<Vec<_>>()
            .join(" ");
        entry.add_css_class("error");
        hint.remove_css_class("dim-label");
        hint.add_css_class("error");
        hint.set_text(&trf(
            "The amp cannot show {characters}. Use letters without accents, digits, spaces and ASCII symbols except ~.",
            &[("characters", &listed)],
        ));
    }
    !name.trim().is_empty() && validate_patch_name(name).is_ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    Replace,
    KeepBoth,
    Skip,
    Cancel,
}

pub struct ConflictPrompt<'a> {
    pub name: &'a str,
    pub numbered: Option<&'a str>,
    pub progress: Option<(usize, usize)>,
}

pub fn resolve_conflict(
    parent: &impl IsA<gtk::Widget>,
    prompt: &ConflictPrompt<'_>,
    on_choice: impl Fn(Conflict) + 'static,
) {
    let mut body = prompt.numbered.map_or_else(
        || tr("A preset with this name already exists."),
        |numbered| {
            trf(
                "A preset with this name already exists. Keep Both saves the new one as “{numbered}”.",
                &[("numbered", numbered)],
            )
        },
    );
    if let Some((position, total)) = prompt.progress {
        body = format!(
            "{}\n\n{body}",
            trf(
                "Preset {position} of {total} from the liveset.",
                &[
                    ("position", &position.to_string()),
                    ("total", &total.to_string()),
                ],
            )
        );
    }
    let dialog = adw::AlertDialog::new(
        Some(&trf("Replace “{name}”?", &[("name", prompt.name)])),
        Some(&body),
    );
    dialog.add_responses(&[("cancel", &tr("Cancel"))]);
    if prompt.progress.is_some() {
        dialog.add_responses(&[("skip", &tr("Skip"))]);
    }
    dialog.add_responses(&[("keep", &tr("Keep Both")), ("replace", &tr("Replace"))]);
    dialog.set_response_enabled("keep", prompt.numbered.is_some());
    dialog.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
    let default = if prompt.numbered.is_some() {
        "keep"
    } else {
        "cancel"
    };
    dialog.set_default_response(Some(default));
    dialog.set_close_response("cancel");
    dialog.set_prefer_wide_layout(true);
    dialog.connect_response(None, move |_, response| {
        on_choice(match response {
            "replace" => Conflict::Replace,
            "keep" => Conflict::KeepBoth,
            "skip" => Conflict::Skip,
            _ => Conflict::Cancel,
        });
    });
    dialog.present(Some(parent));
}

pub fn confirm_clear(parent: &impl IsA<gtk::Widget>, on_yes: impl Fn() + 'static) {
    let dialog = adw::AlertDialog::new(
        Some(&tr("Clear Sound?")),
        Some(&tr(
            "The current sound is reset to the default. Channels stored in the amp are not changed.",
        )),
    );
    dialog.add_responses(&[("cancel", &tr("Cancel")), ("clear", &tr("Clear"))]);
    dialog.set_response_appearance("clear", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    dialog.connect_response(None, move |_, response| {
        if response == "clear" {
            on_yes();
        }
    });
    dialog.present(Some(parent));
}

pub fn confirm_delete(parent: &impl IsA<gtk::Widget>, name: &str, on_yes: impl Fn() + 'static) {
    let dialog = adw::AlertDialog::new(
        Some(&trf("Delete “{name}”?", &[("name", name)])),
        Some(&tr(
            "The preset file is removed from this computer. Amp channels are not changed.",
        )),
    );
    dialog.add_responses(&[("cancel", &tr("Cancel")), ("delete", &tr("Delete"))]);
    dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    dialog.connect_response(None, move |_, response| {
        if response == "delete" {
            on_yes();
        }
    });
    dialog.present(Some(parent));
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportChoice {
    Save { name: String, note: Option<String> },
    SaveAll,
}

pub struct ImportActions {
    pub can_try: bool,
    pub on_try: Box<dyn Fn(usize)>,
    pub on_choice: Box<dyn Fn(usize, ImportChoice)>,
    pub on_cancel: Box<dyn Fn()>,
}

pub fn show_error(parent: &impl IsA<gtk::Widget>, title: &str, body: &str) {
    let dialog = adw::AlertDialog::new(Some(title), Some(body));
    dialog.add_responses(&[("close", &tr("Close"))]);
    dialog.set_default_response(Some("close"));
    dialog.set_close_response("close");
    dialog.present(Some(parent));
}

struct ImportForm {
    tones: ToneFile,
    picker: Option<gtk::DropDown>,
    source: gtk::Label,
    patch: gtk::Entry,
    hint: gtk::Label,
    note: gtk::TextView,
    report: gtk::Label,
}

impl ImportForm {
    fn index(&self) -> Option<usize> {
        self.picker
            .as_ref()
            .map_or(Ok(0), |picker| usize::try_from(picker.selected()))
            .ok()
    }

    fn selected(&self) -> Option<&crate::files::Tone> {
        self.index().and_then(|index| self.tones.tones.get(index))
    }

    fn load_selected(&self) {
        let tone = self.selected();
        let name = tone
            .and_then(|tone| tone.loaded.as_ref().ok())
            .map_or_else(String::new, |(image, _)| image.name().trim_end().to_owned());
        self.patch.set_text(&name);
        self.note
            .buffer()
            .set_text(tone.map_or("", |tone| tone.memo.as_str()));
    }

    fn refresh(&self, dialog: &adw::AlertDialog, try_button: &gtk::Button, can_try: bool) {
        let (text, loaded) = match self.selected().map(|tone| &tone.loaded) {
            Some(Ok((_, text))) => (text.clone(), true),
            Some(Err(error)) => (
                trf(
                    "This patch cannot be imported: {error}",
                    &[("error", error)],
                ),
                false,
            ),
            None => (String::new(), false),
        };
        self.report.set_text(&text);
        self.report.set_visible(!text.is_empty());
        let named = show_name_hint(&self.patch, &self.hint);
        dialog.set_response_enabled("save", loaded && named);
        try_button.set_sensitive(loaded && can_try);
    }

    fn choice(&self, response: &str) -> Option<ImportChoice> {
        match response {
            "save" => {
                let name = self.patch.text().trim_end().to_owned();
                let text = text_of(&self.note);
                (!name.trim().is_empty() && validate_patch_name(&name).is_ok()).then(|| {
                    ImportChoice::Save {
                        name,
                        note: (!text.is_empty()).then_some(text),
                    }
                })
            }
            "all" => Some(ImportChoice::SaveAll),
            _ => None,
        }
    }
}

fn import_form(tones: ToneFile) -> ImportForm {
    let picker = (tones.tones.len() > 1).then(|| {
        let labels: Vec<&str> = tones.tones.iter().map(|tone| tone.label.as_str()).collect();
        let picker = gtk::DropDown::from_strings(&labels);
        picker.update_property(&[gtk::accessible::Property::Label(&tr("Patch"))]);
        picker
    });
    let single = tones
        .tones
        .first()
        .and_then(|tone| tone.loaded.as_ref().ok())
        .map(|(image, _)| image.name().trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| tr("(no name)"));
    let source = gtk::Label::builder()
        .label(single)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["heading"])
        .build();
    ImportForm {
        tones,
        picker,
        source,
        patch: patch_name_entry("", true),
        hint: gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["caption", "dim-label"])
            .build(),
        note: note_view(""),
        report: gtk::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .selectable(true)
            .css_classes(["dim-label", "caption"])
            .build(),
    }
}

pub fn import_preset(parent: &impl IsA<gtk::Widget>, file: ToneFile, actions: ImportActions) {
    let dialog = adw::AlertDialog::new(
        Some(&tr("Import Preset")),
        Some(&trf(
            "From liveset “{name}”. Saving keeps the preset on this computer. Trying plays it on the amp after backing up the current sound, Cancel puts that sound back. Amp channels are not changed.",
            &[("name", &file.name)],
        )),
    );
    dialog.set_prefer_wide_layout(true);
    let count = file.tones.len();
    let form = Rc::new(import_form(file));
    let try_button = gtk::Button::builder()
        .label(tr("Try on Amp"))
        .valign(gtk::Align::Center)
        .build();
    let pick = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    if let Some(picker) = &form.picker {
        picker.set_hexpand(true);
        pick.append(picker);
    } else {
        form.source.set_hexpand(true);
        pick.append(&form.source);
    }
    pick.append(&try_button);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.append(&pick);
    content.append(&preset_form_content(
        &form.patch,
        &form.hint,
        &form.note,
        None,
    ));
    content.append(&form.report);
    dialog.set_extra_child(Some(&content));
    dialog.add_responses(&[("cancel", &tr("Cancel"))]);
    if count > 1 {
        dialog.add_responses(&[(
            "all",
            &trf("Save All ({count})", &[("count", &count.to_string())]),
        )]);
    }
    dialog.add_responses(&[("save", &tr("Save"))]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    let can_try = actions.can_try;
    form.load_selected();
    form.refresh(&dialog, &try_button, can_try);
    let patch_form = Rc::clone(&form);
    let patch_dialog = dialog.clone();
    let patch_try = try_button.clone();
    form.patch
        .connect_changed(move |_| patch_form.refresh(&patch_dialog, &patch_try, can_try));
    let pick_form = Rc::clone(&form);
    let pick_dialog = dialog.clone();
    let pick_try = try_button.clone();
    if let Some(picker) = &form.picker {
        picker.connect_selected_notify(move |_| {
            pick_form.load_selected();
            pick_form.refresh(&pick_dialog, &pick_try, can_try);
        });
    }
    let ImportActions {
        on_try,
        on_choice,
        on_cancel,
        ..
    } = actions;
    let try_form = Rc::clone(&form);
    try_button.connect_clicked(move |_| {
        if let Some(index) = try_form.index() {
            on_try(index);
        }
    });
    let response_form = Rc::clone(&form);
    dialog.connect_response(None, move |_, response| {
        if response == "cancel" {
            on_cancel();
            return;
        }
        if let (Some(index), Some(choice)) = (response_form.index(), response_form.choice(response))
        {
            on_choice(index, choice);
        }
    });
    dialog.present(Some(parent));
    form.patch.grab_focus();
}

pub fn choose_export(
    parent: &impl IsA<gtk::Widget>,
    presets: &[PresetEntry],
    limit: usize,
    on_choice: impl Fn(Vec<String>, String) + 'static,
) {
    let dialog = adw::AlertDialog::new(
        Some(&tr("Export Presets")),
        Some(&trf(
            "Choose up to {limit} local presets for a BOSS TONE STUDIO liveset (.tsl).",
            &[("limit", &limit.to_string())],
        )),
    );
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let entry = gtk::Entry::builder()
        .text(tr("AmpGhost"))
        .placeholder_text(tr("Liveset Name"))
        .build();
    entry.update_property(&[gtk::accessible::Property::Label(&tr("Liveset Name"))]);
    let (scroller, checks) = export_rows(presets);
    let counter = gtk::Label::builder()
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build();
    content.append(&entry);
    content.append(&scroller);
    content.append(&counter);
    dialog.set_extra_child(Some(&content));
    dialog.add_responses(&[("cancel", &tr("Cancel")), ("export", &tr("Export…"))]);
    dialog.set_response_appearance("export", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("export"));
    dialog.set_close_response("cancel");
    let sync = {
        let checks = Rc::clone(&checks);
        let dialog = dialog.clone();
        let entry = entry.clone();
        move || {
            let chosen = checks
                .borrow()
                .iter()
                .filter(|(_, check)| check.is_active())
                .count();
            for (_, check) in checks.borrow().iter() {
                check.set_sensitive(check.is_active() || chosen < limit);
            }
            counter.set_text(&trf(
                "{count} of {limit} selected",
                &[
                    ("count", &chosen.to_string()),
                    ("limit", &limit.to_string()),
                ],
            ));
            dialog.set_response_enabled(
                "export",
                chosen > 0 && chosen <= limit && !entry.text().trim().is_empty(),
            );
        }
    };
    let sync = Rc::new(sync);
    sync();
    for (_, check) in checks.borrow().iter() {
        let sync = Rc::clone(&sync);
        check.connect_toggled(move |_| sync());
    }
    let entry_sync = Rc::clone(&sync);
    entry.connect_changed(move |_| entry_sync());
    dialog.connect_response(None, move |_, response| {
        if response != "export" {
            return;
        }
        let keys: Vec<String> = checks
            .borrow()
            .iter()
            .filter(|(_, check)| check.is_active())
            .map(|(key, _)| key.clone())
            .collect();
        let name = entry.text().trim().to_owned();
        if !keys.is_empty() && !name.is_empty() {
            on_choice(keys, name);
        }
    });
    dialog.present(Some(parent));
}

type ExportChecks = Rc<RefCell<Vec<(String, gtk::CheckButton)>>>;

fn export_rows(presets: &[PresetEntry]) -> (gtk::ScrolledWindow, ExportChecks) {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    let checks: ExportChecks = Rc::new(RefCell::new(Vec::new()));
    for entry in presets {
        let check = gtk::CheckButton::builder()
            .valign(gtk::Align::Center)
            .build();
        let row = adw::ActionRow::builder()
            .title(shown_name(entry))
            .use_markup(false)
            .activatable_widget(&check)
            .build();
        if let Some(line) = first_line(entry.note.as_deref()) {
            row.set_subtitle(line);
        }
        row.add_prefix(&check);
        list.append(&row);
        checks.borrow_mut().push((entry.key.clone(), check));
    }
    let clamp = adw::Clamp::builder()
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .child(&list)
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_height(120)
        .max_content_height(320)
        .propagate_natural_height(true)
        .child(&clamp)
        .build();
    (scroller, checks)
}

pub fn shortcuts(parent: &impl IsA<gtk::Widget>) {
    let groups: [(String, Vec<(String, &str)>); 4] = [
        (
            tr("General"),
            vec![
                (tr("Keyboard Shortcuts"), "<Control>question"),
                (tr("Close Window"), "<Control>w"),
                (tr("Quit"), "<Control>q"),
            ],
        ),
        (
            tr("Amp"),
            vec![
                (tr("Reload From Amp"), "<Control>r"),
                (tr("Save to Channel"), "<Control><Shift>s"),
                (tr("Tuner"), "<Control>t"),
            ],
        ),
        (
            tr("Presets"),
            vec![
                (tr("Save Current Sound as Preset"), "<Control>s"),
                (tr("Search Presets"), "<Control>f"),
            ],
        ),
        (
            tr("Signal Chain"),
            vec![(tr("Select Focused Block"), "Return space")],
        ),
    ];
    let dialog = adw::ShortcutsDialog::new();
    for (title, items) in groups {
        let section = adw::ShortcutsSection::new(Some(&title));
        for (label, accelerator) in items {
            section.add(adw::ShortcutsItem::new(&label, accelerator));
        }
        dialog.add(section);
    }
    dialog.present(Some(parent));
}

pub fn about(parent: &impl IsA<gtk::Widget>) {
    let dialog = adw::AboutDialog::builder()
        .application_name(tr("AmpGhost"))
        .application_icon(BASE_APP_ID)
        .developer_name("Jan Klíma")
        .developers(vec!["Jan Klíma"])
        .version(ampghost_engine::VERSION_LABEL)
        .debug_info(format!(
            "Version: {}\nCommit: {}\nBuilt: {} (UTC)\n",
            ampghost_engine::VERSION_LABEL,
            ampghost_engine::BUILD_COMMIT,
            ampghost_engine::build_time()
        ))
        .license_type(gtk::License::Gpl30)
        .comments(tr("Edit the sound of a BOSS Katana MK II amplifier."))
        .build();
    dialog.add_credit_section(Some(&tr("Implementation")), &[&tr("AI-assisted code")]);
    dialog.add_acknowledgement_section(
        Some(&tr("Parameter Maps")),
        &["Colin Willcocks (Katana Mk2 FxFloorBoard)"],
    );
    dialog.add_credit_section(
        Some(&tr("Icons")),
        &[
            "Lucide https://lucide.dev",
            "Phosphor Icons https://phosphoricons.com",
            "GNOME Project https://www.gnome.org",
        ],
    );
    dialog.add_legal_section(
        "Katana Mk2 FxFloorBoard",
        None,
        gtk::License::Custom,
        Some(SOURCE_ATTRIBUTION),
    );
    dialog.add_legal_section(
        "Lucide",
        Some("© Lucide Icons and Contributors, © Cole Bemis (Feather)"),
        gtk::License::Custom,
        Some(LUCIDE_LICENSE),
    );
    dialog.add_legal_section(
        "Phosphor Icons",
        Some("© 2023 Phosphor Icons"),
        gtk::License::MitX11,
        None,
    );
    dialog.add_legal_section(
        "Adwaita",
        Some("© GNOME Project"),
        gtk::License::Custom,
        Some(ADWAITA_LICENSE),
    );
    dialog.present(Some(parent));
}

use adw::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

use ampghost_engine::{BASE_APP_ID, PresetEdit, PresetEntry};
use ampghost_params::SOURCE_ATTRIBUTION;
use ampghost_protocol::{Channel, PATCH_NAME_LEN, is_patch_name_char, validate_patch_name};

use crate::files::ToneFile;
use crate::i18n::{tr, trf};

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

pub fn ask_preset_name(
    parent: &impl IsA<gtk::Widget>,
    suggestion: &str,
    on_name: impl Fn(String) + 'static,
) {
    let dialog = adw::AlertDialog::new(
        Some(&tr("Save Current Sound as Preset")),
        Some(&tr(
            "The preset is stored on this computer. Amp channels are not changed.",
        )),
    );
    let entry = gtk::Entry::builder()
        .text(suggestion)
        .activates_default(true)
        .placeholder_text(tr("Preset Name"))
        .build();
    entry.update_property(&[gtk::accessible::Property::Label(&tr("Preset Name"))]);
    dialog.set_extra_child(Some(&entry));
    dialog.add_responses(&[("cancel", &tr("Cancel")), ("save", &tr("Save"))]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    let handler_entry = entry.clone();
    dialog.connect_response(None, move |_, response| {
        let name = handler_entry.text().trim().to_owned();
        if response == "save" && !name.is_empty() {
            on_name(name);
        }
    });
    let sync_dialog = dialog.clone();
    entry.connect_changed(move |entry| {
        sync_dialog.set_response_enabled("save", !entry.text().trim().is_empty());
    });
    dialog.present(Some(parent));
    entry.grab_focus();
}

const PRESET_NAME_MAX: i32 = 64;

struct EditForm {
    key: String,
    original_name: String,
    original_patch: String,
    taken: Vec<String>,
    amp_ready: bool,
    name: gtk::Entry,
    name_hint: gtk::Label,
    patch: gtk::Entry,
    patch_hint: gtk::Label,
    replace: adw::SwitchRow,
}

impl EditForm {
    fn name_text(&self) -> String {
        self.name.text().trim().to_owned()
    }

    fn patch_text(&self) -> String {
        self.patch.text().trim_end().to_owned()
    }

    fn name_clashes(&self, name: &str) -> bool {
        self.taken
            .iter()
            .any(|other| other.eq_ignore_ascii_case(name))
    }

    fn show_hints(&self) {
        let name = self.name_text();
        let clash = self.name_clashes(&name);
        self.name_hint.set_visible(clash);
        if clash {
            self.name.add_css_class("error");
            self.name_hint.set_text(&trf(
                "A preset named “{name}” already exists.",
                &[("name", &name)],
            ));
        } else {
            self.name.remove_css_class("error");
        }
        show_name_hint(&self.patch, &self.patch_hint);
    }

    fn edit(&self) -> Option<PresetEdit> {
        let name = self.name_text();
        let patch = self.patch_text();
        let replace_sound = self.amp_ready && self.replace.is_active();
        let name_ok =
            !name.is_empty() && !name.chars().any(char::is_control) && !self.name_clashes(&name);
        let patch_changed = patch != self.original_patch;
        let changed = name != self.original_name || patch_changed || replace_sound;
        if !name_ok || validate_patch_name(&patch).is_err() || !changed {
            return None;
        }
        Some(PresetEdit {
            key: self.key.clone(),
            name,
            patch_name: (patch_changed || replace_sound).then_some(patch),
            replace_sound,
        })
    }
}

fn edit_form_content(form: &EditForm) -> gtk::Box {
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
    content.append(&heading(&tr("Preset name")));
    content.append(&form.name);
    content.append(&form.name_hint);
    content.append(&heading(&tr("Patch name")));
    content.append(&form.patch);
    content.append(&form.patch_hint);
    let options = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .margin_top(12)
        .css_classes(["boxed-list"])
        .build();
    options.append(&form.replace);
    content.append(&options);
    content
}

pub fn edit_preset(
    parent: &impl IsA<gtk::Widget>,
    preset: &PresetEntry,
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
    let name = gtk::Entry::builder()
        .text(&preset.name)
        .max_length(PRESET_NAME_MAX)
        .activates_default(true)
        .placeholder_text(tr("Preset Name"))
        .build();
    name.update_property(&[gtk::accessible::Property::Label(&tr("Preset Name"))]);
    let hint = || {
        gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["caption", "dim-label"])
            .build()
    };
    let name_hint = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .css_classes(["caption", "error"])
        .build();
    let replace = adw::SwitchRow::builder()
        .title(tr("Replace sound with the current amp sound"))
        .sensitive(amp_ready)
        .build();
    if !amp_ready {
        replace.set_subtitle(&tr("Connect the Katana to use its current sound."));
    }
    let form = Rc::new(EditForm {
        key: preset.key.clone(),
        original_name: preset.name.clone(),
        original_patch: preset.patch_name.trim_end().to_owned(),
        taken,
        amp_ready,
        name,
        name_hint,
        patch: patch_name_entry(preset.patch_name.trim_end(), true),
        patch_hint: hint(),
        replace,
    });
    dialog.set_extra_child(Some(&edit_form_content(&form)));
    dialog.add_responses(&[("cancel", &tr("Cancel")), ("save", &tr("Save"))]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    let sync = {
        let form = Rc::clone(&form);
        let dialog = dialog.clone();
        move || {
            form.show_hints();
            dialog.set_response_enabled("save", form.edit().is_some());
        }
    };
    sync();
    let sync = Rc::new(sync);
    for entry in [&form.name, &form.patch] {
        let sync = Rc::clone(&sync);
        entry.connect_changed(move |_| sync());
    }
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
    form.name.grab_focus();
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

pub fn confirm_replace(parent: &impl IsA<gtk::Widget>, name: &str, on_yes: impl Fn() + 'static) {
    let dialog = adw::AlertDialog::new(
        Some(&trf("Replace “{name}”?", &[("name", name)])),
        Some(&tr("A preset with this name already exists.")),
    );
    dialog.add_responses(&[("cancel", &tr("Cancel")), ("replace", &tr("Replace"))]);
    dialog.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    dialog.connect_response(None, move |_, response| {
        if response == "replace" {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToneTarget {
    Preset,
    Temp,
}

pub fn show_error(parent: &impl IsA<gtk::Widget>, title: &str, body: &str) {
    let dialog = adw::AlertDialog::new(Some(title), Some(body));
    dialog.add_responses(&[("close", &tr("Close"))]);
    dialog.set_default_response(Some("close"));
    dialog.set_close_response("close");
    dialog.present(Some(parent));
}

pub fn choose_tone(
    parent: &impl IsA<gtk::Widget>,
    file: ToneFile,
    can_send: bool,
    on_choice: impl Fn(usize, ToneTarget) + 'static,
) {
    let count = file.tones.len().to_string();
    let dialog = adw::AlertDialog::new(
        Some(&tr("Import Preset")),
        Some(&trf(
            "Liveset “{name}” holds {count} patch(es). Saving as a preset stays on this computer. Sending to temp replaces the current sound in the amp’s temporary patch after backing it up. Amp channels are not changed.",
            &[("name", &file.name), ("count", &count)],
        )),
    );
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let labels: Vec<&str> = file.tones.iter().map(|tone| tone.label.as_str()).collect();
    let dropdown = gtk::DropDown::from_strings(&labels);
    dropdown.update_property(&[gtk::accessible::Property::Label(&tr("Patch"))]);
    dropdown.set_visible(file.tones.len() > 1);
    let report = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .selectable(true)
        .css_classes(["dim-label", "caption"])
        .build();
    content.append(&dropdown);
    content.append(&report);
    dialog.set_extra_child(Some(&content));
    dialog.add_responses(&[
        ("cancel", &tr("Cancel")),
        ("preset", &tr("Save as Local Preset")),
        ("temp", &tr("Send to Temp")),
    ]);
    dialog.set_response_appearance("preset", adw::ResponseAppearance::Suggested);
    dialog.set_response_appearance("temp", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    let file = Rc::new(file);
    let sync = {
        let file = Rc::clone(&file);
        let dialog = dialog.clone();
        let report = report.clone();
        move |selected: u32| {
            let tone = usize::try_from(selected)
                .ok()
                .and_then(|index| file.tones.get(index));
            let (text, valid) = match tone.map(|tone| &tone.loaded) {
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
            report.set_text(&text);
            dialog.set_response_enabled("preset", valid);
            dialog.set_response_enabled("temp", valid && can_send);
        }
    };
    sync(dropdown.selected());
    dropdown.connect_selected_notify(move |dropdown| sync(dropdown.selected()));
    dialog.connect_response(None, move |_, response| {
        let target = match response {
            "preset" => ToneTarget::Preset,
            "temp" => ToneTarget::Temp,
            _ => return,
        };
        if let Ok(index) = usize::try_from(dropdown.selected()) {
            on_choice(index, target);
        }
    });
    dialog.present(Some(parent));
}

pub fn ask_tone_name(
    parent: &impl IsA<gtk::Widget>,
    suggestion: &str,
    on_name: impl Fn(String) + 'static,
) {
    let dialog = adw::AlertDialog::new(
        Some(&tr("Save as Local Preset")),
        Some(&tr(
            "The imported preset is stored on this computer. The amp is not changed.",
        )),
    );
    let entry = gtk::Entry::builder()
        .text(suggestion)
        .activates_default(true)
        .placeholder_text(tr("Preset Name"))
        .build();
    entry.update_property(&[gtk::accessible::Property::Label(&tr("Preset Name"))]);
    dialog.set_extra_child(Some(&entry));
    dialog.add_responses(&[("cancel", &tr("Cancel")), ("save", &tr("Save"))]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    dialog.set_response_enabled("save", !suggestion.trim().is_empty());
    let handler_entry = entry.clone();
    dialog.connect_response(None, move |_, response| {
        let name = handler_entry.text().trim().to_owned();
        if response == "save" && !name.is_empty() {
            on_name(name);
        }
    });
    let sync_dialog = dialog.clone();
    entry.connect_changed(move |entry| {
        sync_dialog.set_response_enabled("save", !entry.text().trim().is_empty());
    });
    dialog.present(Some(parent));
    entry.grab_focus();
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
            .title(&entry.name)
            .subtitle(&entry.patch_name)
            .use_markup(false)
            .activatable_widget(&check)
            .build();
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

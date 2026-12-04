use std::rc::Rc;

use adw::prelude::*;
use ampghost_engine::{Command, PresetEntry};
use ampghost_protocol::{Channel, PatchImage};
use gtk::{gio, glib};

use crate::dialogs;
use crate::dialogs::Conflict;
use crate::i18n::{tr, trf};
use crate::jobs::{FollowUp, Job};
use crate::library::{first_line, numbered_name, same_name, shown_name};

use super::Ui;

pub(super) fn sidebar_toggle() -> gtk::ToggleButton {
    gtk::ToggleButton::builder()
        .icon_name("sidebar-show-symbolic")
        .tooltip_text(tr("Show Presets"))
        .active(false)
        .build()
}

pub(super) fn build_split(
    sidebar: &gtk::Box,
    header: &adw::HeaderBar,
    stack: &gtk::Stack,
    content_toggle: &gtk::Revealer,
) -> adw::OverlaySplitView {
    let (sidebar_header, sidebar_toggle) = build_sidebar_header();
    let sidebar_pane = adw::ToolbarView::new();
    sidebar_pane.add_top_bar(&sidebar_header);
    sidebar_pane.set_content(Some(sidebar));
    let content_pane = adw::ToolbarView::new();
    content_pane.add_top_bar(header);
    content_pane.set_content(Some(stack));
    let split = adw::OverlaySplitView::builder()
        .sidebar(&sidebar_pane)
        .content(&content_pane)
        .min_sidebar_width(240.0)
        .show_sidebar(false)
        .build();
    let toggles = [
        Some(sidebar_toggle),
        content_toggle
            .child()
            .and_then(|child| child.downcast::<gtk::ToggleButton>().ok()),
    ];
    for toggle in toggles.iter().flatten() {
        toggle
            .bind_property("active", &split, "show-sidebar")
            .bidirectional()
            .sync_create()
            .build();
    }
    split
        .bind_property("show-sidebar", content_toggle, "reveal-child")
        .invert_boolean()
        .sync_create()
        .build();
    split
}

pub(super) fn build_sidebar_header() -> (adw::HeaderBar, gtk::ToggleButton) {
    let header = adw::HeaderBar::new();
    let toggle = sidebar_toggle();
    toggle.set_tooltip_text(Some(&tr("Hide Presets")));
    header.pack_start(&toggle);
    header.set_title_widget(Some(&adw::WindowTitle::new(&tr("Presets"), "")));
    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text(tr("Save Current Sound as Preset (Ctrl+S)"))
        .action_name("win.save-preset")
        .build();
    header.pack_end(&add);
    (header, toggle)
}

fn item_tooltip(entry: &PresetEntry) -> String {
    let hint = glib::markup_escape_text(&tr("Click to apply to temp and verify"));
    match entry.note.as_deref() {
        Some(text) => format!(
            "{}\n\n<small>{hint}</small>",
            glib::markup_escape_text(text)
        ),
        None => hint.to_string(),
    }
}

pub(super) struct Library {
    pub(super) root: gtk::Box,
    pub(super) search: gtk::SearchEntry,
    pub(super) list: adw::Sidebar,
    pub(super) empty: gtk::Label,
    pub(super) filter: gtk::CustomFilter,
    pub(super) menu: gio::Menu,
}

fn preset_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let change = gio::Menu::new();
    change.append(Some(&tr("Edit…")), Some("win.edit-preset"));
    menu.append_section(None, &change);
    let remove = gio::Menu::new();
    remove.append(Some(&tr("Delete")), Some("win.delete-preset"));
    menu.append_section(None, &remove);
    menu
}

pub(super) fn build_sidebar() -> Library {
    let search = gtk::SearchEntry::builder()
        .placeholder_text(tr("Search Presets"))
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(12)
        .margin_end(12)
        .build();
    let empty = gtk::Label::builder()
        .label(tr("No presets yet"))
        .css_classes(["dim-label"])
        .margin_top(24)
        .build();
    let filter = gtk::CustomFilter::new(|_| true);
    let menu = preset_menu();
    let list = adw::Sidebar::builder()
        .vexpand(true)
        .css_classes(["preset-library"])
        .build();
    list.set_placeholder(Some(&empty));
    list.set_filter(Some(&filter));
    list.set_menu_model(Some(&menu));
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    root.append(&search);
    root.append(&list);
    Library {
        root,
        search,
        list,
        empty,
        filter,
        menu,
    }
}

impl Ui {
    pub(super) fn connect_sidebar(self: &Rc<Self>) {
        let filter_ui = Rc::downgrade(self);
        self.preset_filter.set_filter_func(move |object| {
            let Some(ui) = filter_ui.upgrade() else {
                return true;
            };
            let query = ui.search_text.borrow().to_lowercase();
            if query.is_empty() {
                return true;
            }
            object
                .downcast_ref::<adw::SidebarItem>()
                .and_then(|item| ui.preset_at(item.index()))
                .is_some_and(|entry| {
                    shown_name(&entry).to_lowercase().contains(&query)
                        || entry
                            .note
                            .as_deref()
                            .is_some_and(|text| text.to_lowercase().contains(&query))
                })
        });
        let activate_ui = Rc::downgrade(self);
        self.preset_list.connect_activated(move |list, index| {
            list.set_selected(gtk::INVALID_LIST_POSITION);
            if let Some(ui) = activate_ui.upgrade()
                && let Some(entry) = ui.preset_at(index)
            {
                ui.apply_preset(entry);
            }
        });
        let menu_ui = Rc::downgrade(self);
        self.preset_list.connect_setup_menu(move |_, item| {
            if let (Some(ui), Some(item)) = (menu_ui.upgrade(), item) {
                let key = ui.preset_at(item.index()).map(|entry| entry.key);
                ui.open_preset_menu(key);
            }
        });
        let search_ui = Rc::downgrade(self);
        self.preset_search.connect_search_changed(move |entry| {
            let Some(ui) = search_ui.upgrade() else {
                return;
            };
            let text = entry.text().to_string();
            ui.preset_empty.set_text(&if text.is_empty() {
                tr("No presets yet")
            } else {
                tr("No matching presets")
            });
            *ui.search_text.borrow_mut() = text;
            ui.preset_filter.changed(gtk::FilterChange::Different);
        });
    }

    fn preset_at(&self, index: u32) -> Option<PresetEntry> {
        let index = usize::try_from(index).ok()?;
        self.model.borrow().presets.get(index).cloned()
    }

    fn open_preset_menu(&self, key: Option<String>) {
        self.model.borrow_mut().menu_preset = key;
        self.refresh_sensitivity();
    }

    pub(super) fn on_preset_edited(&self, previous: &str, key: String, replaced: bool) {
        {
            let mut model = self.model.borrow_mut();
            if replaced {
                let image = model.image.clone();
                model.baseline = image;
            }
            if model.menu_preset.as_deref() == Some(previous) {
                model.menu_preset = Some(key);
            }
        }
        self.toast(&tr("Preset saved"));
        self.send(Command::ListPresets, Job::ListPresets);
    }

    pub(super) fn on_preset_deleted(self: &Rc<Self>, key: &str) {
        let name = {
            let mut model = self.model.borrow_mut();
            if model.menu_preset.as_deref() == Some(key) {
                model.menu_preset = None;
            }
            let name = model
                .presets
                .iter()
                .find(|entry| entry.key == key)
                .map_or_else(|| key.to_owned(), shown_name);
            model.presets.retain(|entry| entry.key != key);
            name
        };
        self.rebuild_presets();
        self.refresh_sensitivity();
        self.toast(&trf("Deleted preset “{name}”", &[("name", &name)]));
        self.send(Command::ListPresets, Job::ListPresets);
    }

    pub(super) fn menu_entry(&self) -> Option<PresetEntry> {
        let model = self.model.borrow();
        let key = model.menu_preset.as_ref()?;
        model
            .presets
            .iter()
            .find(|entry| &entry.key == key)
            .cloned()
    }

    pub(super) fn prompt_edit_preset(self: &Rc<Self>) {
        if self.is_busy() {
            return;
        }
        let Some(entry) = self.menu_entry() else {
            return;
        };
        let current = entry.note.clone().unwrap_or_default();
        let shown = shown_name(&entry);
        let taken = self
            .model
            .borrow()
            .presets
            .iter()
            .filter(|other| other.key != entry.key)
            .map(shown_name)
            .collect();
        let ui = Rc::clone(self);
        dialogs::edit_preset(
            &self.window,
            &entry,
            &current,
            taken,
            self.can_write(),
            move |edit| {
                if ui.is_busy() || !ui.library_ready() {
                    return;
                }
                if edit.replace_sound {
                    ui.flush_writes_now();
                }
                let name = edit
                    .patch_name
                    .clone()
                    .filter(|patch| !patch.trim().is_empty())
                    .unwrap_or_else(|| shown.clone());
                ui.send(Command::EditPreset(edit), Job::EditPreset(name));
            },
        );
    }

    pub(super) fn prompt_delete_preset(self: &Rc<Self>) {
        if self.is_busy() {
            return;
        }
        let Some(entry) = self.menu_entry() else {
            return;
        };
        let ui = Rc::clone(self);
        let title = shown_name(&entry);
        let name = title.clone();
        dialogs::confirm_delete(&self.window, &title, move || {
            ui.send(
                Command::DeletePreset {
                    key: entry.key.clone(),
                },
                Job::DeletePreset(name.clone()),
            );
        });
    }

    pub(super) fn on_preset_saved(&self, name: &str) {
        {
            let mut model = self.model.borrow_mut();
            let image = model.image.clone();
            model.baseline = image;
        }
        self.toast(&trf("Saved preset “{name}”", &[("name", name)]));
        self.send(Command::ListPresets, Job::ListPresets);
        let next = self.model.borrow_mut().pending_switch.take();
        if let Some(channel) = next {
            self.switch_now(channel);
        }
    }

    pub(super) fn apply_preset(&self, entry: PresetEntry) {
        if !self.can_write() || self.is_busy() {
            return;
        }
        let name = shown_name(&entry);
        self.backup_then(FollowUp::ApplyPreset {
            key: entry.key,
            name,
        });
    }

    pub(super) fn prompt_save_preset(self: &Rc<Self>, then_switch: Option<Channel>) {
        if !self.can_write() {
            return;
        }
        let suggestion = self
            .model
            .borrow()
            .image
            .as_ref()
            .map_or_else(String::new, PatchImage::name);
        let ui = Rc::clone(self);
        let title = tr("Save Current Sound as Preset");
        let body = tr("The preset is stored on this computer. Amp channels are not changed.");
        let draft = dialogs::NewPreset {
            title: &title,
            body: &body,
            name: &suggestion,
            note: "",
        };
        dialogs::ask_new_preset(&self.window, &draft, move |name, note| {
            let save_ui = Rc::clone(&ui);
            ui.place_preset(&name, move |name, replace| {
                save_ui.flush_writes_now();
                save_ui.model.borrow_mut().pending_switch = then_switch;
                save_ui.send(
                    Command::SavePreset {
                        patch_name: Some(name.clone()),
                        name,
                        note: note.clone(),
                        replace,
                    },
                    Job::SavePreset,
                );
            });
        });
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
            Conflict::Skip | Conflict::Cancel => {}
        });
    }

    pub(super) fn rebuild_presets(self: &Rc<Self>) {
        let entries = self.model.borrow().presets.clone();
        let section = adw::SidebarSection::new();
        for entry in entries {
            let item = adw::SidebarItem::builder()
                .title(shown_name(&entry))
                .tooltip(item_tooltip(&entry))
                .drag_motion_activate(false)
                .build();
            if let Some(line) = first_line(entry.note.as_deref()) {
                item.set_subtitle(Some(line));
            }
            item.set_suffix(Some(&self.preset_menu_button(&entry)));
            section.append(item);
        }
        self.preset_list.remove_all();
        self.preset_list.append(section);
        self.preset_list.set_selected(gtk::INVALID_LIST_POSITION);
        self.refresh_library_selection();
    }

    pub(super) fn refresh_library_selection(&self) {
        if self.is_dirty() {
            self.model.borrow_mut().applied_preset = None;
        }
        let index = {
            let model = self.model.borrow();
            model
                .applied_preset
                .as_ref()
                .and_then(|key| model.presets.iter().position(|entry| &entry.key == key))
                .and_then(|index| u32::try_from(index).ok())
                .unwrap_or(gtk::INVALID_LIST_POSITION)
        };
        if self.preset_list.selected() != index {
            self.preset_list.set_selected(index);
        }
    }

    fn preset_menu_button(self: &Rc<Self>, entry: &PresetEntry) -> gtk::MenuButton {
        let button = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .tooltip_text(tr("Preset Actions"))
            .build();
        button.update_property(&[gtk::accessible::Property::Label(&trf(
            "Actions for “{name}”",
            &[("name", &shown_name(entry))],
        ))]);
        let weak = Rc::downgrade(self);
        let key = entry.key.clone();
        let menu = self.preset_menu.clone();
        button.set_create_popup_func(move |button| {
            if let Some(ui) = weak.upgrade() {
                ui.open_preset_menu(Some(key.clone()));
            }
            if button.menu_model().is_none() {
                button.set_menu_model(Some(&menu));
            }
        });
        button
    }
}

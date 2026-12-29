use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use adw::prelude::*;
use ampghost_engine::PresetEntry;
use ampghost_protocol::Channel;
use gtk::accessible::{Property, Relation};
use gtk::{gdk, gio, glib, pango};

use crate::i18n::{tr, trf};
use crate::library::shown_name;

use super::channels::{activate, readable_name, set_lit};
use super::layout::SYSTEM_WINDOW_BUTTONS;
use super::model::Playing;

const NOTE_LINES: i32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TempRow {
    pub(super) name: String,
    pub(super) updates: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct SoundView {
    pub(super) stored: Option<String>,
    pub(super) temp: Option<TempRow>,
    pub(super) playing: Option<Playing>,
    pub(super) save_to: Option<Channel>,
    pub(super) save_interrupted: bool,
}

pub(super) struct SoundColumn {
    root: adw::ToolbarView,
    toggle: gtk::ToggleButton,
    stored: SoundRow,
    temp: SoundRow,
    temp_menu: gio::Menu,
    search: gtk::SearchEntry,
    presets: gtk::ListBox,
    preset_rows: PresetRows,
    viewport: gtk::Viewport,
    home_row: HomeRow,
    pages: gtk::Stack,
    empty_page: PresetPage,
    filled_page: PresetPage,
    view: RefCell<SoundView>,
    sensitive: Cell<bool>,
}

type PresetRows = Rc<RefCell<Vec<PresetRow>>>;

pub(super) type HomeRow = Rc<RefCell<gtk::ListBoxRow>>;

struct PresetPage {
    content: gtk::Box,
    add: gtk::Button,
}

struct PresetRow {
    entry: PresetEntry,
    sound: SoundRow,
}

struct SoundRow {
    row: gtk::ListBoxRow,
    content: gtk::Box,
    name: gtk::Label,
    note: gtk::Label,
    save: gtk::Button,
    menu: gtk::MenuButton,
}

impl SoundColumn {
    pub(super) fn new() -> Self {
        let stored = SoundRow::new(&stored_menu());
        stored.show_empty(&tr("Reading…"));
        let temp_menu = temp_menu();
        let temp = SoundRow::new(&temp_menu);
        temp.show_empty(&tr("No changes"));
        let stored_heading = heading(&tr("Stored"));
        let stored_list = sound_list(&stored_heading);
        stored_list.append(&stored.row);
        stored_list.connect_row_activated(|list, _| activate(list, "win.play-stored", None));
        let temp_heading = heading(&tr("Temp"));
        let temp_list = sound_list(&temp_heading);
        temp_list.append(&temp.row);
        temp_list.connect_row_activated(|list, _| activate(list, "win.play-temp", None));

        let preset_rows = PresetRows::default();
        let no_match = gtk::Label::builder()
            .label(tr("No matching presets"))
            .valign(gtk::Align::Start)
            .margin_top(24)
            .css_classes(["dim-label"])
            .build();
        let presets_heading = heading(&tr("Local Presets"));
        let presets = preset_list(&presets_heading, &preset_rows);
        presets.set_placeholder(Some(&no_match));
        let search = gtk::SearchEntry::builder()
            .placeholder_text(tr("Search Presets"))
            .margin_start(6)
            .margin_end(6)
            .margin_bottom(6)
            .build();
        let searched = Rc::clone(&preset_rows);
        search.connect_search_changed(move |search| {
            show_matching(&searched.borrow(), &search.text());
        });
        let viewport = gtk::Viewport::builder()
            .scroll_to_focus(true)
            .child(&presets)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .css_classes(["undershoot-top"])
            .child(&viewport)
            .build();
        link_focus(&stored_list, &temp_list);
        link_focus(&temp_list, &presets);
        let empty_page = empty_page();
        let filled_page = filled_page(&search, &scroll);
        link_button(&temp_list, &empty_page.add);
        link_button(&presets, &filled_page.add);
        let pages = gtk::Stack::builder().vexpand(true).build();
        pages.add_child(&empty_page.content);
        pages.add_child(&filled_page.content);

        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        content.append(&stored_heading);
        content.append(&stored_list);
        content.append(&section_separator());
        content.append(&temp_heading);
        content.append(&temp_list);
        content.append(&section_separator());
        content.append(&presets_heading);
        content.append(&pages);

        let toggle = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text(tr("Hide Sounds"))
            .build();
        let header = adw::HeaderBar::builder()
            .show_start_title_buttons(!SYSTEM_WINDOW_BUTTONS)
            .title_widget(&adw::WindowTitle::new(&tr("Sounds"), ""))
            .build();
        header.pack_start(&toggle);
        let root = adw::ToolbarView::new();
        root.add_top_bar(&header);
        root.set_content(Some(&content));
        let home_row = Rc::new(RefCell::new(stored.row.clone()));
        Self {
            root,
            toggle,
            stored,
            temp,
            temp_menu,
            search,
            presets,
            preset_rows,
            viewport,
            home_row,
            pages,
            empty_page,
            filled_page,
            view: RefCell::default(),
            sensitive: Cell::new(true),
        }
    }

    pub(super) fn root(&self) -> &adw::ToolbarView {
        &self.root
    }

    pub(super) fn toggle(&self) -> &gtk::ToggleButton {
        &self.toggle
    }

    pub(super) fn set_presets(&self, presets: &[PresetEntry]) {
        if self
            .preset_rows
            .borrow()
            .iter()
            .map(|row| &row.entry)
            .eq(presets)
        {
            return;
        }
        let page = if presets.is_empty() {
            &self.empty_page
        } else {
            &self.filled_page
        };
        let takes_focus = self
            .pages
            .visible_child()
            .is_some_and(|shown| shown != page.content && holds_focus(&shown));
        let shown = self.preset_rows.take();
        let focused = shown.iter().position(|row| row.sound.has_focus());
        let mut gone: BTreeMap<String, SoundRow> = shown
            .into_iter()
            .map(|row| (row.entry.key, row.sound))
            .collect();
        let rows: Vec<PresetRow> = presets
            .iter()
            .map(|entry| {
                let sound = gone.remove(&entry.key).unwrap_or_else(|| {
                    let sound = SoundRow::new(&preset_menu(&entry.key));
                    self.presets.append(&sound.row);
                    sound
                });
                sound.show(&shown_name(entry), entry.note.as_deref());
                PresetRow {
                    entry: entry.clone(),
                    sound,
                }
            })
            .collect();
        show_matching(&rows, &self.search.text());
        if let Some(index) = focused
            && gone.values().any(SoundRow::has_focus)
        {
            match visible_neighbour(&rows, index) {
                Some(row) => row.grab_focus(),
                None => self.search.grab_focus(),
            };
        }
        for sound in gone.values() {
            self.presets.remove(&sound.row);
        }
        *self.preset_rows.borrow_mut() = rows;
        self.presets.invalidate_sort();
        self.refresh_rows();
        self.pages.set_visible_child(&page.content);
        if presets.is_empty() {
            self.search.set_text("");
        }
        if takes_focus {
            page.add.grab_focus();
        }
    }

    pub(super) fn show(&self, view: &SoundView) {
        let shown = self.view.replace(view.clone());
        if shown == *view {
            return;
        }
        match &view.stored {
            Some(name) => self.stored.show(&readable_name(name), None),
            None => self.stored.show_empty(&tr("Reading…")),
        }
        match &view.temp {
            Some(temp) => self.temp.show(&readable_name(&temp.name), None),
            None => self.temp.show_empty(&tr("No changes")),
        }
        self.offer_update(updates(&shown), updates(view));
        self.refresh_rows();
    }

    fn offer_update(&self, offered: Option<&str>, name: Option<&str>) {
        if offered == name {
            return;
        }
        if offered.is_some() {
            self.temp_menu.remove(0);
        }
        if let Some(name) = name {
            let label = trf(
                "Update “{name}”",
                &[("name", &readable_name(name).replace('_', "__"))],
            );
            self.temp_menu
                .prepend(Some(&label), Some("win.update-preset"));
        }
    }

    fn refresh_rows(&self) {
        let view = self.view.borrow();
        let sensitive = self.sensitive.get();
        let refresh = |sound: &SoundRow, playing: bool| {
            sound.set_playing(playing, view.save_to, view.save_interrupted);
            sound.set_sensitive(sensitive);
        };
        let playing = view.playing.as_ref();
        refresh(
            &self.stored,
            view.stored.is_some() && playing == Some(&Playing::Stored),
        );
        let temp_lit = view.temp.is_some() && playing == Some(&Playing::Temp);
        refresh(&self.temp, temp_lit);
        let mut lit_preset = None;
        for row in self.preset_rows.borrow().iter() {
            let lit = matches!(playing, Some(Playing::Preset(key)) if *key == row.entry.key);
            refresh(&row.sound, lit);
            if lit {
                lit_preset = Some(row.sound.row.clone());
            }
        }
        let other = if temp_lit { &self.temp } else { &self.stored };
        let home = lit_preset.clone().unwrap_or_else(|| other.row.clone());
        if self.home_row.replace(home.clone()) != home
            && let Some(row) = lit_preset.filter(WidgetExt::get_visible)
        {
            scroll_when_laid_out(&self.viewport, &row);
        }
    }

    pub(super) fn search_entry(&self) -> &gtk::SearchEntry {
        &self.search
    }

    pub(super) fn home_row(&self) -> HomeRow {
        Rc::clone(&self.home_row)
    }

    pub(super) fn focus_search(&self) {
        self.search.grab_focus();
    }

    pub(super) fn set_sensitive(&self, sensitive: bool) {
        self.sensitive.set(sensitive);
        self.refresh_rows();
    }
}

impl SoundRow {
    fn new(menu_model: &gio::Menu) -> Self {
        let name = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .build();
        let note = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .lines(NOTE_LINES)
            .ellipsize(pango::EllipsizeMode::End)
            .visible(false)
            .css_classes(["caption", "dim-label"])
            .build();
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        text.append(&name);
        text.append(&note);
        let save = gtk::Button::builder()
            .icon_name("ampghost-save-symbolic")
            .action_name("win.save-to-channel")
            .visible(false)
            .css_classes(["flat"])
            .build();
        let save_place = adw::Bin::builder()
            .child(&save)
            .valign(gtk::Align::Start)
            .css_classes(["sound-save-place"])
            .build();
        let menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(tr("Actions"))
            .valign(gtk::Align::Start)
            .css_classes(["flat"])
            .build();
        let menu_model = menu_model.clone();
        menu.set_create_popup_func(move |menu| {
            if menu.menu_model().is_none() {
                menu.set_menu_model(Some(&menu_model));
            }
        });
        let content = gtk::Box::builder()
            .margin_start(8)
            .margin_end(3)
            .margin_top(3)
            .margin_bottom(3)
            .build();
        content.append(&text);
        content.append(&save_place);
        content.append(&menu);
        let row = gtk::ListBoxRow::builder().child(&content).build();
        open_menu_from_row(&row, &menu);
        Self {
            row,
            content,
            name,
            note,
            save,
            menu,
        }
    }

    fn show(&self, name: &str, note: Option<&str>) {
        let flowing = note.map(one_paragraph).filter(|note| !note.is_empty());
        self.name.set_text(name);
        self.name.set_css_classes(&["heading"]);
        self.note.set_text(flowing.as_deref().unwrap_or_default());
        self.note.set_visible(flowing.is_some());
        let whole_note = flowing.as_ref().and(note).map(str::trim);
        let tooltip = whole_note.map_or_else(|| name.to_owned(), |note| format!("{name}\n{note}"));
        self.row.set_tooltip_text(Some(&tooltip));
        self.row.update_property(&[Property::Label(name)]);
        self.menu.set_visible(true);
        self.menu.update_property(&[Property::Label(&trf(
            "Actions for “{name}”",
            &[("name", name)],
        ))]);
    }

    fn show_empty(&self, text: &str) {
        self.name.set_text(text);
        self.name.set_css_classes(&["dim-label"]);
        self.row.set_tooltip_text(None);
        self.row.update_property(&[Property::Label(text)]);
        self.menu.set_visible(false);
    }

    fn set_playing(&self, playing: bool, save_to: Option<Channel>, interrupted: bool) {
        set_lit(&self.row, playing);
        let note = self.note.text();
        let description = match (playing, note.is_empty()) {
            (false, _) => note.to_string(),
            (true, true) => tr("Playing"),
            (true, false) => trf("Playing. {note}", &[("note", &note)]),
        };
        self.row
            .update_property(&[Property::Description(&description)]);
        if let Some(channel) = save_to {
            let label = trf("Save to {channel}", &[("channel", channel.label())]);
            let reason = if interrupted {
                tr("Resolve the interrupted save first")
            } else {
                String::new()
            };
            let tooltip = if interrupted { &reason } else { &label };
            self.save.set_tooltip_text(Some(tooltip));
            self.save
                .update_property(&[Property::Label(&label), Property::Description(&reason)]);
        }
        self.save.set_visible(playing && save_to.is_some());
    }

    fn set_sensitive(&self, sensitive: bool) {
        let disabling = self.content.get_sensitive() && !sensitive;
        if disabling && self.has_focus() {
            self.row.grab_focus();
        }
        self.content.set_sensitive(sensitive);
        self.row
            .set_activatable(sensitive && self.menu.get_visible());
    }

    fn has_focus(&self) -> bool {
        holds_focus(&self.row)
    }
}

fn holds_focus(widget: &impl IsA<gtk::Widget>) -> bool {
    let widget = widget.upcast_ref();
    widget
        .root()
        .and_then(|root| root.focus())
        .is_some_and(|focus| focus == *widget || focus.is_ancestor(widget))
}

fn add_presets_button() -> gtk::Button {
    let content = adw::ButtonContent::builder()
        .icon_name("list-add-symbolic")
        .label(tr("Add Presets"))
        .build();
    gtk::Button::builder()
        .child(&content)
        .action_name("win.add-presets")
        .build()
}

fn export_presets_button() -> gtk::Button {
    let label = tr("Export Presets");
    let button = gtk::Button::builder()
        .icon_name("ampghost-upload-symbolic")
        .tooltip_text(&label)
        .action_name("win.export-presets")
        .build();
    button.update_property(&[Property::Label(&label)]);
    button
}

fn empty_page() -> PresetPage {
    let title = gtk::Label::builder()
        .label(tr("No Presets Yet"))
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(["heading"])
        .build();
    let hint = gtk::Label::builder()
        .label(tr(
            "Get tones from the web, import a file or save your own sound",
        ))
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(["caption", "dim-label"])
        .build();
    let add = add_presets_button();
    add.set_halign(gtk::Align::Center);
    add.set_margin_top(6);
    add.add_css_class("pill");
    add.add_css_class("suggested-action");
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .valign(gtk::Align::Center)
        .spacing(6)
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    content.append(&title);
    content.append(&hint);
    content.append(&add);
    PresetPage { content, add }
}

fn filled_page(search: &gtk::SearchEntry, scroll: &gtk::ScrolledWindow) -> PresetPage {
    let add = add_presets_button();
    add.set_hexpand(true);
    let buttons = gtk::Box::builder()
        .spacing(6)
        .margin_start(6)
        .margin_end(6)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    buttons.append(&add);
    buttons.append(&export_presets_button());
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    content.append(search);
    content.append(scroll);
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    content.append(&buttons);
    PresetPage { content, add }
}

fn heading(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(14)
        .margin_end(14)
        .css_classes(["caption-heading", "dim-label"])
        .build()
}

fn section_separator() -> gtk::Separator {
    gtk::Separator::builder()
        .orientation(gtk::Orientation::Horizontal)
        .margin_top(6)
        .margin_bottom(6)
        .build()
}

fn sound_list(heading: &gtk::Label) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["navigation-sidebar", "sound-list"])
        .build();
    list.update_relation(&[Relation::LabelledBy(&[heading.upcast_ref()])]);
    list
}

fn preset_list(heading: &gtk::Label, rows: &PresetRows) -> gtk::ListBox {
    let list = sound_list(heading);
    let sorted = Rc::clone(rows);
    list.set_sort_func(move |row, other| {
        let rows = sorted.borrow();
        let place = |wanted: &gtk::ListBoxRow| rows.iter().position(|row| row.sound.row == *wanted);
        place(row).cmp(&place(other)).into()
    });
    let activated = Rc::clone(rows);
    list.connect_row_activated(move |list, row| {
        let key = activated
            .borrow()
            .iter()
            .find(|preset| preset.sound.row == *row)
            .map(|preset| preset.entry.key.to_variant());
        if key.is_some() {
            activate(list, "win.play-preset", key.as_ref());
        }
    });
    list
}

fn show_matching(rows: &[PresetRow], query: &str) {
    let query = query.to_lowercase();
    for row in rows {
        let name = shown_name(&row.entry).to_lowercase();
        let note = row.entry.note.as_deref().unwrap_or_default().to_lowercase();
        row.sound
            .row
            .set_visible(name.contains(&query) || note.contains(&query));
    }
}

fn scroll_when_laid_out(viewport: &gtk::Viewport, row: &gtk::ListBoxRow) {
    let viewport = viewport.downgrade();
    let ticked = Cell::new(false);
    row.add_tick_callback(move |row, _| {
        if !ticked.replace(true) || row.height() == 0 {
            return glib::ControlFlow::Continue;
        }
        if let Some(viewport) = viewport.upgrade() {
            viewport.scroll_to(row, None);
        }
        glib::ControlFlow::Break
    });
}

fn visible_neighbour(rows: &[PresetRow], index: usize) -> Option<gtk::ListBoxRow> {
    let (before, after) = rows.split_at_checked(index).unwrap_or((rows, &[]));
    after
        .iter()
        .chain(before.iter().rev())
        .map(|row| &row.sound.row)
        .find(|row| row.get_visible())
        .cloned()
}

fn link_focus(upper: &gtk::ListBox, lower: &gtk::ListBox) {
    let below = lower.downgrade();
    upper.connect_keynav_failed(move |_, direction| match below.upgrade() {
        Some(list) if direction == gtk::DirectionType::Down => {
            focus_row(visible_rows(&list).next())
        }
        _ => glib::Propagation::Proceed,
    });
    let above = upper.downgrade();
    lower.connect_keynav_failed(move |_, direction| match above.upgrade() {
        Some(list) if direction == gtk::DirectionType::Up => focus_row(visible_rows(&list).last()),
        _ => glib::Propagation::Proceed,
    });
}

fn link_button(list: &gtk::ListBox, button: &gtk::Button) {
    let below = button.downgrade();
    list.connect_keynav_failed(move |_, direction| match below.upgrade() {
        Some(button)
            if direction == gtk::DirectionType::Down
                && button.is_mapped()
                && button.grab_focus() =>
        {
            glib::Propagation::Stop
        }
        _ => glib::Propagation::Proceed,
    });
    let above = list.downgrade();
    let go_up = gtk::CallbackAction::new(move |_, _| {
        focus_row(above.upgrade().and_then(|list| visible_rows(&list).last()))
    });
    let keys = gtk::ShortcutController::new();
    keys.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("Up|KP_Up"),
        Some(go_up),
    ));
    button.add_controller(keys);
}

fn visible_rows(list: &gtk::ListBox) -> impl Iterator<Item = gtk::ListBoxRow> {
    (0..)
        .map_while(|index| list.row_at_index(index))
        .filter(WidgetExt::get_visible)
}

fn focus_row(row: Option<gtk::ListBoxRow>) -> glib::Propagation {
    match row {
        Some(row) if row.grab_focus() => glib::Propagation::Stop,
        _ => glib::Propagation::Proceed,
    }
}

fn open_menu_from_row(row: &gtk::ListBoxRow, menu: &gtk::MenuButton) {
    let click = gtk::GestureClick::builder()
        .button(gdk::BUTTON_SECONDARY)
        .build();
    let clicked = menu.clone();
    click.connect_pressed(move |click, _, _, _| {
        if clicked.is_visible() && clicked.is_sensitive() {
            click.set_state(gtk::EventSequenceState::Claimed);
            clicked.popup();
        }
    });
    row.add_controller(click);
    let pressed = menu.clone();
    let open = gtk::CallbackAction::new(move |_, _| {
        if !(pressed.is_visible() && pressed.is_sensitive()) {
            return glib::Propagation::Proceed;
        }
        pressed.popup();
        glib::Propagation::Stop
    });
    let keys = gtk::ShortcutController::new();
    keys.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("Menu|<Shift>F10"),
        Some(open),
    ));
    row.add_controller(keys);
}

fn one_paragraph(note: &str) -> String {
    note.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn updates(view: &SoundView) -> Option<&str> {
    view.temp.as_ref()?.updates.as_deref()
}

fn stored_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    menu.append(
        Some(&tr("Save as New Preset…")),
        Some("win.new-preset-from-stored"),
    );
    menu
}

fn temp_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    menu.append(
        Some(&tr("Save as New Preset…")),
        Some("win.new-preset-from-temp"),
    );
    menu.append(Some(&tr("Discard Changes")), Some("win.discard-temp"));
    menu
}

fn preset_menu(key: &str) -> gio::Menu {
    let menu = gio::Menu::new();
    for (label, action) in [
        (tr("Edit…"), "win.edit-preset"),
        (tr("Delete"), "win.delete-preset"),
    ] {
        let item = gio::MenuItem::new(Some(&label), None);
        item.set_action_and_target_value(Some(action), Some(&key.to_variant()));
        menu.append_item(&item);
    }
    menu
}

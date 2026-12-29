use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use ampghost_protocol::Channel;
use gtk::accessible::{Property, State};
use gtk::{glib, pango};

use crate::i18n::tr;

use super::layout::SYSTEM_WINDOW_BUTTONS;

const LIT_CLASS: &str = "lit";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ChannelEntry {
    pub(super) channel: Channel,
    pub(super) name: Option<String>,
}

pub(super) struct ChannelColumn {
    root: adw::ToolbarView,
    list: gtk::ListBox,
    rows: Rc<RefCell<Vec<ChannelRow>>>,
    sensitive: Cell<bool>,
}

struct ChannelRow {
    channel: Channel,
    row: gtk::ListBoxRow,
    text: gtk::Box,
    name: gtk::Label,
}

impl ChannelColumn {
    pub(super) fn new() -> Self {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["navigation-sidebar", "channel-list"])
            .build();
        list.update_property(&[Property::Label(&tr("Channels"))]);
        let rows = Rc::new(RefCell::new(Vec::<ChannelRow>::new()));
        let activated = Rc::clone(&rows);
        list.connect_row_activated(move |list, row| {
            let channel = activated
                .borrow()
                .iter()
                .find(|entry| entry.row == *row)
                .map(|entry| entry.channel);
            if let Some(channel) = channel {
                activate(
                    list,
                    "win.enter-channel",
                    Some(&channel.label().to_variant()),
                );
            }
        });
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&list)
            .build();
        let root = adw::ToolbarView::new();
        root.add_top_bar(&narrow_header(&tr("Channels")));
        root.set_content(Some(&scroll));
        Self {
            root,
            list,
            rows,
            sensitive: Cell::new(true),
        }
    }

    pub(super) fn root(&self) -> &adw::ToolbarView {
        &self.root
    }

    pub(super) fn show(&self, entries: &[ChannelEntry], selected: Option<Channel>) {
        let same_channels = self
            .rows
            .borrow()
            .iter()
            .map(|row| row.channel)
            .eq(entries.iter().map(|entry| entry.channel));
        if !same_channels {
            self.list.remove_all();
            let rows: Vec<ChannelRow> = entries
                .iter()
                .map(|entry| ChannelRow::new(entry.channel))
                .collect();
            for row in &rows {
                self.list.append(&row.row);
            }
            *self.rows.borrow_mut() = rows;
        }
        for (row, entry) in self.rows.borrow().iter().zip(entries) {
            row.show(entry.name.as_deref());
            set_lit(&row.row, selected == Some(entry.channel));
            row.set_sensitive(self.sensitive.get());
        }
    }

    pub(super) fn set_sensitive(&self, sensitive: bool) {
        self.sensitive.set(sensitive);
        for row in self.rows.borrow().iter() {
            row.set_sensitive(sensitive);
        }
    }
}

impl ChannelRow {
    fn new(channel: Channel) -> Self {
        let label = gtk::Label::builder()
            .label(channel.label())
            .xalign(0.0)
            .css_classes(["heading"])
            .build();
        let name = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .visible(false)
            .css_classes(["caption", "dim-label"])
            .build();
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(8)
            .margin_end(8)
            .build();
        text.append(&label);
        text.append(&name);
        let row = gtk::ListBoxRow::builder().child(&text).build();
        row.update_property(&[Property::Label(channel.label())]);
        if channel == Channel::B1 {
            row.add_css_class("second-bank");
        }
        Self {
            channel,
            row,
            text,
            name,
        }
    }

    fn show(&self, name: Option<&str>) {
        let name = name.map(readable_name);
        let text = name.as_deref().unwrap_or_default();
        self.name.set_text(text);
        self.name.set_visible(name.is_some());
        self.row.set_tooltip_text(name.as_deref());
        self.row.update_property(&[Property::Description(text)]);
    }

    fn set_sensitive(&self, sensitive: bool) {
        self.text.set_sensitive(sensitive);
        self.row.set_activatable(sensitive);
    }
}

fn narrow_header(title: &str) -> adw::HeaderBar {
    let title = adw::WindowTitle::new(title, "");
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .title_widget(&title)
        .build();
    if SYSTEM_WINDOW_BUTTONS {
        title.set_visible(false);
        return header;
    }
    let window_buttons = gtk::WindowControls::new(gtk::PackType::Start);
    window_buttons
        .bind_property("empty", &title, "visible")
        .sync_create()
        .build();
    header.pack_start(&window_buttons);
    header
}

pub(super) fn readable_name(name: &str) -> String {
    let name = name.trim_end();
    if name.is_empty() {
        tr("(no name)")
    } else {
        name.to_owned()
    }
}

pub(super) fn set_lit(row: &gtk::ListBoxRow, lit: bool) {
    if lit {
        row.add_css_class(LIT_CLASS);
    } else {
        row.remove_css_class(LIT_CLASS);
    }
    row.update_state(&[State::Selected(lit.then_some(true))]);
}

pub(super) fn activate(
    widget: &impl IsA<gtk::Widget>,
    action: &str,
    target: Option<&glib::Variant>,
) {
    if let Err(error) = widget.activate_action(action, target) {
        tracing::error!(action, %error, "the window lacks an action");
    }
}

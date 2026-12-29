use adw::prelude::*;
use gtk::{gio, glib};

use crate::dialogs;
use crate::i18n::{tr, trf};
use crate::report;

const DIALOG_NAME: &str = "add-presets";
const DIALOG_WIDTH: i32 = 460;
const SPACING: i32 = 24;

struct Site {
    name: &'static str,
    host: &'static str,
    address: &'static str,
}

const SITES: [Site; 2] = [
    Site {
        name: "BOSS Tone Exchange",
        host: "bosstoneexchange.com",
        address: "https://bosstoneexchange.com/gear/katana_mk2/",
    },
    Site {
        name: "GuitarPatches",
        host: "guitarpatches.com",
        address: "https://www.guitarpatches.com/patches.php?unit=KATANAMKII",
    },
];

pub fn present(parent: &impl IsA<gtk::Window>) {
    let window: &gtk::Window = parent.upcast_ref();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(SPACING)
        .margin_start(SPACING)
        .margin_end(SPACING)
        .margin_bottom(SPACING)
        .build();
    content.append(&build_download_group(window));
    content.append(&build_import_group());
    content.append(&build_own_sound_hint());
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&content)
        .build();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&scrolled));
    let dialog = adw::Dialog::builder()
        .name(DIALOG_NAME)
        .title(tr("Add Presets"))
        .content_width(DIALOG_WIDTH)
        .child(&toolbar)
        .build();
    dialog.present(Some(window));
}

pub fn close(window: &adw::ApplicationWindow) {
    if let Some(dialog) = window.visible_dialog()
        && dialog.widget_name() == DIALOG_NAME
    {
        dialog.close();
    }
}

fn build_download_group(window: &gtk::Window) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(tr("1. Download a Tone"))
        .build();
    for site in &SITES {
        group.add(&build_site_row(window, site));
    }
    group
}

fn build_site_row(window: &gtk::Window, site: &'static Site) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(site.name)
        .subtitle(site.host)
        .activatable(true)
        .build();
    row.add_suffix(&gtk::Image::from_icon_name("adw-external-link-symbolic"));
    let window = window.downgrade();
    row.connect_activated(move |_| {
        if let Some(window) = window.upgrade() {
            open_page(&window, site.address);
        }
    });
    row
}

fn build_import_group() -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(tr("2. Import the File"))
        .build();
    let choose = adw::ButtonRow::builder()
        .title(tr("Choose File…"))
        .start_icon_name("document-open-symbolic")
        .action_name("win.import-tone")
        .build();
    choose.add_css_class("suggested-action");
    group.add(&choose);
    group
}

fn build_own_sound_hint() -> gtk::Label {
    gtk::Label::builder()
        .label(tr(
            "Made your own sound? Save it from the menu next to Stored or Temp.",
        ))
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(["caption", "dim-label"])
        .build()
}

fn open_page(window: &gtk::Window, address: &'static str) {
    let parent = window.clone();
    gtk::UriLauncher::new(address).launch(Some(window), gio::Cancellable::NONE, move |result| {
        if let Err(error) = result {
            report_failure(&parent, address, &error);
        }
    });
}

fn report_failure(window: &gtk::Window, address: &str, error: &glib::Error) {
    if error.matches(gtk::DialogError::Dismissed) || error.matches(gtk::DialogError::Cancelled) {
        tracing::debug!(%error, address, "opening the page was cancelled");
        return;
    }
    tracing::warn!(%error, address, "opening the page failed");
    dialogs::show_error(
        window,
        &tr("Cannot Open the Web Page"),
        &trf(
            "Could not open {address}: {error}",
            &[("address", address), ("error", &report::chain(error))],
        ),
    );
}

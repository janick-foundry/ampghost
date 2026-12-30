use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use ampghost_engine::{Command, Stage};
use ampghost_protocol::Channel;
use gtk::glib;

use crate::i18n::{tr, trf};
use crate::jobs::Job;

use super::channels::readable_name;
use super::layout::SYSTEM_WINDOW_BUTTONS;
use super::model::Playing;
use super::{Ui, main_menu};

const STATUS_DELAY: Duration = Duration::from_millis(300);

pub(super) type Header = (adw::HeaderBar, adw::WindowTitle, gtk::Label, gtk::Box);

pub(super) fn build_header(sounds_toggle: &gtk::Revealer) -> Header {
    let title = adw::WindowTitle::new(&tr("AmpGhost"), "");
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(!SYSTEM_WINDOW_BUTTONS)
        .title_widget(&title)
        .build();
    header.pack_start(sounds_toggle);
    let menu_button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&main_menu())
        .primary(true)
        .tooltip_text(tr("Main Menu"))
        .build();
    header.pack_end(&menu_button);
    let light = gtk::Box::builder()
        .css_classes(["conn-light", "conn-off"])
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .accessible_role(gtk::AccessibleRole::Img)
        .build();
    let status_label = gtk::Label::builder()
        .label(tr("Not connected"))
        .css_classes(["caption", "dim-label", "status-label"])
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .max_width_chars(36)
        .valign(gtk::Align::Center)
        .build();
    let status_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .margin_end(6)
        .valign(gtk::Align::Center)
        .build();
    status_box.append(&light);
    status_box.append(&status_label);
    header.pack_end(&status_box);

    (header, title, status_label, light)
}

pub(super) fn build_status_page() -> (adw::StatusPage, gtk::Button) {
    let retry_button = gtk::Button::builder()
        .label(tr("Try Again"))
        .action_name("win.reconnect")
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .build();
    let page = adw::StatusPage::builder().child(&retry_button).build();
    (page, retry_button)
}

pub(super) fn build_stack(status: &adw::StatusPage, editor: &gtk::ScrolledWindow) -> gtk::Stack {
    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .build();
    stack.add_named(status, Some("status"));
    stack.add_named(editor, Some("editor"));
    stack
}

pub(super) fn build_shared_banner() -> adw::Banner {
    adw::Banner::builder()
        .use_markup(false)
        .button_label(tr("Reload From Amp"))
        .action_name("win.reload")
        .build()
}

fn origin_text(playing: Option<&Playing>, channel: Option<Channel>) -> String {
    match (playing, channel) {
        (None, _) | (Some(Playing::Stored), None) => String::new(),
        (Some(Playing::Stored), Some(Channel::Panel)) => tr("Knobs on the amp"),
        (Some(Playing::Stored), Some(channel)) => {
            trf("Stored in {channel}", &[("channel", channel.label())])
        }
        (Some(Playing::Temp), _) => tr("Not saved"),
        (Some(Playing::Preset(_)), _) => tr("Preset"),
    }
}

impl Ui {
    pub(super) fn begin_status(&self, job: &Job) {
        if !job.shows_status() {
            return;
        }
        let text = job.status_text();
        let serial = self.status_serial.get().wrapping_add(1);
        self.status_serial.set(serial);
        let label = self.status_label.downgrade();
        let current = Rc::clone(&self.status_serial);
        let active = Rc::clone(&self.status_active);
        glib::timeout_add_local_once(STATUS_DELAY, move || {
            if let Some(label) = label.upgrade()
                && current.get() == serial
            {
                active.set(true);
                label.set_text(&text);
            }
        });
    }

    pub(super) fn show_status_now(&self, text: &str) {
        self.status_active.set(true);
        self.status_label.set_text(text);
    }

    pub(super) fn end_status(&self) {
        self.status_serial
            .set(self.status_serial.get().wrapping_add(1));
        self.status_active.set(false);
        self.refresh_light();
    }

    pub(super) fn show_stage(&self, stage: Stage) {
        let text = match stage {
            Stage::EditorMode => tr("Preparing amp…"),
            Stage::Writing { .. } => tr("Writing…"),
            Stage::Verifying { attempt: 1 } => tr("Verifying…"),
            Stage::Verifying { attempt } => trf(
                "Verifying again (attempt {attempt})…",
                &[("attempt", &attempt.to_string())],
            ),
            Stage::Rewriting { bytes } => trf(
                "Retrying: rewriting {bytes} bytes…",
                &[("bytes", &bytes.to_string())],
            ),
            Stage::WaitingForAmp { .. } => tr("Waiting for the amp to accept the switch…"),
            Stage::ProgramChange { attempt: 1, .. } => tr("Switching…"),
            Stage::ProgramChange { attempt, .. } => trf(
                "Retrying switch (attempt {attempt})…",
                &[("attempt", &attempt.to_string())],
            ),
            Stage::ConfirmingChannel { .. } => tr("Verifying channel…"),
            Stage::ReadingTemp => tr("Reading from Katana…"),
            Stage::ReadingBackup { done, total } => trf(
                "Backing up amp… {done} of {total}",
                &[("done", &done.to_string()), ("total", &total.to_string())],
            ),
            Stage::Reloading { channel } => trf(
                "Reloading {channel} from the amp…",
                &[("channel", channel.label())],
            ),
            Stage::ReadingStored {
                channel,
                done,
                total,
            } => trf(
                "Reading {channel}… {done} of {total}",
                &[
                    ("channel", channel.label()),
                    ("done", &done.to_string()),
                    ("total", &total.to_string()),
                ],
            ),
            Stage::Bouncing { channel } => trf(
                "Reloading {channel} by switching away and back…",
                &[("channel", channel.label())],
            ),
            Stage::BackingUpChannel {
                channel,
                done,
                total,
            } => trf(
                "Backing up {channel}… {done} of {total}",
                &[
                    ("channel", channel.label()),
                    ("done", &done.to_string()),
                    ("total", &total.to_string()),
                ],
            ),
            Stage::BackingUpTemp => tr("Backing up current sound…"),
            Stage::StoringChannel { channel } => {
                trf("Saving to {channel}…", &[("channel", channel.label())])
            }
            Stage::PreparingStore { channel } => trf(
                "Waiting for the Katana before saving to {channel}…",
                &[("channel", channel.label())],
            ),
            Stage::CheckingChannel { channel, .. } => {
                trf("Checking {channel}…", &[("channel", channel.label())])
            }
        };
        tracing::info!(?stage, "progress");
        let quick = matches!(stage, Stage::ProgramChange { attempt: 1, .. });
        if quick && !self.status_active.get() {
            return;
        }
        self.show_store_stage(stage);
        self.show_status_now(&text);
        if matches!(self.jobs.borrow().front(), Some(Job::Switch(_))) {
            self.refresh_sensitivity();
        }
    }

    pub(super) fn request_switch(&self, channel: Channel) {
        if self.can_play() {
            self.park_sound();
            self.send(Command::SwitchChannel(channel), Job::Switch(channel));
        }
    }

    pub(super) fn refresh_stack(&self) {
        let model = self.model.borrow();
        let searching = self.jobs.borrow().contains(&Job::Detect);
        let page = &self.status_page;
        page.set_paintable(None::<&gtk::gdk::Paintable>);
        self.retry_button.set_visible(false);
        match (&model.device, &model.image) {
            (Some(device), _) if !device.is_supported() => {
                page.set_icon_name(Some("ampghost-warning-symbolic"));
                page.set_title(&tr("This Model Is Not Supported Yet"));
                page.set_description(Some(&trf(
                    "AmpGhost does not know this amp model yet, so it will not write anything to it.\nDetected identity: {identity}",
                    &[("identity", &device.identity.hex())],
                )));
            }
            (Some(_), Some(_)) => {
                self.show_columns(true);
                self.stack.set_visible_child_name("editor");
                return;
            }
            (Some(_), None) => {
                page.set_paintable(Some(&adw::SpinnerPaintable::new(Some(page))));
                page.set_title(&tr("Reading from Katana…"));
                page.set_description(None);
            }
            (None, _) if searching || !model.failed_detect => {
                page.set_paintable(Some(&adw::SpinnerPaintable::new(Some(page))));
                page.set_title(&tr("Looking for Katana…"));
                page.set_description(None);
            }
            (None, _) => {
                page.set_icon_name(Some("ampghost-speakers-symbolic"));
                page.set_title(&tr("Katana Not Connected"));
                page.set_description(Some(&tr("Connect the amp via USB and turn it on.")));
                self.retry_button.set_visible(true);
            }
        }
        self.show_columns(false);
        self.stack.set_visible_child_name("status");
    }

    pub(super) fn refresh_header(&self) {
        let playing = self.playing();
        let model = self.model.borrow();
        let title = match (&playing, model.channel) {
            (Some(Playing::Stored), Some(Channel::Panel)) => tr("Panel"),
            _ => model
                .playing_name()
                .map_or_else(|| tr("AmpGhost"), |name| readable_name(&name)),
        };
        self.title.set_title(&title);
        self.title
            .set_subtitle(&origin_text(playing.as_ref(), model.channel));
    }

    pub(super) fn show_other_senders(&self, senders: Vec<String>) {
        self.model.borrow_mut().other_senders = senders;
        self.refresh_shared_banner();
    }

    pub(super) fn refresh_shared_banner(&self) {
        let applications = {
            let model = self.model.borrow();
            model
                .device
                .as_ref()
                .map(|_| model.other_senders.join(", "))
                .filter(|names| !names.is_empty())
        };
        if let Some(applications) = &applications {
            self.shared_banner.set_title(&trf(
                "Also connected to the Katana: {applications}. Changes made there do not show up here.",
                &[("applications", applications)],
            ));
        }
        self.shared_banner.set_revealed(applications.is_some());
    }

    pub(super) fn refresh_light(&self) {
        let busy = self.is_busy() || !self.pending.borrow().is_empty();
        let model = self.model.borrow();
        let connecting = self.jobs.borrow().contains(&Job::Detect);
        let (class, text) = match &model.device {
            None if connecting => ("conn-busy", tr("Looking for Katana…")),
            None => ("conn-off", tr("Not connected")),
            Some(device) => {
                let name = device.model_name();
                let text = if device.is_supported() {
                    trf("{model} connected", &[("model", &name)])
                } else {
                    trf("{model} connected, read-only", &[("model", &name)])
                };
                (if busy { "conn-busy" } else { "conn-ok" }, text)
            }
        };
        for name in ["conn-ok", "conn-busy", "conn-off"] {
            if name == class {
                self.light.add_css_class(name);
            } else {
                self.light.remove_css_class(name);
            }
        }
        let state = match class {
            "conn-ok" => tr("Connected"),
            "conn-busy" => tr("Busy"),
            _ => tr("Disconnected"),
        };
        self.light
            .update_property(&[gtk::accessible::Property::Label(&state)]);
        if !self.status_active.get() {
            self.status_label.set_text(&text);
        }
    }
}

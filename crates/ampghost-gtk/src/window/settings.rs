use std::collections::BTreeMap;
use std::rc::Rc;

use adw::prelude::*;
use ampghost_engine::{Command, EngineError, ParamWrite};
use ampghost_protocol::{Dt1, SettingsImage};
use gtk::glib;

use crate::amp_settings::{AmpSettingsView, OnChoose};
use crate::dialogs;
use crate::i18n::{tr, trf};
use crate::jobs::Job;
use crate::params_view::{Edit, OnChange};
use crate::report;

use super::Ui;
use super::detail::CONTINUOUS_WRITE_DEBOUNCE;

pub(super) struct AmpSettings {
    view: Rc<AmpSettingsView>,
    image: SettingsImage,
    pending: BTreeMap<&'static str, u16>,
    in_flight: BTreeMap<&'static str, u16>,
    timer: Option<glib::SourceId>,
}

impl AmpSettings {
    fn unsent(&self, id: &str) -> Option<u16> {
        self.pending
            .get(id)
            .or_else(|| self.in_flight.get(id))
            .copied()
    }

    fn cancel_timer(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
    }
}

fn param_writes(values: &BTreeMap<&'static str, u16>) -> Vec<ParamWrite> {
    values
        .iter()
        .map(|(&id, &value)| ParamWrite {
            id: id.to_owned(),
            value,
        })
        .collect()
}

impl Ui {
    pub(super) fn read_amp_settings(&self) {
        self.send_when_idle(Command::ReadSettings, Job::ReadSettings { open: true });
    }

    pub(super) fn on_settings_read(self: &Rc<Self>, job: Option<&Job>, image: SettingsImage) {
        let is_open = self.amp_settings.borrow().is_some();
        if is_open {
            if let Some(settings) = self.amp_settings.borrow_mut().as_mut() {
                settings.image = image;
            }
            self.show_amp_settings();
        } else if job == Some(&Job::ReadSettings { open: true })
            && self.window.visible_dialog().is_none()
        {
            self.open_amp_settings(image);
        }
    }

    pub(super) fn on_settings_written(&self, image: SettingsImage) {
        if let Some(settings) = self.amp_settings.borrow_mut().as_mut() {
            settings.image = image;
            settings.in_flight.clear();
        }
        self.flush_settings();
        self.show_amp_settings();
    }

    pub(super) fn apply_settings_packet(&self, packet: &Dt1) {
        let changed = self
            .amp_settings
            .borrow_mut()
            .as_mut()
            .is_some_and(|settings| settings.image.apply(packet));
        if changed {
            tracing::info!(%packet, "a setting changed on the amp");
            self.show_amp_settings();
        }
    }

    pub(super) fn on_settings_read_failed(&self, error: &EngineError) {
        self.dismiss_amp_settings();
        dialogs::show_error(
            &self.window,
            &tr("Amp Settings Not Available"),
            &trf(
                "Could not read the amp settings: {error}",
                &[("error", &report::chain(error))],
            ),
        );
    }

    pub(super) fn on_settings_write_failed(&self, error: &EngineError) {
        let text = trf(
            "Could not write the change: {error}",
            &[("error", &report::chain(error))],
        );
        let view = self.amp_settings.borrow_mut().as_mut().map(|settings| {
            settings.cancel_timer();
            settings.pending.clear();
            settings.in_flight.clear();
            Rc::clone(&settings.view)
        });
        let Some(view) = view else {
            self.toast(&text);
            return;
        };
        self.show_amp_settings();
        view.toast(&text);
        self.send(Command::ReadSettings, Job::ReadSettings { open: false });
    }

    fn flush_settings(&self) {
        let writes = {
            let mut borrowed = self.amp_settings.borrow_mut();
            let Some(settings) = borrowed.as_mut() else {
                return;
            };
            settings.cancel_timer();
            if !settings.in_flight.is_empty() {
                return;
            }
            settings.in_flight = std::mem::take(&mut settings.pending);
            param_writes(&settings.in_flight)
        };
        self.write_settings(writes);
    }

    pub(super) fn dismiss_amp_settings(&self) {
        let settings = self.amp_settings.take();
        if let Some(mut settings) = settings {
            settings.cancel_timer();
            settings.view.dialog().close();
        }
    }

    fn write_settings(&self, writes: Vec<ParamWrite>) {
        if writes.is_empty() {
            return;
        }
        tracing::info!(?writes, "writing amp settings");
        self.send(Command::WriteSettings(writes), Job::WriteSettings);
    }

    fn open_amp_settings(self: &Rc<Self>, image: SettingsImage) {
        let weak = Rc::downgrade(self);
        let on_change: OnChange = Rc::new(move |id, edit| {
            if let Some(ui) = weak.upgrade() {
                ui.edit_setting(id, edit);
            }
        });
        let weak = Rc::downgrade(self);
        let on_choose: OnChoose = Rc::new(move |values| {
            if let Some(ui) = weak.upgrade() {
                ui.choose_settings(values);
            }
        });
        let view = match AmpSettingsView::new(self.table, &on_change, &on_choose) {
            Ok(view) => Rc::new(view),
            Err(error) => {
                tracing::error!(%error, "building the amp settings dialog failed");
                self.toast(&report::chain(&error));
                return;
            }
        };
        let weak = Rc::downgrade(self);
        view.dialog().connect_closed(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.on_amp_settings_closed();
            }
        });
        *self.amp_settings.borrow_mut() = Some(AmpSettings {
            view: Rc::clone(&view),
            image,
            pending: BTreeMap::new(),
            in_flight: BTreeMap::new(),
            timer: None,
        });
        self.show_amp_settings();
        view.dialog().present(Some(&self.window));
    }

    fn on_amp_settings_closed(&self) {
        let settings = self.amp_settings.take();
        if let Some(mut settings) = settings {
            settings.cancel_timer();
            self.write_settings(param_writes(&settings.pending));
        }
    }

    fn show_amp_settings(&self) {
        let shown = self.amp_settings.borrow().as_ref().map(|settings| {
            let mut unsent = settings.in_flight.clone();
            unsent.extend(&settings.pending);
            (Rc::clone(&settings.view), settings.image.clone(), unsent)
        });
        let Some((view, image, unsent)) = shown else {
            return;
        };
        view.show(&|id| {
            unsent
                .get(id)
                .copied()
                .or_else(|| self.setting_value(&image, id))
        });
    }

    fn setting_value(&self, image: &SettingsImage, id: &str) -> Option<u16> {
        let param = self.table.get(id).ok()?;
        image.get(param.address()).map(u16::from)
    }

    fn edit_setting(self: &Rc<Self>, id: &'static str, edit: Edit) {
        match edit {
            Edit::Discrete(value) => return self.choose_settings(&[(id, value)]),
            Edit::Continuous(value) => {
                if self.stage_setting(id, value) {
                    self.schedule_settings_write();
                }
            }
            Edit::Released => self.flush_settings(),
        }
        self.show_amp_settings();
    }

    fn choose_settings(&self, values: &[(&'static str, u16)]) {
        let mut staged = false;
        for &(id, value) in values {
            staged |= self.stage_setting(id, value);
        }
        if staged {
            self.flush_settings();
        }
        self.show_amp_settings();
    }

    fn stage_setting(&self, id: &'static str, value: u16) -> bool {
        let mut borrowed = self.amp_settings.borrow_mut();
        let Some(settings) = borrowed.as_mut() else {
            return false;
        };
        let shown = settings
            .unsent(id)
            .or_else(|| self.setting_value(&settings.image, id));
        if shown == Some(value) {
            return false;
        }
        settings.pending.insert(id, value);
        true
    }

    fn schedule_settings_write(self: &Rc<Self>) {
        let ui = Rc::downgrade(self);
        let timer = glib::timeout_add_local_once(CONTINUOUS_WRITE_DEBOUNCE, move || {
            let Some(ui) = ui.upgrade() else {
                return;
            };
            if let Some(settings) = ui.amp_settings.borrow_mut().as_mut() {
                settings.timer = None;
            }
            ui.flush_settings();
        });
        if let Some(settings) = self.amp_settings.borrow_mut().as_mut() {
            settings.cancel_timer();
            settings.timer = Some(timer);
        }
    }
}

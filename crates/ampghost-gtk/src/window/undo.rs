use std::rc::Rc;

use adw::prelude::*;
use ampghost_engine::{Command, PendingStore, PresetEntry};
use ampghost_protocol::{Channel, PatchImage};
use gtk::{gio, glib};

use crate::i18n::{tr, trf};
use crate::jobs::Job;
use crate::library::shown_name;

use super::Ui;
use super::channels::readable_name;
use super::model::{Cleared, Parked, Playing, Source, Temp, editable_differs};

const OFFER_SECONDS: u32 = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Undo {
    Temp(Parked),
    Save {
        pending: PendingStore,
        temp: Option<Temp>,
    },
    Delete(PresetEntry),
    Clear(Cleared),
    Chain {
        channel: Channel,
        pattern: u8,
    },
}

impl Undo {
    fn channel(&self) -> Option<Channel> {
        match self {
            Self::Save { pending, .. } => Some(pending.channel),
            Self::Clear(cleared) => Some(cleared.channel),
            Self::Chain { channel, .. } => Some(*channel),
            Self::Temp(_) | Self::Delete(_) => None,
        }
    }

    fn forget_preset(&mut self, key: &str, stored: Option<&PatchImage>) {
        match self {
            Self::Temp(Parked { temp, .. })
            | Self::Save {
                temp: Some(temp), ..
            } => temp.forget_preset(key, stored),
            Self::Clear(cleared) => cleared.forget_preset(key, stored),
            Self::Save { temp: None, .. } | Self::Delete(_) | Self::Chain { .. } => {}
        }
    }
}

pub(super) struct Offer {
    title: String,
    undo: Undo,
    toast: Option<adw::Toast>,
}

impl Ui {
    pub(super) fn connect_offer(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.window.connect_visible_dialog_notify(move |_| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.hide_offer();
                    ui.show_offer();
                }
            });
        });
    }

    pub(super) fn offer_undo(self: &Rc<Self>, title: &str, undo: Undo) {
        self.keep_unseen_change();
        self.close_offer();
        *self.offer.borrow_mut() = Some(Offer {
            title: title.to_owned(),
            undo,
            toast: None,
        });
        self.show_offer();
    }

    fn keep_unseen_change(&self) {
        let unseen = self
            .offer
            .borrow_mut()
            .take_if(|offer| offer.toast.is_none() && matches!(offer.undo, Undo::Temp(_)));
        if let Some(Offer {
            undo: Undo::Temp(parked),
            ..
        }) = unseen
        {
            tracing::info!(name = %parked.temp.image.name(), "nobody saw this offer yet, it comes after the next one");
            self.model.borrow_mut().unoffered.push(parked);
        }
    }

    pub(super) fn show_offer(self: &Rc<Self>) {
        if self.offer.borrow().is_none() {
            let next = self.model.borrow_mut().unoffered.pop();
            if let Some(parked) = next {
                self.discard_parked(parked);
                return;
            }
        }
        self.refresh_undo_action();
        let hidden = self
            .offer
            .borrow()
            .as_ref()
            .filter(|offer| offer.toast.is_none() && self.can_undo(&offer.undo))
            .map(|offer| offer.title.clone());
        let Some(title) = hidden else {
            return;
        };
        let toast = adw::Toast::builder()
            .title(&title)
            .use_markup(false)
            .button_label(tr("Undo"))
            .action_name("win.undo")
            .priority(adw::ToastPriority::High)
            .timeout(OFFER_SECONDS)
            .build();
        let ui = Rc::downgrade(self);
        toast.connect_dismissed(move |toast| {
            if let Some(ui) = ui.upgrade() {
                ui.on_offer_dismissed(toast);
            }
        });
        if let Some(offer) = self.offer.borrow_mut().as_mut() {
            offer.toast = Some(toast.clone());
        }
        self.dismiss_latest_toast();
        self.toasts.add_toast(toast);
    }

    pub(super) fn hide_offer(&self) {
        let toast = self
            .offer
            .borrow()
            .as_ref()
            .filter(|offer| !self.can_undo(&offer.undo))
            .and_then(|offer| offer.toast.clone());
        if let Some(toast) = toast {
            toast.dismiss();
        }
    }

    fn on_offer_dismissed(self: &Rc<Self>, toast: &adw::Toast) {
        let unused = {
            let mut offered = self.offer.borrow_mut();
            match offered.as_mut() {
                Some(offer) if offer.toast.as_ref() == Some(toast) => {
                    if self.can_undo(&offer.undo) {
                        offered.take()
                    } else {
                        tracing::info!("nobody could press Undo, offering it again later");
                        offer.toast = None;
                        None
                    }
                }
                _ => None,
            }
        };
        if let Some(offer) = unused {
            self.give_up(offer.undo);
            self.show_offer();
        }
    }

    pub(super) fn withdraw_offer(&self) {
        let loading = self.jobs.borrow().iter().any(Job::plays_a_row);
        if loading || self.playing() != Some(Playing::Temp) {
            return;
        }
        let plays = |offer: &mut Offer| {
            let model = self.model.borrow();
            matches!(
                (&offer.undo, &model.image),
                (Undo::Temp(parked), Some(image))
                    if !editable_differs(model.profile(), &parked.temp.image, image)
            )
        };
        let offer = self.offer.borrow_mut().take_if(plays);
        let Some(Offer {
            undo: Undo::Temp(parked),
            toast,
            ..
        }) = offer
        else {
            return;
        };
        tracing::info!(name = %parked.temp.image.name(), "the discarded change plays after all");
        if let Some(toast) = toast {
            toast.dismiss();
        }
        self.model.borrow_mut().resume(parked.temp, true);
        self.refresh_undo_action();
    }

    pub(super) fn close_offer(&self) {
        let offer = self.offer.borrow_mut().take();
        if let Some(offer) = offer {
            if let Some(toast) = offer.toast {
                toast.dismiss();
            }
            self.give_up(offer.undo);
        }
    }

    fn close_offer_if(&self, ends: impl Fn(&Undo) -> bool) {
        let ended = self
            .offer
            .borrow()
            .as_ref()
            .is_some_and(|offer| ends(&offer.undo));
        if ended {
            self.close_offer();
        }
    }

    pub(super) fn commit_deletion(&self) {
        self.close_offer_if(|undo| matches!(undo, Undo::Delete(_)));
    }

    pub(super) fn close_chain_offer(&self) {
        self.close_offer_if(|undo| matches!(undo, Undo::Chain { .. }));
    }

    pub(super) fn close_offer_of_left_channel(&self) {
        let current = self.model.borrow().channel;
        self.close_offer_if(|undo| {
            undo.channel()
                .is_some_and(|channel| Some(channel) != current)
        });
    }

    pub(super) fn forget_preset(&self, key: &str) {
        let mut model = self.model.borrow_mut();
        model.forget_preset(key);
        if let Some(offer) = self.offer.borrow_mut().as_mut() {
            offer.undo.forget_preset(key, model.stored.as_ref());
        }
    }

    pub(super) fn is_deleted(&self, key: &str) -> bool {
        let offered =
            self.offer.borrow().as_ref().is_some_and(
                |offer| matches!(&offer.undo, Undo::Delete(entry) if entry.key == key),
            );
        offered
            || self
                .jobs
                .borrow()
                .iter()
                .any(|job| matches!(job, Job::DeletePreset { key: sent, .. } if sent == key))
    }

    fn give_up(&self, undo: Undo) {
        match undo {
            Undo::Temp(parked) => tracing::info!(
                channel = %parked.channel,
                name = %parked.temp.image.name(),
                "the discarded change is gone for good"
            ),
            Undo::Save { pending, .. } => tracing::info!(
                channel = %pending.channel,
                backup = %pending.backup,
                "the save is not offered back any more"
            ),
            Undo::Delete(entry) => {
                self.forget_preset(&entry.key);
                let name = shown_name(&entry);
                let key = entry.key;
                self.send(
                    Command::DeletePreset { key: key.clone() },
                    Job::DeletePreset { key, name },
                );
            }
            Undo::Clear(cleared) => tracing::info!(
                channel = %cleared.channel,
                backup = %cleared.backup,
                "the clear is not offered back any more"
            ),
            Undo::Chain { channel, pattern } => {
                tracing::info!(%channel, pattern, "the signal chain is not offered back any more");
            }
        }
        self.refresh_undo_action();
    }

    fn can_undo(&self, undo: &Undo) -> bool {
        if self.window.visible_dialog().is_some() {
            return false;
        }
        if matches!(undo, Undo::Delete(_)) {
            return true;
        }
        let current = self.model.borrow().channel;
        self.can_play()
            && undo
                .channel()
                .is_none_or(|channel| Some(channel) == current)
    }

    pub(super) fn refresh_undo_action(&self) {
        let enabled = self
            .offer
            .borrow()
            .as_ref()
            .is_some_and(|offer| self.can_undo(&offer.undo));
        if let Some(action) = self
            .window
            .lookup_action("undo")
            .and_then(|action| action.downcast::<gio::SimpleAction>().ok())
        {
            action.set_enabled(enabled);
        }
    }

    pub(super) fn undo(self: &Rc<Self>) {
        let offer = self
            .offer
            .borrow_mut()
            .take_if(|offer| self.can_undo(&offer.undo));
        let Some(offer) = offer else {
            return;
        };
        if let Some(toast) = offer.toast {
            toast.dismiss();
        }
        match offer.undo {
            Undo::Temp(parked) => self.put_back(parked),
            Undo::Save { pending, temp } => self.take_back_save(pending, temp),
            Undo::Delete(entry) => {
                tracing::info!(key = %entry.key, "deletion undone");
                self.model.borrow_mut().add_preset(entry);
                self.refresh_sounds();
            }
            Undo::Clear(cleared) => self.take_back_clear(cleared),
            Undo::Chain { pattern, .. } => self.write_chain(pattern, true),
        }
        self.refresh_all();
    }

    fn put_back(self: &Rc<Self>, parked: Parked) {
        let channel = parked.channel;
        tracing::info!(%channel, name = %parked.temp.image.name(), "putting the discarded change back");
        let replaced = if self.model.borrow().channel == Some(channel) {
            let replaced = self.take_temp();
            self.model.borrow_mut().keep_waiting(parked.temp);
            self.play_temp();
            replaced.map(|temp| Parked { channel, temp })
        } else {
            let replaced = self.leave_channel();
            self.model.borrow_mut().held = Some(parked);
            self.returning.set(true);
            self.send(Command::SwitchChannel(channel), Job::Switch(channel));
            replaced
        };
        if let Some(replaced) = replaced {
            self.discard_parked(replaced);
        }
    }

    fn take_back_clear(self: &Rc<Self>, cleared: Cleared) {
        let channel = cleared.channel;
        tracing::info!(%channel, backup = %cleared.backup, change = cleared.waiting.is_some(), "taking the clear back");
        let replaced = self
            .take_temp()
            .filter(|temp| editable_differs(self.profile(), &temp.image, &cleared.replaced_by));
        {
            let mut model = self.model.borrow_mut();
            model.baseline = Some(cleared.baseline);
            model.source = cleared.source;
            model.waiting = cleared.waiting;
        }
        self.restore_sound(cleared.backup);
        if let Some(temp) = replaced {
            self.discard_parked(Parked { channel, temp });
        }
    }

    fn take_back_save(self: &Rc<Self>, pending: PendingStore, temp: Option<Temp>) {
        let channel = pending.channel;
        tracing::info!(%channel, change = temp.is_some(), "taking the save back");
        let replaced = temp.as_ref().and_then(|_| self.take_temp());
        self.start_restore(pending);
        if let Some(temp) = temp {
            self.model.borrow_mut().keep_waiting(temp);
        }
        if let Some(temp) = replaced {
            self.discard_parked(Parked { channel, temp });
        }
    }

    fn leave_channel(&self) -> Option<Parked> {
        self.park_sound();
        self.model.borrow_mut().held.take()
    }

    pub(super) fn discard_parked(self: &Rc<Self>, mut parked: Parked) {
        let name = {
            let model = self.model.borrow();
            let name = model.temp_name(&parked.temp);
            tracing::info!(from = %parked.channel, now = ?model.channel, %name, "unsaved change discarded");
            let source = &mut parked.temp.source;
            if matches!(source, Source::Preset(key) if model.preset(key).is_none()) {
                *source = Source::Stored;
            }
            readable_name(&name)
        };
        let title = trf(
            "Unsaved changes to “{name}” were discarded",
            &[("name", &name)],
        );
        self.offer_undo(&title, Undo::Temp(parked));
    }

    pub(super) fn discard_temp(self: &Rc<Self>) {
        let channel = self.model.borrow().channel.filter(|_| self.can_play());
        let Some(channel) = channel else {
            return;
        };
        let played = self.playing() == Some(Playing::Temp);
        let Some(temp) = self.take_temp() else {
            return;
        };
        if played {
            self.play_stored();
        }
        self.discard_parked(Parked { channel, temp });
        self.refresh_all();
    }

    pub(super) fn delete_preset(self: &Rc<Self>, key: &str) {
        let entry = self.model.borrow().preset(key).cloned();
        let Some(entry) = entry.filter(|_| self.can_play()) else {
            return;
        };
        if self.playing() == Some(Playing::Preset(key.to_owned())) {
            self.play_stored();
            self.model.borrow_mut().source = Source::Unknown;
        }
        self.model
            .borrow_mut()
            .presets
            .retain(|listed| listed.key != key);
        self.refresh_sounds();
        let title = trf("Deleted preset “{name}”", &[("name", &shown_name(&entry))]);
        self.offer_undo(&title, Undo::Delete(entry));
        self.refresh_all();
    }
}

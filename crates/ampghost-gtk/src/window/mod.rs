use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use adw::prelude::*;
use ampghost_engine::{
    AmpSwitch, Command, DetectReport, EngineError, EngineHandle, Envelope, Event, RequestId,
    SwitchOutcome, WriteOutcome,
};
use ampghost_params::ParamTable;
use ampghost_protocol::{
    Channel, DeviceProfile, Dt1, PatchImage, PatchOffset, parse_current_channel,
};
use anyhow::{Context, Result};
use futures_channel::mpsc::UnboundedReceiver;
use futures_util::StreamExt;
use gtk::{gio, glib};

use crate::add_presets;
use crate::blocks;
use crate::bridge;
use crate::dialogs;
use crate::i18n::{tr, trf};
use crate::jobs::{Job, Jobs};
use crate::params_view::ParamsView;
use crate::report;
use crate::shortcuts::command;
use crate::tuner;

mod chain;
mod channels;
mod detail;
mod layout;
mod model;
mod presets;
mod settings;
mod sound;
mod sounds;
mod status;
mod store;
mod transfer;
mod undo;

use chain::{Card, build_blocks_row, chain_picker};
use channels::ChannelColumn;
use detail::{build_detail, build_editor};
use layout::Layout;
use model::{Model, Source, Trial, writable};
use sounds::SoundColumn;
use status::{build_header, build_shared_banner, build_stack, build_status_page};

type Handler = Box<dyn Fn(&Rc<Ui>)>;

pub struct Ui {
    table: &'static ParamTable,
    window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    title: adw::WindowTitle,
    status_active: Rc<Cell<bool>>,
    status_label: gtk::Label,
    light: gtk::Box,
    shared_banner: adw::Banner,
    channels: ChannelColumn,
    channel_split: adw::OverlaySplitView,
    sounds: SoundColumn,
    sound_split: adw::OverlaySplitView,
    sounds_open: Cell<bool>,
    backups_dir: PathBuf,
    cancel: Arc<AtomicBool>,
    save_cancelled: Cell<bool>,
    progress: RefCell<Option<store::Progress>>,
    store_result: RefCell<Option<adw::AlertDialog>>,
    stack: gtk::Stack,
    tuner_sharps: Rc<Cell<bool>>,
    status_page: adw::StatusPage,
    retry_button: gtk::Button,
    chain_box: gtk::Box,
    chain_picker: gtk::DropDown,
    extras_box: gtk::Box,
    params_holder: adw::Bin,
    detail_icon: gtk::Image,
    detail_title: gtk::Label,
    detail_subtitle: gtk::Label,
    detail_clamp: adw::Clamp,
    settings: Option<gio::Settings>,
    engine: RefCell<Option<EngineHandle>>,
    model: RefCell<Model>,
    jobs: RefCell<Jobs>,
    updating: Rc<Cell<bool>>,
    pending: RefCell<BTreeMap<&'static str, u16>>,
    write_timers: RefCell<BTreeMap<&'static str, glib::SourceId>>,
    in_flight: RefCell<BTreeMap<&'static str, u16>>,
    status_serial: Rc<Cell<u64>>,
    closing: Cell<bool>,
    cards: RefCell<Vec<Card>>,
    chain_keys: RefCell<Vec<&'static str>>,
    latest_toast: RefCell<Option<adw::Toast>>,
    opened_file: RefCell<Option<PathBuf>>,
    offer: RefCell<Option<undo::Offer>>,
    returning: Cell<bool>,
    params: RefCell<Option<ParamsView>>,
    amp_settings: RefCell<Option<settings::AmpSettings>>,
}

const OPEN_TONE_FILE: &str = "win.open-tone-file";

pub fn present(app: &adw::Application) -> Result<()> {
    let table = ampghost_params::table().context("loading the parameter table")?;
    blocks::check_table(table).context("checking the window blocks against the parameter table")?;
    let bridge = bridge::start()?;
    tracing::info!(data = %bridge.data_dir.display(), "engine started");
    let ui = Ui::build(app, table, bridge.handle, bridge.backups_dir, bridge.cancel);
    install_actions(app, &ui);
    ui.connect_opened_file();
    pump_events(&ui, bridge.events);
    let shutdown_ui = Rc::clone(&ui);
    app.connect_shutdown(move |_| shutdown_ui.stop_engine());
    ui.window.present();
    ui.send(Command::MigratePresets, Job::MigratePresets);
    ui.send(Command::ListPresets, Job::ListPresets);
    ui.send(Command::Detect, Job::Detect);
    ui.refresh_all();
    Ok(())
}

pub fn open_tone_file(window: &gtk::Window, file: &gio::File) {
    let uri = file.uri().to_variant();
    if let Err(error) = WidgetExt::activate_action(window, OPEN_TONE_FILE, Some(&uri)) {
        tracing::error!(%error, "passing the opened file to the window failed");
    }
}

fn pump_events(ui: &Rc<Ui>, mut events: UnboundedReceiver<Envelope>) {
    let ui = Rc::clone(ui);
    glib::spawn_future_local(async move {
        while let Some(envelope) = events.next().await {
            ui.handle_event(envelope);
        }
        if ui.engine.borrow().is_some() {
            tracing::warn!("engine event channel closed unexpectedly");
        } else {
            tracing::debug!("engine event channel closed");
        }
    });
}

fn install_actions(app: &adw::Application, ui: &Rc<Ui>) {
    let simple = |name: &str, handler: Handler| {
        let action = gio::SimpleAction::new(name, None);
        let handler_ui = Rc::clone(ui);
        action.connect_activate(move |_, _| handler(&handler_ui));
        ui.window.add_action(&action);
    };
    simple(
        "reload",
        Box::new(|ui| ui.send_when_idle(Command::ReadTemp, Job::ReadTemp)),
    );
    simple(
        "reconnect",
        Box::new(|ui| ui.send_when_idle(Command::Detect, Job::Detect)),
    );
    simple("tuner", Box::new(|ui| ui.open_tuner()));
    simple("save-to-channel", Box::new(Ui::save_to_channel));
    simple("clear-sound", Box::new(Ui::prompt_clear_sound));
    let show_backup = gio::SimpleAction::new("show-backup", Some(glib::VariantTy::STRING));
    let show_ui = Rc::clone(ui);
    show_backup.connect_activate(move |_, parameter| {
        if let Some(key) = parameter.and_then(glib::Variant::get::<String>) {
            show_ui.show_backup(&key);
        }
    });
    ui.window.add_action(&show_backup);
    simple("amp-settings", Box::new(|ui| ui.read_amp_settings()));
    simple("backup-amp", Box::new(Ui::choose_backup_file));
    simple("add-presets", Box::new(|ui| ui.open_add_presets()));
    simple("import-tone", Box::new(Ui::choose_tone_file));
    let open_tone_file = gio::SimpleAction::new("open-tone-file", Some(glib::VariantTy::STRING));
    let open_ui = Rc::clone(ui);
    open_tone_file.connect_activate(move |_, parameter| {
        if let Some(uri) = parameter.and_then(glib::Variant::get::<String>) {
            open_ui.open_tone_file(&gio::File::for_uri(&uri));
        }
    });
    ui.window.add_action(&open_tone_file);
    simple("export-presets", Box::new(Ui::prompt_export));
    simple("undo", Box::new(Ui::undo));
    presets::install_actions(ui);
    simple("search", Box::new(|ui| ui.search_presets()));
    simple("about", Box::new(|ui| dialogs::about(&ui.window)));
    simple("shortcuts", Box::new(|ui| dialogs::shortcuts(&ui.window)));
    simple("play-stored", Box::new(|ui| ui.play(Ui::play_stored)));
    simple("play-temp", Box::new(|ui| ui.play(Ui::play_temp)));
    let play_preset = gio::SimpleAction::new("play-preset", Some(glib::VariantTy::STRING));
    let play_ui = Rc::clone(ui);
    play_preset.connect_activate(move |_, parameter| {
        if let Some(key) = parameter.and_then(glib::Variant::get::<String>) {
            play_ui.play(|ui| ui.play_preset(&key));
        }
    });
    ui.window.add_action(&play_preset);
    let enter = gio::SimpleAction::new("enter-channel", Some(glib::VariantTy::STRING));
    let enter_ui = Rc::clone(ui);
    enter.connect_activate(move |_, parameter| {
        let channel = parameter
            .and_then(glib::Variant::get::<String>)
            .and_then(|text| text.parse::<Channel>().ok());
        if let Some(channel) = channel {
            enter_ui.enter_channel(channel);
        }
    });
    ui.window.add_action(&enter);
    let tap_tempo = gio::SimpleAction::new("tap-tempo", Some(glib::VariantTy::STRING));
    let tap_ui = Rc::clone(ui);
    tap_tempo.connect_activate(move |_, parameter| {
        let tempo = parameter
            .and_then(glib::Variant::get::<String>)
            .and_then(|key| blocks::spec(&key))
            .and_then(|spec| spec.tempo);
        if let Some(tempo) = tempo {
            tap_ui.tap_tempo(tempo);
        }
    });
    ui.window.add_action(&tap_tempo);
    let quit = gio::SimpleAction::new("quit", None);
    let quit_ui = Rc::clone(ui);
    quit.connect_activate(move |_, _| quit_ui.window.close());
    app.add_action(&quit);
    install_shortcuts(app);
}

fn install_shortcuts(app: &adw::Application) {
    app.set_accels_for_action("win.reload", &[&command("r")]);
    app.set_accels_for_action("win.save-to-channel", &[&command("s")]);
    app.set_accels_for_action("win.save-preset", &[&command("<Shift>s")]);
    app.set_accels_for_action("win.search", &[&command("f")]);
    app.set_accels_for_action("win.tuner", &[&command("t")]);
    app.set_accels_for_action("app.quit", &[&command("q")]);
    app.set_accels_for_action("window.close", &[&command("w")]);
    app.set_accels_for_action("win.shortcuts", &[&command("question")]);
}

fn main_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let tools = gio::Menu::new();
    tools.append(Some(&tr("Tuner")), Some("win.tuner"));
    menu.append_section(None, &tools);
    let amp = gio::Menu::new();
    amp.append(Some(&tr("Amp Settings…")), Some("win.amp-settings"));
    amp.append(Some(&tr("Reload From Amp")), Some("win.reload"));
    amp.append(Some(&tr("Reconnect")), Some("win.reconnect"));
    amp.append(Some(&tr("Back Up Amp…")), Some("win.backup-amp"));
    amp.append(Some(&tr("Clear Sound…")), Some("win.clear-sound"));
    menu.append_section(None, &amp);
    let about = gio::Menu::new();
    about.append(Some(&tr("Keyboard Shortcuts")), Some("win.shortcuts"));
    about.append(Some(&tr("About AmpGhost")), Some("win.about"));
    menu.append_section(None, &about);
    menu
}

const WINDOW_MIN_WIDTH: i32 = 960;

const WINDOW_MIN_HEIGHT: i32 = 600;

impl Ui {
    fn build(
        app: &adw::Application,
        table: &'static ParamTable,
        engine: EngineHandle,
        backups_dir: PathBuf,
        cancel: Arc<AtomicBool>,
    ) -> Rc<Self> {
        let sounds_toggle = layout::build_sounds_toggle();
        let (header, title, status_label, light) = build_header(&sounds_toggle.revealer);
        let chain_picker = chain_picker();
        let (chain, chain_box, output, extras_box) = build_blocks_row(&chain_picker);
        let detail = build_detail();
        let editor = build_editor(&chain, &detail.clamp, &output);

        let (status_page, retry_button) = build_status_page();
        let stack = build_stack(&status_page, &editor);
        let banner = build_shared_banner();
        let stage = layout::build_stage(&header, &banner, &stack);
        let channels = ChannelColumn::new();
        let sounds = SoundColumn::new();
        let sound_split = layout::beside_sounds(&sounds, &stage, &sounds_toggle);
        let channel_split = layout::beside_channels(channels.root(), &sound_split, &sounds_toggle);
        let toasts = adw::ToastOverlay::new();
        if layout::SYSTEM_WINDOW_BUTTONS {
            let covered = layout::under_system_window_buttons(&channel_split, &header);
            toasts.set_child(Some(&covered));
        } else {
            toasts.set_child(Some(&channel_split));
        }
        let settings = layout::settings();
        let layout = Layout::load(settings.as_ref());
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title(tr("AmpGhost"))
            .default_width(layout.width)
            .default_height(layout.height)
            .maximized(layout.maximized)
            .width_request(WINDOW_MIN_WIDTH)
            .height_request(WINDOW_MIN_HEIGHT)
            .content(&toasts)
            .build();
        window.add_breakpoint(layout::narrow_window(&sound_split));
        if ampghost_engine::DEV_BUILD {
            window.add_css_class("devel");
        }

        let ui = Rc::new(Self {
            table,
            window,
            toasts,
            title,
            status_active: Rc::new(Cell::new(false)),
            status_label,
            light,
            shared_banner: banner,
            channels,
            channel_split,
            sounds,
            sound_split,
            sounds_open: Cell::new(layout.sounds_open),
            backups_dir,
            cancel,
            save_cancelled: Cell::new(false),
            progress: RefCell::new(None),
            store_result: RefCell::new(None),
            stack,
            tuner_sharps: Rc::new(Cell::new(layout.tuner_sharps)),
            status_page,
            retry_button,
            chain_box,
            chain_picker,
            extras_box,
            params_holder: detail.holder,
            detail_icon: detail.icon,
            detail_title: detail.title,
            detail_subtitle: detail.subtitle,
            detail_clamp: detail.clamp.clone(),
            settings,
            engine: RefCell::new(Some(engine)),
            model: RefCell::new(Model {
                selected: layout.selected_block,
                ..Model::default()
            }),
            jobs: RefCell::new(Jobs::default()),
            updating: Rc::new(Cell::new(false)),
            pending: RefCell::new(BTreeMap::new()),
            write_timers: RefCell::new(BTreeMap::new()),
            in_flight: RefCell::new(BTreeMap::new()),
            status_serial: Rc::new(Cell::new(0)),
            closing: Cell::new(false),
            cards: RefCell::new(Vec::new()),
            chain_keys: RefCell::new(Vec::new()),
            latest_toast: RefCell::new(None),
            opened_file: RefCell::new(None),
            offer: RefCell::new(None),
            returning: Cell::new(false),
            params: RefCell::new(None),
            amp_settings: RefCell::new(None),
        });
        ui.connect_columns();
        ui.connect_chain_picker();
        ui.connect_offer();
        let close_ui = Rc::clone(&ui);
        ui.window
            .connect_close_request(move |_| close_ui.on_close_request());
        ui
    }

    fn on_close_request(&self) -> glib::Propagation {
        self.remember_layout();
        self.close_offer();
        if !self.pending.borrow().is_empty() || self.is_busy() {
            self.closing.set(true);
            self.cancel_write_timers();
            self.flush_writes();
            self.show_status_now(&tr("Finishing before closing…"));
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    }

    fn open_tuner(&self) {
        if self.window.visible_dialog().is_none() {
            tuner::present(&self.window, &self.tuner_sharps);
        }
    }

    fn open_add_presets(&self) {
        if self.window.visible_dialog().is_none() {
            add_presets::present(&self.window);
        }
    }

    fn stop_engine(&self) {
        if let Some(handle) = self.engine.borrow_mut().take() {
            handle.shutdown();
        }
    }

    fn send(&self, command: Command, job: Job) {
        let result = self
            .engine
            .borrow()
            .as_ref()
            .map_or(Err(EngineError::Stopped), |handle| handle.send(command));
        match result {
            Ok(request) => {
                tracing::debug!(%request, ?job, "queued");
                let starts = self.jobs.borrow().is_empty();
                let switches = matches!(job, Job::Switch(_));
                if starts {
                    self.begin_status(&job);
                }
                self.jobs.borrow_mut().push(request, job);
                if switches {
                    self.refresh_light();
                } else {
                    self.refresh_sensitivity();
                }
            }
            Err(error) => self.toast(&error.to_string()),
        }
    }

    fn send_when_idle(&self, command: Command, job: Job) {
        if !self.is_busy() {
            self.send(command, job);
        }
    }

    fn is_busy(&self) -> bool {
        self.jobs.borrow().iter().any(Job::shows_status)
    }

    fn is_blocked(&self) -> bool {
        self.progress.borrow().is_some()
            || self
                .jobs
                .borrow()
                .iter()
                .any(|job| job.shows_status() && *job != Job::WriteParams)
    }

    fn can_write(&self) -> bool {
        writable(&self.model.borrow())
    }

    fn library_ready(&self) -> bool {
        if self.can_write() {
            return true;
        }
        self.toast(&tr("Connect the Katana first"));
        false
    }

    fn replace_toast(&self, toast: adw::Toast) {
        self.dismiss_latest_toast();
        self.latest_toast.replace(Some(toast.clone()));
        self.toasts.add_toast(toast);
    }

    fn dismiss_latest_toast(&self) {
        if let Some(old) = self.latest_toast.take() {
            old.dismiss();
        }
    }

    fn announce(&self, text: &str) {
        if cfg!(not(target_os = "linux")) {
            tracing::debug!(text, "GTK cannot announce to screen readers on this system");
            return;
        }
        self.window
            .upcast_ref::<gtk::Widget>()
            .announce(text, gtk::AccessibleAnnouncementPriority::Medium);
    }

    fn toast(&self, text: &str) {
        let toast = adw::Toast::builder().title(text).use_markup(false).build();
        self.toasts.add_toast(toast);
    }

    fn finished_job(&self, request: Option<RequestId>, event: &Event) -> Option<Job> {
        let request = request.filter(|_| event.is_terminal())?;
        let job = self.jobs.borrow_mut().finish(request);
        if job.is_none() {
            tracing::debug!(%request, "answer to a request without a job");
        }
        job
    }

    fn handle_event(self: &Rc<Self>, envelope: Envelope) {
        let Envelope { request, event } = envelope;
        let job = self.finished_job(request, &event);
        let ended = job.is_some();
        let switched = matches!(job, Some(Job::Switch(_)));
        match event {
            Event::Progress(stage) => self.show_stage(stage),
            Event::Unsolicited(packet) => self.apply_unsolicited(&packet),
            Event::AmpSwitched(switch) => self.follow_amp_switch(switch),
            Event::OtherSenders(senders) => self.show_other_senders(senders),
            Event::Detected(report) => self.on_detected(report),
            Event::Reconnected(report) => self.on_reconnected(report),
            Event::Disconnected { port } => self.on_disconnected(&port),
            Event::TempRead(image) => self.on_temp_read(image),
            Event::StoredRead { channel, image } => self.on_stored_read(channel, image),
            Event::WriteVerified(outcome) => self.on_verified(job.as_ref(), outcome),
            Event::ChainWritten(outcome) => self.on_chain_written(job.as_ref(), outcome),
            Event::ChannelSwitched(outcome) => self.on_channel_switched(outcome),
            Event::BackupSaved { key, image } => {
                self.set_image(image);
                self.on_backed_up(job, key);
            }
            Event::Restored { key, outcome } => self.on_restored(&key, outcome),
            Event::TempCleared { key, image } => self.on_cleared(key, image),
            Event::PresetsSaved { keys } => self.on_batch_saved(job.as_ref(), &keys),
            Event::PresetSaved { key, name } => self.on_preset_saved(job.as_ref(), &key, &name),
            Event::PresetEdited { .. } => self.on_preset_edited(),
            Event::PresetDeleted { key } => tracing::info!(%key, "preset deleted"),
            Event::PresetApplied { key, name, outcome } => {
                self.report_retry(outcome.attempts);
                self.start_from_preset(key, outcome.image);
                self.announce(&trf("Applied “{name}”", &[("name", &name)]));
            }
            Event::Presets(entries) => self.on_presets_listed(entries),
            Event::PresetsMigrated { migrated, failed } => tracing::info!(
                migrated = migrated.len(),
                failed = failed.len(),
                "presets migrated"
            ),
            Event::OutdatedPresets(outdated) => {
                tracing::debug!(count = outdated.len(), "outdated presets listed");
            }
            Event::Backups(keys) => tracing::debug!(count = keys.len(), "backups listed"),
            Event::Failed(error) => self.on_failed(job, &error),
            Event::FullBackupRead(backup) => {
                if let Some(Job::BackupAmp(path)) = job.clone() {
                    self.write_backup(path, backup);
                }
            }
            Event::LivesetEncoded { text, patches } => self.on_liveset(job.as_ref(), text, patches),
            event @ (Event::StoredName { .. }
            | Event::ChannelBackedUp { .. }
            | Event::StoreStarted(_)
            | Event::ChannelStored(_)
            | Event::ChannelChecked(_)
            | Event::ChannelRestored(_)) => self.on_store_event(job.as_ref(), event),
            Event::SettingsRead(image) => self.on_settings_read(job.as_ref(), image),
            Event::SettingsWritten(image) => self.on_settings_written(image),
            Event::TempoTapped | Event::ShutDown => {}
        }
        if switched && self.returning.take() {
            self.play_temp();
        }
        if ended {
            self.after_job();
        }
    }

    fn on_channel_switched(self: &Rc<Self>, outcome: SwitchOutcome) {
        self.on_channel_loaded(outcome.channel, outcome.temp);
        self.dismiss_latest_toast();
        let channel = ("channel", outcome.channel.label());
        if outcome.reloaded {
            self.announce(&trf("Reloaded {channel} from the amp", &[channel]));
        } else if outcome.attempts > 1 {
            let text = trf(
                "Switched to {channel} after {attempts} attempts",
                &[channel, ("attempts", &outcome.attempts.to_string())],
            );
            self.replace_toast(adw::Toast::builder().title(&text).use_markup(false).build());
        } else {
            self.announce(&trf("Switched to {channel}", &[channel]));
        }
    }

    fn on_verified(&self, job: Option<&Job>, outcome: WriteOutcome) {
        match job {
            Some(Job::SendTone(name)) => {
                self.set_image(outcome.image);
                self.announce(&trf("Sent “{name}” to temp", &[("name", name)]));
            }
            Some(Job::PlayTemp) => {
                self.report_retry(outcome.attempts);
                self.on_temp_played(outcome.image);
            }
            _ => self.on_write_verified(outcome),
        }
    }

    fn on_liveset(self: &Rc<Self>, job: Option<&Job>, text: String, patches: usize) {
        if let Some(Job::ExportPresets(path)) = job {
            self.write_liveset(path.clone(), text, patches);
        }
    }

    fn after_job(self: &Rc<Self>) {
        if !self.jobs.borrow().contains(&Job::WriteParams) {
            self.in_flight.borrow_mut().clear();
        }
        let next = self.jobs.borrow().front().cloned();
        match next {
            Some(job) if job.shows_status() => self.begin_status(&job),
            _ => self.end_status(),
        }
        self.model.borrow_mut().before_dump = None;
        self.start_requested_save();
        if !self.is_busy() {
            self.flush_writes();
        }
        self.refresh_all();
        if self.closing.get() && !self.is_busy() && self.pending.borrow().is_empty() {
            self.window.close();
        }
    }

    fn on_detected(self: &Rc<Self>, report: DetectReport) {
        let supported = report.device.is_supported();
        tracing::info!(model = %report.device.model_name(), identity = %report.device.identity.hex(), "detected");
        self.forget_sound();
        {
            let mut model = self.model.borrow_mut();
            model.device = Some(report.device);
            model.channel = report.current_channel;
            model.failed_detect = false;
        }
        if supported {
            self.read_sounds();
            self.check_interrupted_save();
            self.read_other_names();
        }
    }

    fn on_failed(self: &Rc<Self>, job: Option<Job>, error: &EngineError) {
        if error.is_channel_left() {
            self.on_channel_left(job.as_ref(), error);
            return;
        }
        if self.on_store_failed(job.as_ref(), error) {
            return;
        }
        if job == Some(Job::RestoreSound) {
            self.model.borrow_mut().source = Source::Unknown;
        }
        if error.is_disconnect() {
            tracing::info!(
                ?job,
                error = error as &(dyn std::error::Error + 'static),
                "cancelled, the Katana is gone"
            );
            self.park_sound();
            return;
        }
        tracing::warn!(
            ?job,
            error = error as &(dyn std::error::Error + 'static),
            "command failed"
        );
        match (job, error) {
            (_, EngineError::NotFound { .. }) | (Some(Job::Detect), _) => {
                self.forget_sound();
                let mut model = self.model.borrow_mut();
                model.device = None;
                model.other_senders.clear();
                model.failed_detect = true;
            }
            (Some(Job::Switch(channel)), _) => self.on_switch_failed(channel),
            (Some(Job::Backup(_)), _) => {
                self.model.borrow_mut().trial = Trial::Idle;
                self.toast(&trf(
                    "Could not back up the current sound, nothing was changed: {error}",
                    &[("error", &report::chain(error))],
                ));
            }
            (Some(Job::WriteParams), _) => self.on_write_failed(error),
            (Some(Job::WriteChain { .. }), _) => {
                self.toast(&trf(
                    "Could not change the signal chain: {error}",
                    &[("error", &report::chain(error))],
                ));
                self.send(Command::ReadTemp, Job::ReadTemp);
            }
            (Some(Job::ApplyPreset(name)), _) => self.on_play_failed(
                &trf(
                    "Could not play “{name}”: {error}",
                    &[("name", &name), ("error", &report::chain(error))],
                ),
                error,
            ),
            (Some(Job::PlayTemp), _) => self.on_play_failed(
                &trf(
                    "Could not play the unsaved change: {error}",
                    &[("error", &report::chain(error))],
                ),
                error,
            ),
            (Some(Job::ReadStored(channel)), _) => self.on_stored_unreadable(channel, error),
            (Some(Job::DeletePreset { name, .. }), _) => self.on_library_failed(&trf(
                "Could not delete “{name}”: {error}",
                &[("name", &name), ("error", &report::chain(error))],
            )),
            (Some(Job::EditPreset(_) | Job::SavePreset { .. }), _) => {
                self.on_library_failed(&trf(
                    "Could not save the preset: {error}",
                    &[("error", &report::chain(error))],
                ));
            }
            (Some(Job::BackupAmp(_)), _) => dialogs::show_error(
                &self.window,
                &tr("Amp Backup Failed"),
                &trf(
                    "No file was written. The amp was only read, nothing was changed: {error}",
                    &[("error", &report::chain(error))],
                ),
            ),
            (Some(Job::SendTone(_)), _) => {
                self.toast(&trf(
                    "Could not send the preset to temp: {error}",
                    &[("error", &report::chain(error))],
                ));
                self.send(Command::ReadTemp, Job::ReadTemp);
            }
            (Some(Job::SaveTones { replaced, .. }), _) => self.on_batch_failed(&replaced, error),
            (Some(job @ (Job::ClearSound | Job::RestoreSound)), _) => {
                self.on_clear_failed(&job, error);
            }
            (Some(Job::TapTempo), _) => self.on_tap_failed(error),
            (Some(Job::ReadSettings { .. }), _) => self.on_settings_read_failed(error),
            (Some(Job::WriteSettings), _) => self.on_settings_write_failed(error),
            _ => self.toast(&report::chain(error)),
        }
    }

    fn on_write_failed(&self, error: &EngineError) {
        self.keep_unsent_edits();
        self.drop_pending_writes("write failed");
        self.toast(&trf(
            "Could not write the change: {error}",
            &[("error", &report::chain(error))],
        ));
        self.send(Command::ReadTemp, Job::ReadTemp);
    }

    fn on_switch_failed(&self, channel: Channel) {
        let label = ("channel", channel.label());
        let text = if self.model.borrow().channel == Some(channel) {
            trf(
                "The sound stored in {channel} could not be loaded",
                &[label],
            )
        } else {
            trf("Channel {channel} could not be selected", &[label])
        };
        let toast = adw::Toast::builder()
            .title(text)
            .button_label(tr("Try Again"))
            .action_name("win.enter-channel")
            .action_target(&channel.label().to_variant())
            .timeout(10)
            .build();
        self.toasts.add_toast(toast);
        self.send(Command::Detect, Job::Detect);
    }

    fn report_retry(&self, attempts: u8) {
        if attempts > 1 {
            self.toast(&tr("Write verified after a retry"));
        }
    }

    fn on_write_verified(&self, outcome: WriteOutcome) {
        self.report_retry(outcome.attempts);
        tracing::info!(
            attempts = outcome.attempts,
            packets = outcome.packets,
            "write verified"
        );
        self.adopt_image(outcome.image);
    }

    fn on_reconnected(self: &Rc<Self>, report: DetectReport) {
        self.announce(&trf(
            "{model} connected",
            &[("model", &report.device.model_name())],
        ));
        self.on_detected(report);
        self.refresh_all();
    }

    fn on_disconnected(self: &Rc<Self>, port: &str) {
        tracing::info!(%port, "Katana disconnected");
        self.forget_sound();
        {
            let mut model = self.model.borrow_mut();
            model.device = None;
            model.other_senders.clear();
            model.channel = None;
            model.failed_detect = true;
        }
        self.hide_offer();
        self.dismiss_amp_settings();
        self.announce(&tr("Katana disconnected"));
        self.end_status();
        self.refresh_all();
    }

    fn set_image(&self, image: PatchImage) {
        self.model.borrow_mut().image = Some(image);
    }

    fn channel(&self) -> Option<Channel> {
        self.model.borrow().channel
    }

    fn profile(&self) -> Option<&'static DeviceProfile> {
        self.model.borrow().profile()
    }

    fn adopt_image(&self, image: PatchImage) {
        let mut image = image;
        if self.chain_write_queued()
            && let (Some(profile), Some(pattern)) = (self.profile(), self.current_pattern())
            && let Ok(next) = profile.with_chain_pattern(&image, pattern)
        {
            image = next;
        }
        self.set_image(image);
    }

    fn follow_amp_switch(self: &Rc<Self>, switch: AmpSwitch) {
        let settled = self.is_channel_settled(switch.channel);
        tracing::info!(
            channel = %switch.channel,
            from_dump = switch.from_dump,
            changed = !settled,
            "taking the sound the amp sent by itself"
        );
        if settled {
            self.on_selected_channel_dumped(switch.temp);
        } else if switch.from_dump {
            self.on_channel_loaded(switch.channel, switch.temp);
        } else {
            self.on_temp_read(switch.temp);
        }
        self.refresh_all();
    }

    fn apply_unsolicited(self: &Rc<Self>, packet: &Dt1) {
        self.apply_settings_packet(packet);
        let Some(profile) = self.profile() else {
            return;
        };
        if packet.address() == profile.current_channel {
            let channel = match parse_current_channel(packet.data()) {
                Ok(channel) => {
                    tracing::info!(%channel, "amp reports its channel");
                    Some(channel)
                }
                Err(error) => {
                    tracing::warn!(%error, data = ?packet.data(), "amp reports a channel that is not understood");
                    None
                }
            };
            self.on_channel_announced(channel);
            self.refresh_playing();
            return;
        }
        let Some(start) = packet.address().distance_from(profile.format.temp_patch) else {
            return;
        };
        let mut changed = false;
        if let Some(image) = self.model.borrow_mut().image.as_mut() {
            for (position, &value) in (start..).zip(packet.data()) {
                let offset = PatchOffset::from_linear(position);
                if image.get(offset).is_some_and(|current| current != value) {
                    changed |= image.set(offset, value).is_ok();
                }
            }
        }
        if changed && !self.is_busy() {
            tracing::info!(%packet, "temp changed on the amp");
            self.refresh_all();
        }
    }

    fn refresh_all(self: &Rc<Self>) {
        self.settle();
        self.refresh_stack();
        self.refresh_playing();
        self.refresh_shared_banner();
        self.refresh_chain();
        self.refresh_params();
        self.refresh_sensitivity();
        self.close_offer_of_left_channel();
        self.withdraw_offer();
        self.show_offer();
        self.import_opened_file();
    }

    fn refresh_sensitivity(&self) {
        let writable = self.can_write();
        let busy = self.is_busy();
        let playable = self.can_play();
        self.channels.set_sensitive(playable);
        self.sounds.set_sensitive(playable);
        self.refresh_preset_actions();
        let has_presets = !self.model.borrow().presets.is_empty();
        for (name, enabled) in [
            ("amp-settings", writable && !busy),
            ("backup-amp", writable && !busy),
            ("import-tone", writable && !busy),
            ("export-presets", writable && has_presets),
            ("search", writable && has_presets),
            ("add-presets", writable),
            ("tuner", writable),
            ("enter-channel", playable),
            ("play-stored", playable),
            ("play-temp", playable),
            ("play-preset", playable),
        ] {
            if let Some(action) = self
                .window
                .lookup_action(name)
                .and_then(|action| action.downcast::<gio::SimpleAction>().ok())
            {
                action.set_enabled(enabled);
            }
        }
        self.refresh_undo_action();
        for name in ["reload", "tap-tempo", "clear-sound"] {
            if let Some(action) = self
                .window
                .lookup_action(name)
                .and_then(|action| action.downcast::<gio::SimpleAction>().ok())
            {
                action.set_enabled(writable && !busy);
            }
        }
        if let Some(action) = self
            .window
            .lookup_action("reconnect")
            .and_then(|action| action.downcast::<gio::SimpleAction>().ok())
        {
            action.set_enabled(!busy);
        }
        self.refresh_save_action();
        self.refresh_light();
        self.refresh_chain_picker();
    }
}

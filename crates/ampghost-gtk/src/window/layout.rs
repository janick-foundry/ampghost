use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use ampghost_engine::BASE_APP_ID;
use gtk::{gio, glib};

use crate::blocks;
use crate::i18n::tr;

use super::Ui;
use super::chain::TOGGLE_FADE;
use super::sounds::SoundColumn;

const WIDTH: &str = "window-width";
const HEIGHT: &str = "window-height";
const MAXIMIZED: &str = "window-maximized";
const SOUNDS_OPEN: &str = "sounds-open";
const SELECTED_BLOCK: &str = "selected-block";
const TUNER_SHARPS: &str = "tuner-sharps";

const KEYS: [&str; 6] = [
    WIDTH,
    HEIGHT,
    MAXIMIZED,
    SOUNDS_OPEN,
    SELECTED_BLOCK,
    TUNER_SHARPS,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Layout {
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) maximized: bool,
    pub(super) sounds_open: bool,
    pub(super) selected_block: &'static str,
    pub(super) tuner_sharps: bool,
}

impl Layout {
    const DEFAULT: Self = Self {
        width: 1920,
        height: 1080,
        maximized: false,
        sounds_open: true,
        selected_block: "amp",
        tuner_sharps: false,
    };

    pub(super) fn load(settings: Option<&gio::Settings>) -> Self {
        let Some(settings) = settings else {
            return Self::DEFAULT;
        };
        let block = settings.string(SELECTED_BLOCK);
        Self {
            width: settings.int(WIDTH),
            height: settings.int(HEIGHT),
            maximized: settings.boolean(MAXIMIZED),
            sounds_open: settings.boolean(SOUNDS_OPEN),
            selected_block: blocks::spec(&block)
                .map_or(Self::DEFAULT.selected_block, |spec| spec.key),
            tuner_sharps: settings.boolean(TUNER_SHARPS),
        }
    }

    fn save(&self, settings: &gio::Settings) {
        let written = [
            (WIDTH, settings.set_int(WIDTH, self.width)),
            (HEIGHT, settings.set_int(HEIGHT, self.height)),
            (MAXIMIZED, settings.set_boolean(MAXIMIZED, self.maximized)),
            (
                SOUNDS_OPEN,
                settings.set_boolean(SOUNDS_OPEN, self.sounds_open),
            ),
            (
                SELECTED_BLOCK,
                settings.set_string(SELECTED_BLOCK, self.selected_block),
            ),
            (
                TUNER_SHARPS,
                settings.set_boolean(TUNER_SHARPS, self.tuner_sharps),
            ),
        ];
        for (key, result) in written {
            if let Err(error) = result {
                tracing::warn!(key, %error, "saving the window layout failed");
            }
        }
        gio::Settings::sync();
    }
}

const CHANNELS_WIDTH: f64 = 140.0;

const SOUNDS_WIDTH: f64 = 300.0;

const NARROW_WINDOW: f64 = 1199.0;

pub(super) const SYSTEM_WINDOW_BUTTONS: bool = cfg!(target_os = "macos");

pub(super) struct SoundsToggle {
    pub(super) revealer: gtk::Revealer,
    button: gtk::ToggleButton,
}

pub(super) fn build_sounds_toggle() -> SoundsToggle {
    let button = gtk::ToggleButton::builder()
        .icon_name("sidebar-show-symbolic")
        .tooltip_text(tr("Show Sounds"))
        .build();
    let revealer = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::Crossfade)
        .transition_duration(TOGGLE_FADE)
        .child(&button)
        .build();
    SoundsToggle { revealer, button }
}

pub(super) fn build_stage(
    header: &adw::HeaderBar,
    shared_banner: &adw::Banner,
    stack: &gtk::Stack,
) -> adw::ToolbarView {
    let stage = adw::ToolbarView::new();
    stage.add_top_bar(header);
    stage.add_top_bar(shared_banner);
    stage.set_content(Some(stack));
    stage
}

pub(super) fn beside_sounds(
    sounds: &SoundColumn,
    stage: &adw::ToolbarView,
    show: &SoundsToggle,
) -> adw::OverlaySplitView {
    let split = fixed_split(sounds.root(), stage, SOUNDS_WIDTH);
    for toggle in [sounds.toggle(), &show.button] {
        toggle
            .bind_property("active", &split, "show-sidebar")
            .bidirectional()
            .build();
    }
    split
        .bind_property("show-sidebar", &show.revealer, "reveal-child")
        .invert_boolean()
        .sync_create()
        .build();
    pass_focus_on_click(sounds.toggle(), &show.button);
    pass_focus_on_click(&show.button, sounds.toggle());
    keep_focus_when_resized(&split, sounds, &show.button);
    leave_search_on_escape(&split, sounds, &show.button);
    split
}

fn leave_search_on_escape(
    split: &adw::OverlaySplitView,
    sounds: &SoundColumn,
    show_button: &gtk::ToggleButton,
) {
    let split = split.downgrade();
    let home_row = sounds.home_row();
    let show_button = show_button.downgrade();
    sounds.search_entry().connect_stop_search(move |search| {
        if !search.text().is_empty() {
            search.set_text("");
            return;
        }
        let (Some(split), Some(show_button)) = (split.upgrade(), show_button.upgrade()) else {
            return;
        };
        if split.is_collapsed() {
            split.set_show_sidebar(false);
            show_button.grab_focus();
        } else {
            home_row.borrow().grab_focus();
        }
    });
}

fn pass_focus_on_click(toggle: &gtk::ToggleButton, counterpart: &gtk::ToggleButton) {
    let counterpart = counterpart.downgrade();
    toggle.connect_clicked(move |_| {
        if let Some(counterpart) = counterpart.upgrade() {
            counterpart.grab_focus();
        }
    });
}

fn keep_focus_when_resized(
    split: &adw::OverlaySplitView,
    sounds: &SoundColumn,
    show_button: &gtk::ToggleButton,
) {
    let before_resize = Rc::new(Cell::new(None::<gtk::Widget>));
    let noted = Rc::clone(&before_resize);
    split.connect_collapsed_notify(move |split| {
        noted.set(split.root().and_then(|root| root.focus()));
    });
    let column = sounds.root().downgrade();
    let hide_button = sounds.toggle().downgrade();
    let show_button = show_button.downgrade();
    split.connect_map(move |split| {
        let (Some(focused), Some(column), Some(hide_button), Some(show_button)) = (
            before_resize.take(),
            column.upgrade(),
            hide_button.upgrade(),
            show_button.upgrade(),
        ) else {
            return;
        };
        let target = if split.shows_sidebar() && focused == show_button {
            hide_button.upcast()
        } else if !split.shows_sidebar() && focused.is_ancestor(&column) {
            show_button.upcast()
        } else {
            focused
        };
        glib::idle_add_local_once(move || {
            target.grab_focus();
        });
    });
}

pub(super) fn beside_channels(
    channels: &adw::ToolbarView,
    rest: &adw::OverlaySplitView,
    show_sounds: &SoundsToggle,
) -> adw::OverlaySplitView {
    let split = fixed_split(channels, rest, CHANNELS_WIDTH);
    split
        .bind_property("show-sidebar", &show_sounds.revealer, "visible")
        .sync_create()
        .build();
    split
}

pub(super) fn under_system_window_buttons(
    columns: &adw::OverlaySplitView,
    header: &adw::HeaderBar,
) -> gtk::Overlay {
    let buttons = gtk::WindowControls::builder()
        .side(gtk::PackType::Start)
        .use_native_controls(true)
        .valign(gtk::Align::Center)
        .build();
    let corner = gtk::Box::builder()
        .halign(gtk::Align::Start)
        .valign(gtk::Align::Start)
        .can_target(false)
        .build();
    corner.append(&buttons);
    let header_height = gtk::SizeGroup::new(gtk::SizeGroupMode::Vertical);
    header_height.add_widget(header);
    header_height.add_widget(&corner);
    let overlay = gtk::Overlay::builder().child(columns).build();
    overlay.add_overlay(&corner);
    overlay
}

fn fixed_split(
    column: &adw::ToolbarView,
    rest: &impl IsA<gtk::Widget>,
    width: f64,
) -> adw::OverlaySplitView {
    adw::OverlaySplitView::builder()
        .sidebar(column)
        .content(rest)
        .sidebar_width_unit(adw::LengthUnit::Px)
        .min_sidebar_width(width)
        .max_sidebar_width(width)
        .pin_sidebar(true)
        .show_sidebar(false)
        .enable_show_gesture(false)
        .enable_hide_gesture(false)
        .build()
}

pub(super) fn narrow_window(sounds: &adw::OverlaySplitView) -> adw::Breakpoint {
    let condition = adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        NARROW_WINDOW,
        adw::LengthUnit::Px,
    );
    let breakpoint = adw::Breakpoint::new(condition);
    breakpoint.add_setter(sounds, "collapsed", Some(&true.to_value()));
    breakpoint
}

pub(super) fn settings() -> Option<gio::Settings> {
    let schema = gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup(BASE_APP_ID, true))
        .filter(|schema| KEYS.iter().all(|key| schema.has_key(key)));
    if schema.is_none() {
        tracing::warn!(
            schema = BASE_APP_ID,
            "settings schema missing or outdated, the window layout is not remembered"
        );
    }
    schema.map(|schema| gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None))
}

impl Ui {
    pub(super) fn connect_columns(self: &Rc<Self>) {
        let collapsed_ui = Rc::downgrade(self);
        self.sound_split.connect_collapsed_notify(move |_| {
            if let Some(ui) = collapsed_ui.upgrade() {
                ui.restore_sounds();
            }
        });
        let shown_ui = Rc::downgrade(self);
        self.sound_split.connect_show_sidebar_notify(move |split| {
            if let Some(ui) = shown_ui.upgrade()
                && ui.sounds_stay_open()
            {
                ui.sounds_open.set(split.shows_sidebar());
            }
        });
    }

    fn sounds_stay_open(&self) -> bool {
        self.channel_split.shows_sidebar() && !self.sound_split.is_collapsed()
    }

    fn restore_sounds(&self) {
        self.sound_split
            .set_show_sidebar(self.sounds_stay_open() && self.sounds_open.get());
    }

    pub(super) fn show_columns(&self, shown: bool) {
        if self.channel_split.shows_sidebar() != shown {
            self.channel_split.set_show_sidebar(shown);
            self.restore_sounds();
        }
    }

    pub(super) fn search_presets(&self) {
        self.sound_split.set_show_sidebar(true);
        self.sounds.focus_search();
    }

    pub(super) fn remember_layout(&self) {
        let Some(settings) = &self.settings else {
            return;
        };
        let (width, height) = self.window.default_size();
        let layout = Layout {
            width,
            height,
            maximized: self.window.is_maximized(),
            sounds_open: self.sounds_open.get(),
            selected_block: self.model.borrow().selected,
            tuner_sharps: self.tuner_sharps.get(),
        };
        layout.save(settings);
        tracing::debug!(?layout, "window layout remembered");
    }
}

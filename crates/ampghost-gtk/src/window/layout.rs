use adw::prelude::*;
use ampghost_engine::BASE_APP_ID;
use gtk::gio;

use crate::blocks;

use super::Ui;

const WIDTH: &str = "window-width";
const HEIGHT: &str = "window-height";
const MAXIMIZED: &str = "window-maximized";
const LIBRARY_OPEN: &str = "library-open";
const SELECTED_BLOCK: &str = "selected-block";
const TUNER_SHARPS: &str = "tuner-sharps";

const KEYS: [&str; 6] = [
    WIDTH,
    HEIGHT,
    MAXIMIZED,
    LIBRARY_OPEN,
    SELECTED_BLOCK,
    TUNER_SHARPS,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Layout {
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) maximized: bool,
    pub(super) library_open: bool,
    pub(super) selected_block: &'static str,
    pub(super) tuner_sharps: bool,
}

impl Layout {
    const DEFAULT: Self = Self {
        width: 1920,
        height: 1080,
        maximized: false,
        library_open: false,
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
            library_open: settings.boolean(LIBRARY_OPEN),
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
                LIBRARY_OPEN,
                settings.set_boolean(LIBRARY_OPEN, self.library_open),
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
    pub(super) fn remember_layout(&self) {
        let Some(settings) = &self.settings else {
            return;
        };
        let (width, height) = self.window.default_size();
        let library_open = if self.content_toggle.get_visible() {
            self.split.shows_sidebar()
        } else {
            self.sidebar_restore.get()
        };
        let layout = Layout {
            width,
            height,
            maximized: self.window.is_maximized(),
            library_open,
            selected_block: self.model.borrow().selected,
            tuner_sharps: self.tuner_sharps.get(),
        };
        layout.save(settings);
        tracing::debug!(?layout, "window layout remembered");
    }
}

use std::rc::Rc;

use adw::prelude::*;
use ampghost_params::ParamsError;

use super::{Controls, PAGE_GAP, card, hint, vertical};
use crate::i18n::tr;

const AIR_FEEL: &str = "line_out_air_feel";
const CUSTOM: &str = "line_out_custom";
const SELECTED_MIC: &str = "line_out_mic";

#[derive(Debug, Clone, Copy)]
enum Sound {
    Preset {
        air_feel: u16,
        about: &'static str,
    },
    Mic {
        selected: u16,
        ids: [&'static str; 3],
    },
}

const SOUNDS: [(&str, Sound); 5] = [
    (
        "Rec",
        Sound::Preset {
            air_feel: 0,
            about: "Microphone further from the speaker, for recording",
        },
    ),
    (
        "Live",
        Sound::Preset {
            air_feel: 1,
            about: "Microphone close to the speaker, for playing live",
        },
    ),
    (
        "Blend",
        Sound::Preset {
            air_feel: 2,
            about: "Close and distant microphone together",
        },
    ),
    (
        "Mic 1",
        Sound::Mic {
            selected: 0,
            ids: [
                "line_out_mic_1_type",
                "line_out_mic_1_distance",
                "line_out_mic_1_position",
            ],
        },
    ),
    (
        "Mic 2",
        Sound::Mic {
            selected: 1,
            ids: [
                "line_out_mic_2_type",
                "line_out_mic_2_distance",
                "line_out_mic_2_position",
            ],
        },
    ),
];

impl Sound {
    fn settings(self) -> [(&'static str, u16); 2] {
        match self {
            Self::Preset { air_feel, .. } => [(CUSTOM, 0), (AIR_FEEL, air_feel)],
            Self::Mic { selected, .. } => [(CUSTOM, 1), (SELECTED_MIC, selected)],
        }
    }

    fn is_set(self, values: &dyn Fn(&str) -> Option<u16>) -> bool {
        self.settings()
            .into_iter()
            .all(|(id, value)| values(id) == Some(value))
    }
}

pub(super) struct Microphone {
    pub(super) root: gtk::Box,
    selector: adw::ToggleGroup,
    details: gtk::Stack,
    pages: Vec<gtk::Box>,
}

impl Microphone {
    pub(super) fn new(controls: &mut Controls<'_>) -> Result<Self, ParamsError> {
        let selector = build_selector(controls);
        let details = gtk::Stack::new();
        let mut pages = Vec::new();
        for (_, sound) in SOUNDS {
            let page = build_details(controls, sound)?;
            details.add_child(&page);
            pages.push(page);
        }
        let root = vertical(PAGE_GAP);
        root.append(&hint(&tr(
            "How headphones, USB recording and Line Out sound. The speaker of the amp does not change.",
        )));
        root.append(&selector);
        root.append(&details);
        Ok(Self {
            root,
            selector,
            details,
            pages,
        })
    }

    pub(super) fn show(&self, values: &dyn Fn(&str) -> Option<u16>) {
        let active = SOUNDS.iter().position(|(_, sound)| sound.is_set(values));
        self.selector.set_active(
            active
                .and_then(|index| u32::try_from(index).ok())
                .unwrap_or(gtk::INVALID_LIST_POSITION),
        );
        if let Some(page) = active.and_then(|index| self.pages.get(index)) {
            self.details.set_visible_child(page);
        }
    }
}

fn build_selector(controls: &Controls<'_>) -> adw::ToggleGroup {
    let selector = adw::ToggleGroup::builder()
        .homogeneous(true)
        .hexpand(true)
        .build();
    selector
        .upcast_ref::<gtk::Widget>()
        .update_property(&[gtk::accessible::Property::Label(&tr("Microphone"))]);
    for (name, _) in SOUNDS {
        selector.add(adw::Toggle::builder().label(tr(name)).build());
    }
    let guard = Rc::clone(&controls.guard);
    let on_choose = Rc::clone(controls.on_choose);
    selector.connect_active_notify(move |selector| {
        if guard.get() {
            return;
        }
        let chosen = usize::try_from(selector.active())
            .ok()
            .and_then(|index| SOUNDS.get(index));
        if let Some((_, sound)) = chosen {
            on_choose(&sound.settings());
        }
    });
    selector
}

fn build_details(controls: &mut Controls<'_>, sound: Sound) -> Result<gtk::Box, ParamsError> {
    let page = vertical(PAGE_GAP);
    match sound {
        Sound::Preset { about, .. } => {
            let row = adw::ActionRow::builder()
                .title(tr(about))
                .title_lines(0)
                .use_markup(false)
                .build();
            page.append(&card(&[row.upcast()]));
        }
        Sound::Mic {
            ids: [kind, distance, position],
            ..
        } => {
            page.append(&card(&[controls.row(kind, &tr("Type"))?]));
            page.append(&card(&[
                controls.row(distance, &tr("Distance from the Speaker"))?,
                controls.row(position, &tr("Distance from the Center"))?,
            ]));
        }
    }
    Ok(page)
}

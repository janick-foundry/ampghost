mod microphone;

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use ampghost_params::{ParamKind, ParamTable, ParamsError};

use crate::blocks;
use crate::fader::{self, Fader, Reading};
use crate::i18n::tr;
use crate::params_view::{self, CONTENT_WIDTH, OnChange, Updater};
use microphone::Microphone;

const PAGE_MARGIN: i32 = 24;
const PAGE_TOP_MARGIN: i32 = 8;
const PAGE_GAP: i32 = 14;
const CARD_GAP: i32 = 12;
const STRIP_GAP: i32 = 6;
const HEADING_GAP: i32 = 2;
const GRAPHIC_TRACK_MIN: i32 = 130;
const PARAMETRIC_TRACK_MIN: i32 = 84;
const VALUE_CHARS: i32 = 5;
const LEVEL_WIDTH: i32 = 68;
const EQ_SETS: [u8; 3] = [1, 2, 3];
const EQ_SET_ID: &str = "global_eq_set";

const BANDS: [(&str, &str, &str); 10] = [
    ("31hz", "31", "31 Hz"),
    ("62hz", "62", "62 Hz"),
    ("125hz", "125", "125 Hz"),
    ("250hz", "250", "250 Hz"),
    ("500hz", "500", "500 Hz"),
    ("1khz", "1k", "1 kHz"),
    ("2khz", "2k", "2 kHz"),
    ("4khz", "4k", "4 kHz"),
    ("8khz", "8k", "8 kHz"),
    ("16khz", "16k", "16 kHz"),
];
const GRAPHIC_LEVEL: &str = "level_2";
const PARAMETRIC_LEVEL: &str = "level";
const AXIS: [&str; 3] = ["+12", "0", "\u{2212}12"];

struct Choice {
    name: &'static str,
    id: &'static str,
}

struct Band {
    title: &'static str,
    gain: &'static str,
    choices: &'static [Choice],
}

const PARAMETRIC: [Band; 4] = [
    Band {
        title: "Low",
        gain: "low_gain",
        choices: &[Choice {
            name: "Cut",
            id: "low_cut",
        }],
    },
    Band {
        title: "Lo Mid",
        gain: "lo_mid_gain",
        choices: &[
            Choice {
                name: "Freq",
                id: "lo_mid_freq",
            },
            Choice {
                name: "Q",
                id: "lo_mid_q",
            },
        ],
    },
    Band {
        title: "Hi Mid",
        gain: "hi_mid_gain",
        choices: &[
            Choice {
                name: "Freq",
                id: "hi_mid_freq",
            },
            Choice {
                name: "Q",
                id: "hi_mid_q",
            },
        ],
    },
    Band {
        title: "High",
        gain: "hi_gain",
        choices: &[Choice {
            name: "Cut",
            id: "hi_cut",
        }],
    },
];

pub type OnChoose = Rc<dyn Fn(&[(&'static str, u16)])>;

struct Controls<'a> {
    table: &'static ParamTable,
    guard: Rc<Cell<bool>>,
    on_change: &'a OnChange,
    on_choose: &'a OnChoose,
    updaters: Vec<(&'static str, Updater)>,
}

impl Controls<'_> {
    fn row(&mut self, id: &str, title: &str) -> Result<gtk::Widget, ParamsError> {
        let param = self.table.get(id)?;
        let (row, update) = params_view::make_row(param, title, &self.guard, self.on_change);
        self.updaters.push((param.id(), update));
        Ok(row)
    }

    fn set_selector(&mut self) -> Result<gtk::Widget, ParamsError> {
        let param = self.table.get(EQ_SET_ID)?;
        let title = blocks::pretty_label(param.label());
        let group = match param.kind() {
            ParamKind::Enum { options } => {
                params_view::variant_group(param, options, &title, &self.guard, self.on_change)
            }
            _ => None,
        };
        let Some((group, update)) = group else {
            return Ok(card(&[self.row(EQ_SET_ID, &title)?]).upcast());
        };
        group.set_hexpand(true);
        self.updaters.push((param.id(), update));
        Ok(group.upcast())
    }

    fn fader(
        &mut self,
        id: &str,
        orientation: gtk::Orientation,
        name: &str,
        reading: Reading,
    ) -> Result<Option<(gtk::Overlay, gtk::Label)>, ParamsError> {
        let param = self.table.get(id)?;
        let fader = fader::build(
            param,
            orientation,
            name,
            reading,
            &self.guard,
            self.on_change,
        );
        let Some(Fader {
            root,
            value,
            update,
        }) = fader
        else {
            tracing::warn!(id, "this parameter takes no fader");
            return Ok(None);
        };
        self.updaters.push((param.id(), update));
        Ok(Some((root, value)))
    }

    fn drop_down(&mut self, id: &str) -> Result<Option<gtk::DropDown>, ParamsError> {
        let param = self.table.get(id)?;
        let ParamKind::Enum { options } = param.kind() else {
            tracing::warn!(id, "this parameter takes no choice");
            return Ok(None);
        };
        let name = blocks::pretty_label(param.label());
        let (drop_down, update) =
            params_view::drop_down(param, options, &name, &self.guard, self.on_change);
        self.updaters.push((param.id(), update));
        Ok(Some(drop_down))
    }

    fn strip(&mut self, id: &str, name: &str, height: i32) -> Result<gtk::Box, ParamsError> {
        let strip = vertical(STRIP_GAP);
        strip.set_hexpand(true);
        if let Some((fader, value)) =
            self.fader(id, gtk::Orientation::Vertical, name, Reading::Bare)?
        {
            value.set_width_chars(VALUE_CHARS);
            fader.set_vexpand(true);
            fader.set_size_request(-1, height);
            fader.set_halign(gtk::Align::Center);
            strip.append(&value);
            strip.append(&fader);
        }
        Ok(strip)
    }

    fn graphic(&mut self, set: u8) -> Result<gtk::Box, ParamsError> {
        let bands = horizontal(0);
        bands.set_homogeneous(true);
        bands.set_hexpand(true);
        for (id, short, name) in BANDS {
            let strip = self.strip(&set_id(set, id), name, GRAPHIC_TRACK_MIN)?;
            strip.append(&band_label(short));
            bands.append(&strip);
        }
        let name = tr("Level");
        let level = self.strip(&set_id(set, GRAPHIC_LEVEL), &name, GRAPHIC_TRACK_MIN)?;
        level.set_hexpand(false);
        level.set_size_request(LEVEL_WIDTH, -1);
        level.append(&band_label(&name));
        let body = fader_card();
        body.append(&axis());
        body.append(&bands);
        body.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        body.append(&level);
        Ok(body)
    }

    fn parametric(&mut self, set: u8) -> Result<gtk::Box, ParamsError> {
        let rows = gtk::SizeGroup::new(gtk::SizeGroupMode::Vertical);
        let bands = horizontal(0);
        bands.set_homogeneous(true);
        bands.set_hexpand(true);
        for band in &PARAMETRIC {
            let id = set_id(set, band.gain);
            let name = blocks::pretty_label(self.table.get(&id)?.label());
            let column = self.column(&id, &tr(band.title), &name)?;
            let choices = gtk::Grid::builder()
                .row_spacing(STRIP_GAP)
                .column_spacing(STRIP_GAP)
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Start)
                .build();
            for (row, choice) in (0..).zip(band.choices) {
                if let Some(drop_down) = self.drop_down(&set_id(set, choice.id))? {
                    drop_down.set_halign(gtk::Align::Start);
                    let label = gtk::Label::builder()
                        .label(tr(choice.name))
                        .xalign(0.0)
                        .css_classes(["dim-label", "caption"])
                        .build();
                    choices.attach(&label, 0, row, 1, 1);
                    choices.attach(&drop_down, 1, row, 1, 1);
                }
            }
            rows.add_widget(&choices);
            column.append(&choices);
            bands.append(&column);
        }
        let name = tr("Level");
        let level = self.column(&set_id(set, PARAMETRIC_LEVEL), &name, &name)?;
        level.set_hexpand(false);
        level.set_size_request(LEVEL_WIDTH, -1);
        let spacer = vertical(0);
        rows.add_widget(&spacer);
        level.append(&spacer);
        let body = fader_card();
        body.append(&bands);
        body.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        body.append(&level);
        Ok(body)
    }

    fn column(&mut self, id: &str, title: &str, name: &str) -> Result<gtk::Box, ParamsError> {
        let column = self.strip(id, name, PARAMETRIC_TRACK_MIN)?;
        column.prepend(
            &gtk::Label::builder()
                .label(title)
                .css_classes(["heading"])
                .build(),
        );
        Ok(column)
    }

    fn global_eq(&mut self) -> Result<GlobalEq, ParamsError> {
        let switch = self.row("global_eq_eq_on_off", &tr("Global EQ"))?;
        set_subtitle(&switch, &tr("Applies to every sound on the amp"));
        let root = vertical(PAGE_GAP);
        root.append(&card(&[switch]));
        root.append(&self.set_selector()?);
        let sets = gtk::Stack::new();
        sets.set_vexpand(true);
        let mut pages = Vec::new();
        let mut eq_sets = Vec::new();
        for set in EQ_SETS {
            let type_id = set_id(set, "type");
            let choices = horizontal(CARD_GAP);
            choices.set_homogeneous(true);
            for id in [&type_id, &set_id(set, "position")] {
                let title = blocks::pretty_label(self.table.get(id)?.label());
                choices.append(&card(&[self.row(id, &title)?]));
            }
            let parametric = self.parametric(set)?;
            let graphic = self.graphic(set)?;
            let types = gtk::Stack::new();
            types.set_vexpand(true);
            types.add_child(&parametric);
            types.add_child(&graphic);
            let page = vertical(PAGE_GAP);
            page.append(&choices);
            page.append(&types);
            sets.add_child(&page);
            pages.push(page);
            eq_sets.push(EqSet {
                type_id,
                types,
                pages: [parametric, graphic],
            });
        }
        root.append(&sets);
        Ok(GlobalEq {
            root,
            sets,
            pages,
            eq_sets,
        })
    }

    fn slider(
        &mut self,
        id: &str,
        title: &str,
        caption: Option<&str>,
    ) -> Result<gtk::Box, ParamsError> {
        let block = vertical(HEADING_GAP);
        if let Some((fader, value)) =
            self.fader(id, gtk::Orientation::Horizontal, title, Reading::WithUnit)?
        {
            let top = horizontal(CARD_GAP);
            let name = gtk::Label::builder()
                .label(title)
                .xalign(0.0)
                .hexpand(true)
                .wrap(true)
                .build();
            top.append(&name);
            top.append(&value);
            block.append(&top);
            block.append(&fader);
        }
        if let Some(caption) = caption {
            block.append(&hint(caption));
        }
        Ok(block)
    }

    fn usb(&mut self) -> Result<gtk::Box, ParamsError> {
        let to_computer = slider_card();
        to_computer.append(&self.slider(
            "usb_effect_out_level",
            &tr("Guitar with Effects"),
            None,
        )?);
        to_computer.append(&self.slider(
            "usb_dry_out_level",
            &tr("Dry Guitar"),
            Some(&tr("The tuner listens to this one")),
        )?);
        let loop_back = self.row("usb_loop_back", &tr("Loop Back"))?;
        set_subtitle(
            &loop_back,
            &tr(
                "Adds the sound of the computer to the recording. Can howl if the recording application also plays its input.",
            ),
        );
        let from_computer = slider_card();
        from_computer.append(&self.slider("usb_mix_level", &tr("Music and Other Sound"), None)?);
        from_computer.append(&self.slider(
            "usb_to_effect_level",
            &tr("Dry Guitar through the Effects"),
            Some(&tr("Plays a recorded dry guitar through the amp again")),
        )?);
        let page = vertical(PAGE_GAP);
        page.append(&heading(
            &tr("To the Computer"),
            &tr("What a recording application hears"),
        ));
        page.append(&to_computer);
        page.append(&card(&[loop_back]));
        page.append(&heading(
            &tr("From the Computer"),
            &tr("What the computer plays into the amp"),
        ));
        page.append(&from_computer);
        Ok(page)
    }
}

struct EqSet {
    type_id: String,
    types: gtk::Stack,
    pages: [gtk::Box; 2],
}

struct GlobalEq {
    root: gtk::Box,
    sets: gtk::Stack,
    pages: Vec<gtk::Box>,
    eq_sets: Vec<EqSet>,
}

pub struct AmpSettingsView {
    dialog: adw::Dialog,
    toasts: adw::ToastOverlay,
    global_eq: GlobalEq,
    microphone: Microphone,
    guard: Rc<Cell<bool>>,
    updaters: Vec<(&'static str, Updater)>,
}

impl AmpSettingsView {
    pub fn new(
        table: &'static ParamTable,
        on_change: &OnChange,
        on_choose: &OnChoose,
    ) -> Result<Self, ParamsError> {
        let guard = Rc::new(Cell::new(true));
        let mut controls = Controls {
            table,
            guard: Rc::clone(&guard),
            on_change,
            on_choose,
            updaters: Vec::new(),
        };

        let global_eq = controls.global_eq()?;
        let usb = controls.usb()?;
        let microphone = Microphone::new(&mut controls)?;
        let stack = adw::ViewStack::new();
        stack.add_titled(
            &scrolled_page(&global_eq.root),
            Some("global-eq"),
            &tr("Global EQ"),
        );
        stack.add_titled(&scrolled_page(&usb), Some("usb"), &tr("USB"));
        stack.add_titled(
            &scrolled_page(&microphone.root),
            Some("microphone"),
            &tr("Microphone"),
        );
        let (dialog, toasts) = build_dialog(&stack);
        guard.set(false);
        Ok(Self {
            dialog,
            toasts,
            global_eq,
            microphone,
            guard,
            updaters: controls.updaters,
        })
    }

    pub fn dialog(&self) -> &adw::Dialog {
        &self.dialog
    }

    pub fn toast(&self, text: &str) {
        let toast = adw::Toast::builder().title(text).use_markup(false).build();
        self.toasts.add_toast(toast);
    }

    pub fn show(&self, values: &dyn Fn(&str) -> Option<u16>) {
        let previous = self.guard.replace(true);
        for (id, update) in &self.updaters {
            if let Some(value) = values(id) {
                update(value);
            }
        }
        self.global_eq.show(values);
        self.microphone.show(values);
        self.guard.set(previous);
    }
}

impl GlobalEq {
    fn show(&self, values: &dyn Fn(&str) -> Option<u16>) {
        if let Some(page) = values(EQ_SET_ID).and_then(|set| self.pages.get(usize::from(set))) {
            self.sets.set_visible_child(page);
        }
        for set in &self.eq_sets {
            if let Some(page) =
                values(&set.type_id).and_then(|kind| set.pages.get(usize::from(kind)))
            {
                set.types.set_visible_child(page);
            }
        }
    }
}

fn build_dialog(stack: &adw::ViewStack) -> (adw::Dialog, adw::ToastOverlay) {
    let header = adw::HeaderBar::builder()
        .title_widget(&adw::InlineViewSwitcher::builder().stack(stack).build())
        .build();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(stack));
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&toolbar));
    let dialog = adw::Dialog::builder()
        .title(tr("Amp Settings"))
        .content_width(CONTENT_WIDTH)
        .child(&toasts)
        .build();
    (dialog, toasts)
}

fn scrolled_page(content: &gtk::Box) -> gtk::ScrolledWindow {
    content.set_margin_top(PAGE_TOP_MARGIN);
    content.set_margin_start(PAGE_MARGIN);
    content.set_margin_end(PAGE_MARGIN);
    content.set_margin_bottom(PAGE_MARGIN);
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(content)
        .build()
}

fn set_id(set: u8, name: &str) -> String {
    format!("global_eq_{set}_{name}")
}

fn vertical(spacing: i32) -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(spacing)
        .build()
}

fn horizontal(spacing: i32) -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(spacing)
        .build()
}

fn card(rows: &[gtk::Widget]) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    for row in rows {
        list.append(row);
    }
    list
}

fn fader_card() -> gtk::Box {
    let body = horizontal(STRIP_GAP);
    body.add_css_class("card");
    body.add_css_class("fader-card");
    body
}

fn slider_card() -> gtk::Box {
    let body = vertical(CARD_GAP);
    body.add_css_class("card");
    body.add_css_class("slider-card");
    body
}

fn band_label(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .css_classes(["caption-heading", "dim-label"])
        .build()
}

fn axis() -> gtk::Box {
    let marks = gtk::CenterBox::builder()
        .orientation(gtk::Orientation::Vertical)
        .vexpand(true)
        .build();
    let [top, middle, bottom] = AXIS.map(|text| {
        gtk::Label::builder()
            .label(text)
            .xalign(1.0)
            .css_classes(["numeric", "caption", "dim-label"])
            .build()
    });
    marks.set_start_widget(Some(&top));
    marks.set_center_widget(Some(&middle));
    marks.set_end_widget(Some(&bottom));
    let column = vertical(STRIP_GAP);
    column.append(&gtk::Label::builder().css_classes(["fader-value"]).build());
    column.append(&marks);
    column.append(&band_label(""));
    column
}

fn heading(title: &str, text: &str) -> gtk::Box {
    let heading = vertical(HEADING_GAP);
    heading.append(
        &gtk::Label::builder()
            .label(title)
            .xalign(0.0)
            .css_classes(["heading"])
            .build(),
    );
    heading.append(&hint(text));
    heading
}

fn hint(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .css_classes(["dim-label", "caption"])
        .build()
}

fn set_subtitle(row: &gtk::Widget, text: &str) {
    let Some(switch) = row.downcast_ref::<adw::SwitchRow>() else {
        tracing::warn!(text, "this kind of row takes no subtitle");
        return;
    };
    switch.set_subtitle(text);
    switch.set_subtitle_lines(0);
}

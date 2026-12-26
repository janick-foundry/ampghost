use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use ampghost_tuner::{KatanaAudio, Note, Reading, Tuner, TunerError};
use futures_channel::mpsc::unbounded;
use futures_util::StreamExt;
use gtk::glib;

use crate::i18n::{tr, trf};
use crate::report;

const IN_TUNE_CENTS: f64 = 3.0;
const SCALE_CENTS: f64 = 50.0;
const DIALOG_WIDTH: i32 = 360;
const DIALOG_HEIGHT: i32 = 300;
const SCALE_HEIGHT: i32 = 36;
const MARKER_RADIUS: f64 = 9.0;
const FLATS: &str = "flats";
const SHARPS: &str = "sharps";

struct View {
    pages: gtk::Stack,
    failure: adw::StatusPage,
    below: gtk::Label,
    note: gtk::Label,
    above: gtk::Label,
    scale: gtk::DrawingArea,
    cents: Rc<Cell<Option<f64>>>,
    hint: gtk::Label,
    sharps: Rc<Cell<bool>>,
}

pub fn present(parent: &impl IsA<gtk::Widget>, sharps: &Rc<Cell<bool>>) {
    let view = View::new(sharps);
    let header = adw::HeaderBar::new();
    header.pack_start(&build_naming_toggle(sharps));
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&view.pages));
    let dialog = adw::Dialog::builder()
        .title(tr("Tuner"))
        .content_width(DIALOG_WIDTH)
        .content_height(DIALOG_HEIGHT)
        .child(&toolbar)
        .build();

    let (sender, mut readings) = unbounded();
    let tuner = Tuner::start(
        Box::new(KatanaAudio),
        Box::new(move |reading| {
            if sender.unbounded_send(reading).is_err() {
                tracing::debug!("tuner dialog is gone");
            }
        }),
    );
    match tuner {
        Ok(tuner) => {
            let running = RefCell::new(Some(tuner));
            dialog.connect_closed(move |_| drop(running.take()));
        }
        Err(error) => view.show_failure(&error),
    }
    let open_dialog = dialog.clone();
    glib::spawn_future_local(async move {
        while let Some(reading) = readings.next().await {
            match reading {
                Reading::Silence => view.show_silence(),
                Reading::Tone(note) => view.show_note(note),
                Reading::Failed(TunerError::Disconnected) => {
                    open_dialog.close();
                }
                Reading::Failed(error) => view.show_failure(&error),
            }
        }
    });
    dialog.present(Some(parent));
}

impl View {
    fn new(sharps: &Rc<Cell<bool>>) -> Self {
        let below = build_neighbour();
        let note = gtk::Label::builder().css_classes(["tuner-note"]).build();
        let above = build_neighbour();
        let notes = gtk::CenterBox::builder()
            .start_widget(&below)
            .center_widget(&note)
            .end_widget(&above)
            .build();
        let cents = Rc::new(Cell::new(None));
        let scale = build_scale(&cents);
        let hint = gtk::Label::builder().css_classes(["tuner-hint"]).build();
        let tuning = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .valign(gtk::Align::Center)
            .margin_start(24)
            .margin_end(24)
            .margin_bottom(24)
            .build();
        tuning.append(&notes);
        tuning.append(&scale);
        tuning.append(&hint);
        let failure = adw::StatusPage::builder()
            .icon_name("ampghost-warning-symbolic")
            .title(tr("Tuner Not Available"))
            .css_classes(["compact"])
            .build();
        let pages = gtk::Stack::new();
        pages.add_child(&tuning);
        pages.add_child(&failure);
        let view = Self {
            pages,
            failure,
            below,
            note,
            above,
            scale,
            cents,
            hint,
            sharps: Rc::clone(sharps),
        };
        view.show_silence();
        view
    }

    fn show_silence(&self) {
        self.show([""; 3], None, &tr("Play a string"));
    }

    fn show_note(&self, note: Note) {
        let distance = format!("{:.0}", note.cents.abs());
        let hint = if note.cents.abs() <= IN_TUNE_CENTS {
            tr("In tune")
        } else if note.cents < 0.0 {
            trf("↑ −{cents} cents", &[("cents", &distance)])
        } else {
            trf("↓ +{cents} cents", &[("cents", &distance)])
        };
        let names = [note.below, note.name, note.above].map(|name| {
            if self.sharps.get() {
                name.sharp
            } else {
                name.flat
            }
        });
        self.show(names, Some(note.cents), &hint);
    }

    fn show(&self, [below, note, above]: [&str; 3], cents: Option<f64>, hint: &str) {
        let in_tune = cents.is_some_and(|cents| cents.abs() <= IN_TUNE_CENTS);
        for widget in [
            self.note.upcast_ref::<gtk::Widget>(),
            self.scale.upcast_ref(),
            self.hint.upcast_ref(),
        ] {
            if in_tune {
                widget.add_css_class("in-tune");
            } else {
                widget.remove_css_class("in-tune");
            }
        }
        self.below.set_text(below);
        self.note.set_text(note);
        self.above.set_text(above);
        self.hint.set_text(hint);
        self.cents.set(cents);
        self.scale.queue_draw();
    }

    fn show_failure(&self, error: &TunerError) {
        let description = match error {
            TunerError::Busy => tr("Another application is using the audio input of the Katana."),
            TunerError::NotFound => tr("The audio input of the Katana was not found."),
            error => trf(
                "The tuner stopped: {error}",
                &[("error", &report::chain(error))],
            ),
        };
        self.failure
            .set_description(Some(&glib::markup_escape_text(&description)));
        self.pages.set_visible_child(&self.failure);
    }
}

fn build_neighbour() -> gtk::Label {
    gtk::Label::builder()
        .css_classes(["tuner-neighbour", "dim-label"])
        .build()
}

fn build_naming_toggle(sharps: &Rc<Cell<bool>>) -> adw::ToggleGroup {
    let group = adw::ToggleGroup::new();
    group
        .upcast_ref::<gtk::Widget>()
        .update_property(&[gtk::accessible::Property::Label(&tr("Note Names"))]);
    for (name, label, tooltip) in [
        (FLATS, "Eb", tr("Name notes with flats")),
        (SHARPS, "D#", tr("Name notes with sharps")),
    ] {
        group.add(
            adw::Toggle::builder()
                .name(name)
                .label(label)
                .tooltip(tooltip)
                .build(),
        );
    }
    group.set_active_name(Some(if sharps.get() { SHARPS } else { FLATS }));
    let sharps = Rc::clone(sharps);
    group.connect_active_name_notify(move |group| {
        sharps.set(group.active_name().is_some_and(|name| name == SHARPS));
    });
    group
}

fn build_scale(cents: &Rc<Cell<Option<f64>>>) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_height(SCALE_HEIGHT)
        .css_classes(["tuner-scale"])
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let cents = Rc::clone(cents);
    area.set_draw_func(move |area, cr, width, height| {
        if let Err(error) = draw_scale(area, cr, f64::from(width), f64::from(height), cents.get()) {
            tracing::debug!(%error, "drawing the tuner scale");
        }
    });
    area
}

fn draw_scale(
    area: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    width: f64,
    height: f64,
    cents: Option<f64>,
) -> Result<(), gtk::cairo::Error> {
    let color = area.color();
    let paint = |opacity: f64| {
        cr.set_source_rgba(
            f64::from(color.red()),
            f64::from(color.green()),
            f64::from(color.blue()),
            f64::from(color.alpha()) * opacity,
        );
    };
    let middle = (height / 2.0).floor() + 0.5;
    let center = (width / 2.0).floor() + 0.5;
    paint(0.35);
    cr.set_line_width(1.0);
    cr.move_to(MARKER_RADIUS, middle);
    cr.line_to(width - MARKER_RADIUS, middle);
    cr.move_to(center, 0.0);
    cr.line_to(center, height);
    cr.stroke()?;
    if let Some(cents) = cents {
        let reach = center - MARKER_RADIUS;
        let offset = (cents / SCALE_CENTS).clamp(-1.0, 1.0) * reach;
        paint(1.0);
        cr.arc(
            center + offset,
            middle,
            MARKER_RADIUS,
            0.0,
            std::f64::consts::TAU,
        );
        cr.fill()?;
    }
    Ok(())
}

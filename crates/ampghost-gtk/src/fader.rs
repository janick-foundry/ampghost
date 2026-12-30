use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use ampghost_params::{Param, ParamKind};
use gtk::{cairo, glib, graphene};

use crate::params_view::{self, OnChange, Updater};

const TICK_REACH: f64 = 9.0;
const TICK_ALPHA: f64 = 0.3;
const TRACK_ALPHA: f64 = 0.15;
const TRACK_WIDTH: f64 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    Bare,
    WithUnit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layer {
    Track,
    Fill,
}

impl Layer {
    fn css_class(self) -> &'static str {
        match self {
            Self::Track => "fader-track",
            Self::Fill => "fader-fill",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Range {
    raw_min: u16,
    raw_max: u16,
    signed: bool,
}

impl Range {
    fn of(param: &Param) -> Option<Self> {
        match param.kind() {
            &ParamKind::Range {
                raw_min,
                raw_max,
                disp_min,
                ..
            } => Some(Self {
                raw_min,
                raw_max,
                signed: disp_min < 0.0,
            }),
            _ => None,
        }
    }

    fn zero(self) -> u16 {
        u16::midpoint(self.raw_min, self.raw_max)
    }
}

pub struct Fader {
    pub root: gtk::Overlay,
    pub value: gtk::Label,
    pub update: Updater,
}

pub fn build(
    param: &'static Param,
    orientation: gtk::Orientation,
    name: &str,
    reading: Reading,
    guard: &Rc<Cell<bool>>,
    on_change: &OnChange,
) -> Option<Fader> {
    let range = Range::of(param)?;
    let value = gtk::Label::builder()
        .css_classes(["numeric", "fader-value"])
        .build();
    if reading == Reading::WithUnit {
        value.add_css_class("dim-label");
    }
    let label = value.clone();
    let show = Rc::new(move |raw| {
        label.set_text(&text(param, range, reading, raw));
        if reading == Reading::Bare {
            if raw == range.zero() {
                label.add_css_class("dim-label");
            } else {
                label.remove_css_class("dim-label");
            }
        }
    });
    let (scale, update) = params_view::bound_scale(
        param,
        (range.raw_min, range.raw_max),
        orientation,
        name,
        show,
        guard,
        on_change,
    );
    scale.set_has_origin(false);
    scale.set_inverted(orientation == gtk::Orientation::Vertical);
    scale.add_css_class("fader");
    let root = gtk::Overlay::builder()
        .child(&layer(&scale, Layer::Track))
        .build();
    root.add_overlay(&layer(&scale, Layer::Fill));
    root.add_overlay(&scale);
    root.set_measure_overlay(&scale, true);
    Some(Fader {
        root,
        value,
        update,
    })
}

fn text(param: &Param, range: Range, reading: Reading, raw: u16) -> String {
    let described = param.describe(raw);
    let shown = match reading {
        Reading::Bare => described.split(' ').next().unwrap_or(&described),
        Reading::WithUnit => &described,
    };
    if range.signed && raw > range.zero() {
        format!("+{shown}")
    } else {
        shown.replace('-', "\u{2212}")
    }
}

fn layer(scale: &gtk::Scale, layer: Layer) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .can_target(false)
        .css_classes([layer.css_class()])
        .build();
    area.set_draw_func(glib::clone!(
        #[weak]
        scale,
        move |area, cr, _, _| {
            if let Err(error) = paint(area, &scale, layer, cr) {
                tracing::debug!(%error, "drawing a fader");
            }
        }
    ));
    scale.adjustment().connect_value_changed(glib::clone!(
        #[weak]
        area,
        move |_| area.queue_draw()
    ));
    area
}

fn paint(
    area: &gtk::DrawingArea,
    scale: &gtk::Scale,
    layer: Layer,
    cr: &cairo::Context,
) -> Result<(), cairo::Error> {
    let Some(origin) = scale.compute_point(area, &graphene::Point::zero()) else {
        return Ok(());
    };
    let vertical = scale.orientation() == gtk::Orientation::Vertical;
    let trough = scale.range_rect();
    let (knob_start, knob_end) = scale.slider_range();
    let (start, length, across, shift, aside) = if vertical {
        let across = trough.x() + trough.width() / 2;
        (trough.y(), trough.height(), across, origin.y(), origin.x())
    } else {
        let across = trough.y() + trough.height() / 2;
        (trough.x(), trough.width(), across, origin.x(), origin.y())
    };
    let shift = f64::from(shift);
    let start = f64::from(start) + shift;
    let end = start + f64::from(length);
    let zero = f64::midpoint(start, end);
    let knob = f64::midpoint(f64::from(knob_start), f64::from(knob_end)) + shift;
    let across = f64::from(across) + f64::from(aside);
    let point = |along: f64, sideways: f64| {
        if vertical {
            (across + sideways, along)
        } else {
            (along, across + sideways)
        }
    };
    let line = |from: (f64, f64), to: (f64, f64)| {
        cr.move_to(from.0, from.1);
        cr.line_to(to.0, to.1);
        cr.stroke()
    };

    let color = area.color();
    cr.set_line_width(TRACK_WIDTH);
    if layer == Layer::Fill {
        set_color(cr, color, 1.0);
        return line(point(zero, 0.0), point(knob, 0.0));
    }
    let cap = TRACK_WIDTH / 2.0;
    cr.set_line_cap(cairo::LineCap::Round);
    set_color(cr, color, TRACK_ALPHA);
    line(point(start + cap, 0.0), point(end - cap, 0.0))?;

    cr.set_line_width(1.0);
    cr.set_line_cap(cairo::LineCap::Butt);
    set_color(cr, color, TICK_ALPHA);
    let tick = zero.floor() + 0.5;
    line(point(tick, -TICK_REACH), point(tick, TICK_REACH))
}

fn set_color(cr: &cairo::Context, color: gtk::gdk::RGBA, alpha: f64) {
    cr.set_source_rgba(
        f64::from(color.red()),
        f64::from(color.green()),
        f64::from(color.blue()),
        f64::from(color.alpha()) * alpha,
    );
}

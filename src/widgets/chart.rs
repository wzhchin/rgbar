use core::f64;
use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;

use crate::prelude::*;

use crate::datahodler::ring::Ring;

#[derive(Clone, PartialEq, Eq)]
pub enum LineType {
    Fill,
}

#[derive(Clone, Debug)]
pub enum BaselineType {
    FixedPercent(f64),
    Upon,
}

#[derive(Clone)]
#[allow(dead_code)]
pub struct Column<E: Into<f64> + Clone> {
    id: String,
    threshold: E,
    ring: Ring<E>,
    color: RGBA,
    baseline_type: BaselineType,
    height_percent: f64,
    line_type: LineType,
}

impl<E: Into<f64> + Clone> Column<E> {
    pub fn new(id: &str, threshold: E, ring_size: usize, color: RGBA) -> Self {
        Column {
            id: id.to_string(),
            threshold,
            ring: Ring::new(ring_size),
            color,
            baseline_type: BaselineType::Upon,
            height_percent: 1.0,
            line_type: LineType::Fill,
        }
    }

    pub fn with_baseline(mut self, baseline_type: BaselineType) -> Self {
        self.baseline_type = baseline_type;
        self
    }

    pub fn with_height_percent(mut self, height_percent: f64) -> Self {
        self.height_percent = height_percent;
        self
    }

    pub fn add_value(&self, value: E) {
        self.ring.add(value);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum OverlayAlign {
    Left,
    Center,
    Right,
}

pub struct Chart<E: Into<f64> + Clone> {
    drawing_area: gtk::DrawingArea,
    line_width: f64,
    phondata: PhantomData<E>,
    pub drawing_box: gtk::Box,
    columns: Vec<Column<E>>,
    overlay_text: Rc<RefCell<Option<String>>>,
    overlay_align: OverlayAlign,
    overlay_line_spacing: Option<i32>,
}

impl<E: Into<f64> + Clone + 'static> Chart<E> {
    fn new() -> Self {
        let drawing_area = gtk::DrawingArea::builder()
            .vexpand(false)
            .hexpand(true)
            .build();
        drawing_area.add_events(EventMask::BUTTON_PRESS_MASK);

        let drawing_box = gtk::Box::builder().build();

        drawing_box.pack_start(&drawing_area, true, true, 0);
        drawing_box.style_context().add_class("chart");

        Self {
            drawing_area,
            line_width: 1.0,
            phondata: Default::default(),
            drawing_box,
            columns: vec![],
            overlay_text: Rc::new(RefCell::new(None)),
            overlay_align: OverlayAlign::Left,
            overlay_line_spacing: None,
        }
    }

    pub fn draw_in_seconds(&self, secs: u32) {
        let columns = self.columns.clone();
        let line_width = self.line_width;
        let overlay_text = self.overlay_text.clone();
        let overlay_align = self.overlay_align;
        let overlay_line_spacing = self.overlay_line_spacing;
        self.drawing_area.connect_draw(clone!(
            @strong columns,
            @strong line_width,
            @strong overlay_text =>
            move |da, cr| {
                Self::draw(
                    &columns,
                    line_width,
                    overlay_text.borrow().as_deref(),
                    overlay_align,
                    overlay_line_spacing,
                    da,
                    cr,
                );
                Propagation::Proceed
            }
        ));

        let drawing_area = self.drawing_area.clone();
        timeout_add_seconds_local(secs, move || {
            drawing_area.queue_draw();

            ControlFlow::Continue
        });
    }

    pub fn set_overlay_text(&self, text: Option<String>) {
        *self.overlay_text.borrow_mut() = text;
        self.drawing_area.queue_draw();
    }

    fn draw(
        columns: &Vec<Column<E>>,
        line_width: f64,
        overlay_text: Option<&str>,
        overlay_align: OverlayAlign,
        overlay_line_spacing: Option<i32>,
        da: &DrawingArea,
        cr: &gtk::cairo::Context,
    ) {
        let alloc = da.allocation();

        let alloc_w = alloc.width();
        let alloc_h = alloc.height();
        if alloc_w <= 0 || alloc_h <= 0 {
            return;
        }

        let _ = cr.save();
        Self::clip_rounded_rect(cr, alloc_w as f64, alloc_h as f64, 5.0);

        cr.set_line_width(line_width);

        let max_column_size = columns.iter().map(|s| s.ring.size).max().unwrap_or(30);
        let interval = 1.0 / (max_column_size.saturating_sub(1).max(1) as f64);

        let max_x_idx = alloc_w as usize;
        let mut sum_heights_percent = vec![0.; max_x_idx + 1];
        let mut curx;

        let mut prev_alloc_ys: Option<Vec<(f64, f64)>> = None;

        for column in columns {
            let (ys, _max_y) = Self::scale(column);

            if ys.len() <= 1 {
                continue;
            }

            curx = 0;

            let mut alloc_ys: Vec<(f64, f64)> = Vec::with_capacity(alloc_w as usize);
            let def_baseline = alloc_h;

            for (i, yt) in ys.iter().enumerate() {
                // get x and y
                let alloc_x = i as f64 * interval * alloc_w as f64;
                let alloc_x_idx = (alloc_x as usize).min(max_x_idx);
                let base_percent = match column.baseline_type {
                    BaselineType::FixedPercent(base) => base,
                    BaselineType::Upon => sum_heights_percent[alloc_x_idx],
                };

                let y_percent = base_percent + yt * column.height_percent;

                // build sum_heights_percent
                if let BaselineType::Upon = column.baseline_type {
                    let last_x = curx;
                    let last_y = sum_heights_percent[last_x];

                    let step = if alloc_x_idx > curx {
                        (y_percent - last_y) / (alloc_x - curx as f64)
                    } else {
                        0.
                    };
                    for x in last_x..=alloc_x_idx {
                        sum_heights_percent[x] = last_y + (x - last_x) as f64 * step;
                        curx = x;
                    }

                    if last_x == 0 {
                        sum_heights_percent[0] = y_percent;
                    }
                }

                let alloc_x = alloc_w as f64 - alloc_x;

                let alloc_y = (1. - y_percent) * alloc_h as f64;
                alloc_ys.push((alloc_x, alloc_y));

                if i == 0 {
                    cr.move_to(alloc_x, alloc_y);
                } else {
                    cr.line_to(alloc_x, alloc_y);
                }
            }

            let stroke_alpha = (column.color.alpha() * 2.4).clamp(0.85, 0.95);
            cr.set_source_rgba(
                column.color.red(),
                column.color.green(),
                column.color.blue(),
                stroke_alpha,
            );

            if LineType::Fill == column.line_type {
                cr.stroke_preserve().unwrap();

                match column.baseline_type {
                    BaselineType::FixedPercent(baseline) => {
                        let base = 1. - baseline;
                        if let Some((x, _)) = alloc_ys.last() {
                            cr.line_to(*x, alloc_h as f64 * base);
                        }
                        if let Some((x, _)) = alloc_ys.first() {
                            cr.line_to(*x, alloc_h as f64 * base);
                        }
                    }
                    BaselineType::Upon => {
                        if let Some(vec) = prev_alloc_ys.as_ref() {
                            for (x, y) in vec.iter().rev() {
                                cr.line_to(*x, *y);
                            }
                        } else {
                            if let Some((x, _)) = alloc_ys.last() {
                                cr.line_to(*x, def_baseline as f64);
                            }
                            if let Some((x, _)) = alloc_ys.first() {
                                cr.line_to(*x, def_baseline as f64);
                            }
                        }

                        if let Some((x, y)) = alloc_ys.first() {
                            cr.line_to(*x, *y);
                        }
                    }
                }

                cr.set_source_rgba(
                    column.color.red(),
                    column.color.green(),
                    column.color.blue(),
                    column.color.alpha(),
                );
                cr.fill().unwrap();
            } else {
                cr.stroke().unwrap();
            }

            prev_alloc_ys.replace(alloc_ys);
        }

        if let Some(text) = overlay_text {
            let layout = da.create_pango_layout(Some(text));
            let pango_align = match overlay_align {
                OverlayAlign::Left => gtk::pango::Alignment::Left,
                OverlayAlign::Center => gtk::pango::Alignment::Center,
                OverlayAlign::Right => gtk::pango::Alignment::Right,
            };
            layout.set_alignment(pango_align);
            if let Some(spacing) = overlay_line_spacing {
                layout.set_spacing(spacing * gtk::pango::SCALE);
            }
            let (text_w, text_h) = layout.pixel_size();
            let x = match overlay_align {
                OverlayAlign::Left => 4.0,
                OverlayAlign::Center => (alloc_w - text_w) as f64 / 2.0,
                OverlayAlign::Right => (alloc_w - text_w - 4).max(0) as f64,
            };
            let y = (alloc_h - text_h) as f64 / 2.0;

            gtk::render_layout(&da.style_context(), cr, x, y, &layout);
        }

        let _ = cr.restore();
    }

    fn clip_rounded_rect(cr: &gtk::cairo::Context, width: f64, height: f64, radius: f64) {
        let r = radius.min(width / 2.0).min(height / 2.0).max(0.0);
        if r <= 0.0 {
            cr.rectangle(0.0, 0.0, width, height);
            cr.clip();
            return;
        }
        let pi = std::f64::consts::PI;
        cr.new_sub_path();
        cr.arc(width - r, r, r, -pi / 2.0, 0.0);
        cr.arc(width - r, height - r, r, 0.0, pi / 2.0);
        cr.arc(r, height - r, r, pi / 2.0, pi);
        cr.arc(r, r, r, pi, 3.0 * pi / 2.0);
        cr.close_path();
        cr.clip();
    }

    fn scale(column: &Column<E>) -> (Vec<f64>, f64) {
        let originals: Vec<f64> = column
            .ring
            .get_all()
            .into_iter()
            .map(|e| e.into())
            .collect();

        let threshold_def: f64 = column.threshold.clone().into();
        let mut true_threshold = threshold_def;

        for h in originals.as_slice() {
            true_threshold = f64::max(*h, true_threshold);
        }

        let vec = originals
            .into_iter()
            .rev()
            .map(|h| {
                let sh = h / true_threshold;
                f64::min(1.0, sh)
            })
            .collect();

        (vec, true_threshold)
    }

    pub fn with_width(self, width: i32) -> Self {
        self.drawing_area.set_width_request(width);

        self
    }

    pub fn with_class(self, class_name: &str) -> Self {
        self.drawing_area.style_context().add_class(class_name);

        self
    }

    pub fn with_overlay_align(mut self, align: OverlayAlign) -> Self {
        self.overlay_align = align;

        self
    }

    pub fn with_overlay_line_spacing(mut self, spacing_px: i32) -> Self {
        self.overlay_line_spacing = Some(spacing_px);

        self
    }

    pub fn with_line_width(mut self, line_width: f64) -> Self {
        self.line_width = line_width;

        self
    }

    pub fn with_columns(mut self, columns: Column<E>) -> Self {
        if !self.columns.is_empty() && self.columns[0].ring.size != columns.ring.size {
            log::warn!("the columns should have same sizes.");
        }

        self.columns.push(columns);
        self
    }

    pub(crate) fn builder() -> Self {
        Self::new()
    }
}

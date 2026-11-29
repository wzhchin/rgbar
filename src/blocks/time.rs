use std::cell::{Cell, RefCell};
use std::rc::Rc;

use chin_tools::AResult;
#[cfg(feature = "chinese")]
use chinese_lunisolar_calendar::LunisolarDate;
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, Timelike, Weekday};

use crate::datahodler::channel::DualChannel;
use crate::prelude::*;
use crate::widgets::dropdown::DropdownFactory;
use crate::window::WidgetShareInfo;

use super::Block;

#[derive(Clone)]
pub enum TimeIn {}

#[derive(Clone)]
pub enum TimeOut {
    #[cfg(feature = "chinese")]
    Chinese {
        year: String,
        month: String,
        day: String,
    },
    Westen(String, String),
}

pub struct TimeBlock {
    dualchannel: DualChannel<TimeOut, TimeIn>,
}

impl TimeBlock {
    pub fn new() -> Self {
        Self {
            dualchannel: DualChannel::new(100),
        }
    }

    fn get_wes_time() -> (String, String, u32) {
        let now: DateTime<Local> = Local::now();

        (
            now.format("%m-%d %a").to_string(),
            now.format("%H:%M:%S").to_string(),
            now.hour(),
        )
    }

    #[cfg(feature = "chinese")]
    fn get_chinese_date() -> (String, String, String) {
        let now: DateTime<Local> = Local::now();

        let date = LunisolarDate::from_date(now);

        match date {
            Ok(date) => (
                date.to_lunar_year().to_string(),
                date.to_lunar_month().to_string(),
                date.to_lunar_day().to_string(),
            ),
            Err(_) => ("Unknown".to_string(), "Error".to_string(), "".into()),
        }
    }
}

impl Block for TimeBlock {
    type Out = TimeOut;

    type In = TimeIn;

    fn run(&mut self) -> AResult<()> {
        let sender = self.dualchannel.get_out_sender();
        #[cfg(feature = "chinese")]
        let hour = std::cell::RefCell::new(0);

        timeout_add_seconds_local(1, move || {
            let (d, t, _h) = Self::get_wes_time();

            sender.send(TimeOut::Westen(d, t)).unwrap();

            #[cfg(feature = "chinese")]
            {
                let oldt = hour.replace(_h);
                if oldt != _h && _h >= 11 {
                    let d = Self::get_chinese_date();
                    sender
                        .send(TimeOut::Chinese {
                            year: d.0,
                            month: d.1,
                            day: d.2,
                        })
                        .unwrap();
                }
            }

            ControlFlow::Continue
        });

        Ok(())
    }

    fn widget(&self, _share_info: &WidgetShareInfo) -> gtk::Widget {
        let wes = Self::get_wes_time();
        let date_container = gtk::Label::builder()
            .label(format!("{} {}", wes.0, wes.1))
            .vexpand(false)
            .build();
        date_container.style_context().add_class("time-date");

        {
            let wes_date = date_container.clone();
            let mut mreceiver = self.dualchannel.get_out_receiver();
            MainContext::ref_thread_default().spawn_local(async move {
                loop {
                    if let Ok(msg) = mreceiver.recv().await {
                        match msg {
                            #[cfg(feature = "chinese")]
                            TimeOut::Chinese { year, month, day } => {
                                let cn_date = format!("{year}年 {month} {day}");
                                wes_date.set_tooltip_text(Some(cn_date.as_str()));
                            }
                            TimeOut::Westen(d, t) => {
                                wes_date.set_label(format!("{} {}", d, t).as_str());
                            }
                        }
                    }
                }
            });
        }

        date_container.upcast()
    }

    fn dropdown(&self, _share_info: &WidgetShareInfo) -> Option<DropdownFactory> {
        let dualchannel = self.dualchannel.clone();
        Some(Rc::new(move || build_calendar_dropdown(dualchannel.clone())))
    }
}

struct CalendarState {
    view_year: i32,
    view_month: u32,
    today: NaiveDate,
    selected: NaiveDate,
}

fn shift_month(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let total = year * 12 + (month as i32 - 1) + delta;
    (total.div_euclid(12), (total.rem_euclid(12) + 1) as u32)
}

fn weekday_cn(weekday: Weekday) -> &'static str {
    match weekday {
        Weekday::Mon => "星期一",
        Weekday::Tue => "星期二",
        Weekday::Wed => "星期三",
        Weekday::Thu => "星期四",
        Weekday::Fri => "星期五",
        Weekday::Sat => "星期六",
        Weekday::Sun => "星期日",
    }
}

fn format_date_meta(date: NaiveDate) -> String {
    let iso_week = date.iso_week().week();
    let day_of_year = date.ordinal();
    #[allow(unused_mut)]
    let mut text = format!(
        "{}  ·  {}  ·  W{:02}  ·  第 {} 天",
        date.format("%Y-%m-%d"),
        weekday_cn(date.weekday()),
        iso_week,
        day_of_year
    );

    #[cfg(feature = "chinese")]
    if let Ok(lunar) = LunisolarDate::from_date(date) {
        text.push_str(&format!(
            "  ·  {}{}",
            lunar.to_lunar_month(),
            lunar.to_lunar_day()
        ));
    }

    text
}

fn build_calendar_dropdown(dualchannel: DualChannel<TimeOut, TimeIn>) -> gtk::Widget {
    let now = Local::now();
    let today = now.date_naive();

    let state = Rc::new(RefCell::new(CalendarState {
        view_year: today.year(),
        view_month: today.month(),
        today,
        selected: today,
    }));

    let root = gtk::Box::new(Orientation::Vertical, 10);
    root.style_context().add_class("cal-dropdown");

    // ── Header: Live Clock + Today's Date ────────────────────────
    let header = gtk::Box::new(Orientation::Horizontal, 16);
    header.style_context().add_class("cal-header");

    let clock_label = gtk::Label::new(Some(&now.format("%H:%M:%S").to_string()));
    clock_label.set_halign(gtk::Align::Start);
    clock_label.set_valign(gtk::Align::Center);
    clock_label.style_context().add_class("cal-clock");

    let date_col = gtk::Box::new(Orientation::Vertical, 1);
    date_col.set_valign(gtk::Align::Center);

    let today_main_label = gtk::Label::new(Some(&format!(
        "{}年{}月{}日",
        today.year(),
        today.month(),
        today.day()
    )));
    today_main_label.set_halign(gtk::Align::End);
    today_main_label.style_context().add_class("cal-date-main");

    let today_sub_label = gtk::Label::new(Some(&format!(
        "{}  ·  W{:02}",
        weekday_cn(today.weekday()),
        today.iso_week().week()
    )));
    today_sub_label.set_halign(gtk::Align::End);
    today_sub_label.style_context().add_class("cal-date-sub");

    date_col.pack_start(&today_main_label, false, false, 0);
    date_col.pack_start(&today_sub_label, false, false, 0);

    header.pack_start(&clock_label, true, true, 0);
    header.pack_end(&date_col, false, false, 0);
    root.pack_start(&header, false, false, 0);

    let sep_top = gtk::Separator::new(Orientation::Horizontal);
    sep_top.style_context().add_class("dropdown-separator");
    root.pack_start(&sep_top, false, false, 0);

    // ── Month Navigation Bar ─────────────────────────────────────
    let nav_row = gtk::Box::new(Orientation::Horizontal, 6);
    nav_row.style_context().add_class("cal-nav");

    let month_label = gtk::Label::new(None);
    month_label.set_halign(gtk::Align::Start);
    month_label.style_context().add_class("cal-month-title");

    let prev_btn = gtk::Button::with_label("‹");
    prev_btn.style_context().add_class("cal-nav-btn");

    let today_btn = gtk::Button::with_label("今天");
    today_btn.style_context().add_class("cal-today-btn");

    let next_btn = gtk::Button::with_label("›");
    next_btn.style_context().add_class("cal-nav-btn");

    let nav_btns = gtk::Box::new(Orientation::Horizontal, 4);
    nav_btns.pack_start(&prev_btn, false, false, 0);
    nav_btns.pack_start(&today_btn, false, false, 0);
    nav_btns.pack_start(&next_btn, false, false, 0);

    nav_row.pack_start(&month_label, true, true, 0);
    nav_row.pack_end(&nav_btns, false, false, 0);
    root.pack_start(&nav_row, false, false, 0);

    // ── Calendar Grid (Week # + Mon..Sun × 6 rows) ───────────────
    let grid = gtk::Grid::new();
    grid.set_row_spacing(3);
    grid.set_column_spacing(3);
    grid.set_column_homogeneous(false);
    grid.style_context().add_class("cal-grid");

    let week_hdr = gtk::Label::new(Some("周"));
    week_hdr.style_context().add_class("cal-weeknum-header");
    grid.attach(&week_hdr, 0, 0, 1, 1);

    let weekday_headers = ["一", "二", "三", "四", "五", "六", "日"];
    for (col, title) in weekday_headers.iter().enumerate() {
        let lbl = gtk::Label::new(Some(title));
        lbl.style_context().add_class("cal-weekday");
        if col >= 5 {
            lbl.style_context().add_class("cal-weekday-weekend");
        }
        grid.attach(&lbl, (col + 1) as i32, 0, 1, 1);
    }

    let mut week_labels: Vec<gtk::Label> = Vec::with_capacity(6);
    let mut day_buttons: Vec<(gtk::Button, Rc<Cell<NaiveDate>>)> = Vec::with_capacity(42);

    for row in 0..6 {
        let w_lbl = gtk::Label::new(None);
        w_lbl.style_context().add_class("cal-weeknum");
        grid.attach(&w_lbl, 0, (row + 1) as i32, 1, 1);
        week_labels.push(w_lbl);

        for col in 0..7 {
            let btn = gtk::Button::with_label("");
            btn.style_context().add_class("cal-day");
            grid.attach(&btn, (col + 1) as i32, (row + 1) as i32, 1, 1);
            day_buttons.push((btn, Rc::new(Cell::new(today))));
        }
    }

    let grid_event_box = EventBox::new();
    grid_event_box.set_visible_window(false);
    grid_event_box.add_events(EventMask::SCROLL_MASK | EventMask::SMOOTH_SCROLL_MASK);
    grid_event_box.add(&grid);
    root.pack_start(&grid_event_box, false, false, 0);

    // ── Footer: Selected Date Metadata ───────────────────────────
    let sep_bottom = gtk::Separator::new(Orientation::Horizontal);
    sep_bottom.style_context().add_class("dropdown-separator");
    root.pack_start(&sep_bottom, false, false, 0);

    let footer_label = gtk::Label::new(None);
    footer_label.set_halign(gtk::Align::Start);
    footer_label.style_context().add_class("cal-footer");
    root.pack_start(&footer_label, false, false, 0);

    // ── Render Helper ────────────────────────────────────────────
    let week_labels = Rc::new(week_labels);
    let day_buttons = Rc::new(day_buttons);

    let render: Rc<dyn Fn()> = {
        let state = state.clone();
        let month_label = month_label.clone();
        let footer_label = footer_label.clone();
        let week_labels = week_labels.clone();
        let day_buttons = day_buttons.clone();

        Rc::new(move || {
            let st = state.borrow();
            month_label.set_text(&format!("{} 年 {:02} 月", st.view_year, st.view_month));
            footer_label.set_text(&format_date_meta(st.selected));

            let Some(first_day) = NaiveDate::from_ymd_opt(st.view_year, st.view_month, 1) else {
                return;
            };
            let leading = first_day.weekday().num_days_from_monday() as i64;
            let grid_start = first_day - Duration::days(leading);

            for row in 0..6 {
                let row_start = grid_start + Duration::days((row * 7) as i64);
                week_labels[row].set_text(&format!("{:02}", row_start.iso_week().week()));

                for col in 0..7 {
                    let idx = row * 7 + col;
                    let cell_date = grid_start + Duration::days(idx as i64);
                    let (ref btn, ref cell_store) = day_buttons[idx];
                    cell_store.set(cell_date);
                    btn.set_label(&cell_date.day().to_string());

                    let ctx = btn.style_context();
                    for cls in [
                        "cal-day-other",
                        "cal-day-weekend",
                        "cal-day-today",
                        "cal-day-selected",
                    ] {
                        ctx.remove_class(cls);
                    }

                    let in_month =
                        cell_date.year() == st.view_year && cell_date.month() == st.view_month;
                    if !in_month {
                        ctx.add_class("cal-day-other");
                    } else if col >= 5 {
                        ctx.add_class("cal-day-weekend");
                    }
                    if cell_date == st.today {
                        ctx.add_class("cal-day-today");
                    }
                    if cell_date == st.selected && cell_date != st.today {
                        ctx.add_class("cal-day-selected");
                    }
                }
            }
        })
    };

    render();

    // ── Wire Day Cell Clicks ─────────────────────────────────────
    for (btn, cell_store) in day_buttons.iter() {
        let state_click = state.clone();
        let render_click = render.clone();
        let cell_date_ref = cell_store.clone();
        btn.connect_clicked(move |_| {
            let clicked_date = cell_date_ref.get();
            {
                let mut st = state_click.borrow_mut();
                st.selected = clicked_date;
                st.view_year = clicked_date.year();
                st.view_month = clicked_date.month();
            }
            render_click();
        });
    }

    // ── Wire Month Navigation Buttons & Scroll Wheel ─────────────
    {
        let state_prev = state.clone();
        let render_prev = render.clone();
        prev_btn.connect_clicked(move |_| {
            {
                let mut st = state_prev.borrow_mut();
                let (y, m) = shift_month(st.view_year, st.view_month, -1);
                st.view_year = y;
                st.view_month = m;
            }
            render_prev();
        });
    }

    {
        let state_next = state.clone();
        let render_next = render.clone();
        next_btn.connect_clicked(move |_| {
            {
                let mut st = state_next.borrow_mut();
                let (y, m) = shift_month(st.view_year, st.view_month, 1);
                st.view_year = y;
                st.view_month = m;
            }
            render_next();
        });
    }

    {
        let state_today = state.clone();
        let render_today = render.clone();
        today_btn.connect_clicked(move |_| {
            let now_date = Local::now().date_naive();
            {
                let mut st = state_today.borrow_mut();
                st.today = now_date;
                st.selected = now_date;
                st.view_year = now_date.year();
                st.view_month = now_date.month();
            }
            render_today();
        });
    }

    {
        let state_scroll = state.clone();
        let render_scroll = render.clone();
        let last_scroll = Cell::new(std::time::Instant::now() - std::time::Duration::from_secs(1));
        grid_event_box.connect_scroll_event(move |_, ev| {
            let delta = match ev.direction() {
                gtk::gdk::ScrollDirection::Up => -1,
                gtk::gdk::ScrollDirection::Down => 1,
                gtk::gdk::ScrollDirection::Smooth => {
                    if let Some((_, dy)) = ev.scroll_deltas() {
                        if dy > 0.15 {
                            1
                        } else if dy < -0.15 {
                            -1
                        } else {
                            0
                        }
                    } else {
                        0
                    }
                }
                _ => 0,
            };
            if delta != 0 {
                let now = std::time::Instant::now();
                if now.duration_since(last_scroll.get())
                    >= std::time::Duration::from_millis(180)
                {
                    last_scroll.set(now);
                    {
                        let mut st = state_scroll.borrow_mut();
                        let (y, m) = shift_month(st.view_year, st.view_month, delta);
                        st.view_year = y;
                        st.view_month = m;
                    }
                    render_scroll();
                }
                Propagation::Stop
            } else {
                Propagation::Proceed
            }
        });
    }

    // ── Live Clock Update While Open ─────────────────────────────
    let alive = Rc::new(Cell::new(true));
    {
        let alive_destroy = alive.clone();
        root.connect_destroy(move |_| {
            alive_destroy.set(false);
        });
    }

    {
        let mut receiver = dualchannel.out_sender.new_receiver();
        let alive_live = alive.clone();
        let state_live = state.clone();
        let render_live = render.clone();

        MainContext::ref_thread_default().spawn_local(async move {
            loop {
                let msg = match receiver.recv().await {
                    Ok(msg) => msg,
                    Err(async_broadcast::RecvError::Overflowed(_)) => continue,
                    Err(async_broadcast::RecvError::Closed) => break,
                };
                if !alive_live.get() {
                    break;
                }
                match msg {
                    TimeOut::Westen(_, time_str) => {
                        clock_label.set_text(&time_str);
                        let cur_today = Local::now().date_naive();
                        let day_changed = {
                            let mut st = state_live.borrow_mut();
                            if st.today != cur_today {
                                st.today = cur_today;
                                true
                            } else {
                                false
                            }
                        };
                        if day_changed {
                            today_main_label.set_text(&format!(
                                "{}年{}月{}日",
                                cur_today.year(),
                                cur_today.month(),
                                cur_today.day()
                            ));
                            today_sub_label.set_text(&format!(
                                "{}  ·  W{:02}",
                                weekday_cn(cur_today.weekday()),
                                cur_today.iso_week().week()
                            ));
                            render_live();
                        }
                    }
                    #[cfg(feature = "chinese")]
                    TimeOut::Chinese { .. } => {}
                }
            }
        });
    }

    root.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_month_wraps_across_years() {
        assert_eq!(shift_month(2026, 1, -1), (2025, 12));
        assert_eq!(shift_month(2026, 12, 1), (2027, 1));
        assert_eq!(shift_month(2026, 6, 3), (2026, 9));
        assert_eq!(shift_month(2026, 6, -6), (2025, 12));
    }
}

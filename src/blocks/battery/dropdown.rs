use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use chrono::{Local, TimeZone, Utc};
use gtk::cairo::{FontSlant, FontWeight, LinearGradient};
use gtk::gio::{self, prelude::DBusProxyExt};
use gtk::glib::{self, VariantDict};

use crate::datahodler::channel::DualChannel;
use crate::prelude::*;
use crate::util::gtk_icon_loader::load_fixed_status_surface;

use super::bluetooth::BluetoothBatteryMonitor;
use super::huawei_wmi::{read_charge_thresholds, CHARGE_THRESHOLDS_PATH};
use super::ideapad::{get_conservation_mode, ConservationMode};
use super::store::{BatteryStore, PowerSample, TimeRange};
use super::{
    power_profile_warning, BatteryIn, BatteryInfo, BatteryOut, PowerStatus, POWER_PROFILES_PATH,
    POWER_PROFILES_SERVICE,
};

const CHART_WIDTH: i32 = 404;
const CHART_HEIGHT: i32 = 176;

const PAD_LEFT: f64 = 40.0;
const PAD_RIGHT: f64 = 34.0;
const PAD_TOP: f64 = 12.0;
const PAD_BOTTOM: f64 = 24.0;

struct ChartState {
    range: TimeRange,
    now_ts: i64,
    samples: Vec<PowerSample>,
    hovered_idx: Option<usize>,
}

impl ChartState {
    fn new(range: TimeRange) -> Self {
        Self {
            range,
            now_ts: Utc::now().timestamp(),
            samples: Vec::new(),
            hovered_idx: None,
        }
    }

    fn reload(&mut self, store: Option<&BatteryStore>) {
        self.now_ts = Utc::now().timestamp();
        self.hovered_idx = None;
        if let Some(store) = store {
            match store.query_range(self.range, self.now_ts) {
                Ok(rows) => self.samples = rows,
                Err(e) => {
                    log::warn!("failed to query battery history: {e:?}");
                    self.samples.clear();
                }
            }
        }
    }

    fn stats_text(&self) -> String {
        if self.samples.is_empty() {
            return "No samples yet".to_string();
        }
        let mut sum = 0.0;
        let mut peak = 0.0_f64;
        for s in &self.samples {
            sum += s.power_w;
            if s.power_w > peak {
                peak = s.power_w;
            }
        }
        let avg = sum / self.samples.len() as f64;
        format!("Avg {:.1} W  ·  Peak {:.1} W", avg, peak)
    }
}

pub fn build_battery_dropdown(
    store: Option<BatteryStore>,
    latest_info: Arc<Mutex<BatteryInfo>>,
    latest_profile_warning: Arc<Mutex<Option<&'static str>>>,
    profile_proxy: Arc<OnceLock<gio::DBusProxy>>,
    bt_monitor: BluetoothBatteryMonitor,
    dualchannel: DualChannel<BatteryOut, BatteryIn>,
    remembered_range: Rc<Cell<TimeRange>>,
    conservation_mode_path: Option<&Path>,
) -> gtk::Widget {
    let root = gtk::Box::new(Orientation::Vertical, 10);
    root.style_context().add_class("battery-dropdown");

    // ── Header ───────────────────────────────────────────────────
    let header = gtk::Box::new(Orientation::Horizontal, 12);
    header.style_context().add_class("battery-dropdown-header");

    let title_col = gtk::Box::new(Orientation::Vertical, 2);
    let title_row = gtk::Box::new(Orientation::Horizontal, 8);
    let title_label = gtk::Label::new(None);
    title_label.set_halign(gtk::Align::Start);
    title_label.style_context().add_class("battery-dropdown-title");

    let status_badge = gtk::Label::new(None);
    status_badge.set_valign(gtk::Align::Center);
    status_badge.style_context().add_class("battery-status-badge");

    title_row.pack_start(&title_label, false, false, 0);
    title_row.pack_start(&status_badge, false, false, 0);

    let sub_label = gtk::Label::new(None);
    sub_label.set_halign(gtk::Align::Start);
    sub_label.style_context().add_class("battery-dropdown-sub");

    title_col.pack_start(&title_row, false, false, 0);
    title_col.pack_start(&sub_label, false, false, 0);

    let power_col = gtk::Box::new(Orientation::Vertical, 1);
    power_col.set_valign(gtk::Align::Center);
    let power_label = gtk::Label::new(None);
    power_label.set_halign(gtk::Align::End);
    power_label.style_context().add_class("battery-dropdown-power");

    let power_caption = gtk::Label::new(None);
    power_caption.set_halign(gtk::Align::End);
    power_caption
        .style_context()
        .add_class("battery-dropdown-power-caption");

    power_col.pack_start(&power_label, false, false, 0);
    power_col.pack_start(&power_caption, false, false, 0);

    header.pack_start(&title_col, true, true, 0);
    header.pack_end(&power_col, false, false, 0);
    root.pack_start(&header, false, false, 0);

    // ── Power Profiles Switcher ──────────────────────────────────
    let profile_buttons: Rc<RefCell<Vec<(String, gtk::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));
    if let Some(proxy) = profile_proxy.get().cloned() {
        let profiles = read_available_profiles(&proxy);
        if !profiles.is_empty() {
            let active_profile = proxy
                .cached_property("ActiveProfile")
                .and_then(|v| v.str().map(str::to_string));

            let profile_row = gtk::Box::new(Orientation::Horizontal, 8);
            profile_row.style_context().add_class("power-profile-row");

            let profile_title = gtk::Label::new(Some("Power Mode"));
            profile_title.set_halign(gtk::Align::Start);
            profile_title
                .style_context()
                .add_class("power-profile-title");

            let profile_group = gtk::Box::new(Orientation::Horizontal, 4);
            profile_group
                .style_context()
                .add_class("power-profile-group");

            for profile_name in profiles {
                let btn = gtk::Button::with_label(profile_display_label(&profile_name));
                btn.style_context().add_class("power-profile-btn");
                profile_group.pack_start(&btn, true, true, 0);
                profile_buttons
                    .borrow_mut()
                    .push((profile_name.clone(), btn.clone()));

                let proxy_click = proxy.clone();
                let all_btns = profile_buttons.clone();
                let latest_info_click = latest_info.clone();
                let latest_warn_click = latest_profile_warning.clone();
                let sender_click = dualchannel.get_out_sender();
                let chosen = profile_name.clone();

                btn.connect_clicked(move |_| {
                    apply_active_profile_classes(&all_btns.borrow(), Some(&chosen));

                    let proxy_async = proxy_click.clone();
                    let chosen_async = chosen.clone();
                    let latest_info_async = latest_info_click.clone();
                    let latest_warn_async = latest_warn_click.clone();
                    let sender_async = sender_click.clone();
                    let all_btns_async = all_btns.clone();

                    MainContext::ref_thread_default().spawn_local(async move {
                        let res = set_power_profile(&proxy_async, &chosen_async).await;
                        match res {
                            Ok(()) => {
                                let info = latest_info_async.lock().unwrap().clone();
                                let warn = power_profile_warning(info.status, &chosen_async);
                                if let Ok(mut guard) = latest_warn_async.lock() {
                                    *guard = warn;
                                }
                                let _ = sender_async.send(BatteryOut::BatteryInfo {
                                    info,
                                    profile_warning: warn,
                                });
                            }
                            Err(e) => {
                                log::warn!("failed to set power profile {chosen_async}: {e:?}");
                                let fallback = proxy_async
                                    .cached_property("ActiveProfile")
                                    .and_then(|v| v.str().map(str::to_string));
                                apply_active_profile_classes(
                                    &all_btns_async.borrow(),
                                    fallback.as_deref(),
                                );
                            }
                        }
                    });
                });
            }

            apply_active_profile_classes(&profile_buttons.borrow(), active_profile.as_deref());

            profile_row.pack_start(&profile_title, false, false, 0);
            profile_row.pack_end(&profile_group, true, true, 0);
            root.pack_start(&profile_row, false, false, 0);
        }
    }

    // ── Controls & Stats Row ─────────────────────────────────────
    let controls_row = gtk::Box::new(Orientation::Horizontal, 8);
    let range_group = gtk::Box::new(Orientation::Horizontal, 4);
    range_group.style_context().add_class("dropdown-range-group");

    let stats_label = gtk::Label::new(None);
    stats_label.set_halign(gtk::Align::End);
    stats_label.style_context().add_class("battery-dropdown-stats");

    controls_row.pack_start(&range_group, false, false, 0);
    controls_row.pack_end(&stats_label, true, true, 0);
    root.pack_start(&controls_row, false, false, 0);

    // ── Chart DrawingArea ────────────────────────────────────────
    let initial_range = remembered_range.get();
    let state = Rc::new(RefCell::new(ChartState::new(initial_range)));
    state.borrow_mut().reload(store.as_ref());
    stats_label.set_text(&state.borrow().stats_text());

    let drawing_area = gtk::DrawingArea::new();
    drawing_area.set_size_request(CHART_WIDTH, CHART_HEIGHT);
    drawing_area.style_context().add_class("battery-power-chart");
    drawing_area.add_events(
        EventMask::POINTER_MOTION_MASK | EventMask::LEAVE_NOTIFY_MASK,
    );
    root.pack_start(&drawing_area, false, false, 0);

    // ── Hover Readout / Legend Row ───────────────────────────────
    let readout_label = gtk::Label::new(None);
    readout_label.set_halign(gtk::Align::Start);
    readout_label
        .style_context()
        .add_class("battery-dropdown-readout");
    set_default_readout(&readout_label, store.is_some());
    root.pack_start(&readout_label, false, false, 0);

    // ── Footer Details ───────────────────────────────────────────
    let footer_sep = gtk::Separator::new(Orientation::Horizontal);
    footer_sep.style_context().add_class("dropdown-separator");
    root.pack_start(&footer_sep, false, false, 0);

    let footer_box = gtk::Box::new(Orientation::Vertical, 4);
    footer_box.style_context().add_class("battery-dropdown-footer");

    let health_label = gtk::Label::new(None);
    health_label.set_halign(gtk::Align::Start);
    health_label.style_context().add_class("battery-dropdown-meta");
    footer_box.pack_start(&health_label, false, false, 0);

    let mut conservation_status = conservation_mode_path.map(|path| {
        let row = gtk::Box::new(Orientation::Horizontal, 6);
        let icon = gtk::Image::new();
        let label = gtk::Label::new(None);
        label.style_context().add_class("battery-dropdown-meta");

        let mode = get_conservation_mode(path);
        update_conservation_status(&icon, &label, mode);

        row.pack_start(&icon, false, false, 0);
        row.pack_start(&label, false, false, 0);
        footer_box.pack_start(&row, false, false, 0);
        (path.to_path_buf(), icon, label, mode)
    });

    let charge_thresholds_label = gtk::Label::new(None);
    charge_thresholds_label.set_halign(gtk::Align::Start);
    charge_thresholds_label.set_no_show_all(true);
    charge_thresholds_label
        .style_context()
        .add_class("battery-dropdown-meta");
    footer_box.pack_start(&charge_thresholds_label, false, false, 0);

    let warning_label = gtk::Label::new(None);
    warning_label.set_halign(gtk::Align::Start);
    warning_label
        .style_context()
        .add_class("battery-dropdown-warning");
    warning_label.set_no_show_all(true);
    footer_box.pack_start(&warning_label, false, false, 0);

    let bt_label = gtk::Label::new(None);
    bt_label.set_halign(gtk::Align::Start);
    bt_label.style_context().add_class("battery-dropdown-meta");
    bt_label.set_no_show_all(true);
    footer_box.pack_start(&bt_label, false, false, 0);

    root.pack_start(&footer_box, false, false, 0);

    // Populate initial header & footer from latest_info
    {
        let info = latest_info.lock().unwrap().clone();
        let warning = *latest_profile_warning.lock().unwrap();
        update_header_and_footer(
            &info,
            warning,
            &bt_monitor,
            &title_label,
            &status_badge,
            &sub_label,
            &power_label,
            &power_caption,
            &health_label,
            &warning_label,
            &bt_label,
        );
    }

    // ── Range Buttons ────────────────────────────────────────────
    let range_buttons: Rc<RefCell<Vec<(TimeRange, gtk::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));

    for &range in &TimeRange::ALL {
        let btn = gtk::Button::with_label(range.label());
        btn.style_context().add_class("dropdown-range-btn");
        if range == initial_range {
            btn.style_context().add_class("dropdown-range-btn-active");
        }
        range_group.pack_start(&btn, false, false, 0);
        range_buttons.borrow_mut().push((range, btn.clone()));

        let state_btn = state.clone();
        let store_btn = store.clone();
        let da_btn = drawing_area.clone();
        let stats_btn = stats_label.clone();
        let readout_btn = readout_label.clone();
        let all_btns = range_buttons.clone();
        let remembered_btn = remembered_range.clone();
        let has_store = store.is_some();

        btn.connect_clicked(move |_| {
            remembered_btn.set(range);
            for (r, b) in all_btns.borrow().iter() {
                let ctx = b.style_context();
                if *r == range {
                    ctx.add_class("dropdown-range-btn-active");
                } else {
                    ctx.remove_class("dropdown-range-btn-active");
                }
            }
            {
                let mut st = state_btn.borrow_mut();
                st.range = range;
                st.reload(store_btn.as_ref());
                stats_btn.set_text(&st.stats_text());
            }
            set_default_readout(&readout_btn, has_store);
            da_btn.queue_draw();
        });
    }

    // ── Cairo Draw Handler ───────────────────────────────────────
    {
        let state_draw = state.clone();
        drawing_area.connect_draw(move |da, cr| {
            let st = state_draw.borrow();
            draw_power_chart(da, cr, &st);
            Propagation::Proceed
        });
    }

    // ── Hover Interaction ────────────────────────────────────────
    {
        let state_motion = state.clone();
        let readout_motion = readout_label.clone();
        let has_store = store.is_some();
        drawing_area.connect_motion_notify_event(move |da, ev| {
            let (mx, my) = ev.position();
            let alloc = da.allocation();
            let plot_w = alloc.width() as f64 - PAD_LEFT - PAD_RIGHT;
            let plot_h = alloc.height() as f64 - PAD_TOP - PAD_BOTTOM;

            let mut st = state_motion.borrow_mut();
            let prev = st.hovered_idx;
            if plot_w > 1.0
                && plot_h > 1.0
                && mx >= PAD_LEFT
                && mx <= PAD_LEFT + plot_w
                && my >= PAD_TOP
                && my <= PAD_TOP + plot_h
                && !st.samples.is_empty()
            {
                let start_ts = st.now_ts - st.range.duration_secs();
                let span = st.range.duration_secs().max(1) as f64;
                let mut best_idx = None;
                let mut best_dist = f64::INFINITY;
                for (i, sample) in st.samples.iter().enumerate() {
                    let sx = PAD_LEFT + ((sample.timestamp - start_ts) as f64 / span) * plot_w;
                    let dist = (sx - mx).abs();
                    if dist < best_dist {
                        best_dist = dist;
                        best_idx = Some(i);
                    }
                }
                if best_dist <= 28.0 {
                    st.hovered_idx = best_idx;
                } else {
                    st.hovered_idx = None;
                }
            } else {
                st.hovered_idx = None;
            }

            if st.hovered_idx != prev {
                if let Some(idx) = st.hovered_idx {
                    if let Some(sample) = st.samples.get(idx) {
                        readout_motion.set_text(&format_hover_readout(sample, st.range));
                    }
                } else {
                    set_default_readout(&readout_motion, has_store);
                }
                da.queue_draw();
            }
            Propagation::Proceed
        });
    }

    {
        let state_leave = state.clone();
        let readout_leave = readout_label.clone();
        let has_store = store.is_some();
        drawing_area.connect_leave_notify_event(move |da, _| {
            let mut st = state_leave.borrow_mut();
            if st.hovered_idx.is_some() {
                st.hovered_idx = None;
                set_default_readout(&readout_leave, has_store);
                da.queue_draw();
            }
            Propagation::Proceed
        });
    }

    // ── Live Updates While Dropdown Is Open ──────────────────────
    let alive = Rc::new(Cell::new(true));
    {
        let alive_destroy = alive.clone();
        root.connect_destroy(move |_| {
            alive_destroy.set(false);
        });
    }

    {
        let mut receiver = dualchannel.out_sender.new_receiver();
        let state_live = state.clone();
        let store_live = store.clone();
        let da_live = drawing_area.clone();
        let stats_live = stats_label.clone();
        let bt_live = bt_monitor.clone();
        let alive_live = alive.clone();
        let profile_proxy_live = profile_proxy.clone();
        let profile_buttons_live = profile_buttons.clone();

        MainContext::ref_thread_default().spawn_local(async move {
            let thresholds_file = gio::File::for_path(CHARGE_THRESHOLDS_PATH);
            update_charge_thresholds(&charge_thresholds_label, &thresholds_file).await;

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
                    BatteryOut::BatteryInfo {
                        info,
                        profile_warning,
                    } => {
                        if let Some(proxy) = profile_proxy_live.get() {
                            let active = proxy
                                .cached_property("ActiveProfile")
                                .and_then(|v| v.str().map(str::to_string));
                            apply_active_profile_classes(
                                &profile_buttons_live.borrow(),
                                active.as_deref(),
                            );
                        }
                        update_header_and_footer(
                            &info,
                            profile_warning,
                            &bt_live,
                            &title_label,
                            &status_badge,
                            &sub_label,
                            &power_label,
                            &power_caption,
                            &health_label,
                            &warning_label,
                            &bt_label,
                        );
                    }
                    BatteryOut::HistoryRecorded => {
                        {
                            let mut st = state_live.borrow_mut();
                            st.reload(store_live.as_ref());
                            stats_live.set_text(&st.stats_text());
                        }
                        da_live.queue_draw();
                        continue;
                    }
                    BatteryOut::UnknownBatteryInfo => {}
                }

                if let Some((path, icon, label, previous_mode)) = &mut conservation_status {
                    let mode = get_conservation_mode(path);
                    if mode != *previous_mode {
                        update_conservation_status(icon, label, mode);
                        *previous_mode = mode;
                    }
                }
                update_charge_thresholds(&charge_thresholds_label, &thresholds_file).await;
            }
        });
    }

    root.upcast()
}

async fn update_charge_thresholds(label: &gtk::Label, file: &gio::File) {
    if let Some((start, stop)) = read_charge_thresholds(file).await {
        label.set_text(&format!("Charge Thresholds  ·  Start {start}%  ·  Stop {stop}%"));
        label.show();
    } else {
        label.hide();
    }
}

fn update_conservation_status(icon: &gtk::Image, label: &gtk::Label, mode: ConservationMode) {
    let (status, icon_name) = match mode {
        ConservationMode::On => ("On", Some(StatusName::BatteryConservationOn)),
        ConservationMode::Off => ("Off", Some(StatusName::BatteryConservationOff)),
        ConservationMode::Unavailable => ("Unavailable", None),
    };
    let surface = icon_name.and_then(load_fixed_status_surface);
    icon.set_from_surface(surface.as_ref());
    label.set_text(&format!("Conservation Mode  ·  {status}"));
}

fn read_available_profiles(proxy: &gio::DBusProxy) -> Vec<String> {
    let Some(profiles_var) = proxy.cached_property("Profiles") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in profiles_var.iter() {
        let dict = VariantDict::new(Some(&entry));
        if let Ok(Some(name)) = dict.lookup::<String>("Profile") {
            out.push(name);
        }
    }
    out
}

fn profile_display_label(profile: &str) -> &str {
    match profile {
        "power-saver" => "Power Saver",
        "balanced" => "Balanced",
        "performance" => "Performance",
        other => other,
    }
}

fn apply_active_profile_classes(buttons: &[(String, gtk::Button)], active: Option<&str>) {
    for (name, btn) in buttons {
        let ctx = btn.style_context();
        for cls in [
            "power-profile-btn-active",
            "power-profile-saver",
            "power-profile-balanced",
            "power-profile-performance",
        ] {
            ctx.remove_class(cls);
        }
        if active == Some(name.as_str()) {
            ctx.add_class("power-profile-btn-active");
            match name.as_str() {
                "power-saver" => ctx.add_class("power-profile-saver"),
                "balanced" => ctx.add_class("power-profile-balanced"),
                "performance" => ctx.add_class("power-profile-performance"),
                _ => {}
            }
        }
    }
}

async fn set_power_profile(proxy: &gio::DBusProxy, profile: &str) -> Result<(), glib::Error> {
    let args = (
        POWER_PROFILES_SERVICE,
        "ActiveProfile",
        glib::Variant::from(profile),
    )
        .to_variant();
    proxy
        .connection()
        .call_future(
            Some(POWER_PROFILES_SERVICE),
            POWER_PROFILES_PATH,
            "org.freedesktop.DBus.Properties",
            "Set",
            Some(&args),
            None,
            gio::DBusCallFlags::NONE,
            3000,
        )
        .await?;
    Ok(())
}

fn set_default_readout(label: &gtk::Label, has_store: bool) {
    if has_store {
        label.set_text("● Discharging   ● Charging   ┄ Battery %   ·   1 min/sample");
    } else {
        label.set_text("SQLite history unavailable");
    }
}

fn format_hover_readout(sample: &PowerSample, range: TimeRange) -> String {
    let ts_str = Local
        .timestamp_opt(sample.timestamp, 0)
        .single()
        .map(|dt| match range {
            TimeRange::Day7 => dt.format("%m-%d %H:%M").to_string(),
            _ => dt.format("%H:%M").to_string(),
        })
        .unwrap_or_else(|| "--:--".to_string());

    let mut text = format!(
        "{}  ·  {:.2} W  ·  {}%  ·  {}",
        ts_str,
        sample.power_w,
        sample.capacity,
        sample.status.label()
    );
    if let Some(wh) = sample.energy_wh {
        if wh > 0.0 {
            text.push_str(&format!("  ·  {:.1} Wh", wh));
        }
    }
    text
}

#[allow(clippy::too_many_arguments)]
fn update_header_and_footer(
    info: &BatteryInfo,
    profile_warning: Option<&'static str>,
    bt_monitor: &BluetoothBatteryMonitor,
    title_label: &gtk::Label,
    status_badge: &gtk::Label,
    sub_label: &gtk::Label,
    power_label: &gtk::Label,
    power_caption: &gtk::Label,
    health_label: &gtk::Label,
    warning_label: &gtk::Label,
    bt_label: &gtk::Label,
) {
    let bat_name = if info.name.is_empty() {
        "Battery"
    } else {
        info.name.as_str()
    };
    title_label.set_text(&format!("{} · {}%", bat_name, info.capacity));
    status_badge.set_text(info.status.label());

    let badge_ctx = status_badge.style_context();
    for cls in [
        "battery-status-discharging",
        "battery-status-charging",
        "battery-status-full",
        "battery-status-idle",
    ] {
        badge_ctx.remove_class(cls);
    }
    let status_cls = match info.status {
        PowerStatus::Discharging => "battery-status-discharging",
        PowerStatus::Charging => "battery-status-charging",
        PowerStatus::Full => "battery-status-full",
        PowerStatus::NotCharging | PowerStatus::Unknown => "battery-status-idle",
    };
    badge_ctx.add_class(status_cls);

    let mut sub_parts = Vec::new();
    let en = info.energy_now_wh();
    let ef = info.energy_full_wh();
    if ef > 0.0 {
        sub_parts.push(format!("{:.1} / {:.1} Wh", en, ef));
    }
    let v = info.voltage_volts();
    if v > 0.0 {
        sub_parts.push(format!("{:.2} V", v));
    }
    sub_label.set_text(&sub_parts.join("  ·  "));

    let watts = info.power_watts();
    power_label.set_text(&format!("{:.2} W", watts));
    power_caption.set_text(match info.status {
        PowerStatus::Discharging => "Power Draw",
        PowerStatus::Charging => "Charging",
        PowerStatus::Full => "Full",
        PowerStatus::NotCharging => "AC Connected",
        PowerStatus::Unknown => "Power",
    });

    let mut meta_parts = Vec::new();
    if let Some(health) = info.health_percent() {
        meta_parts.push(format!("Health {:.1}%", health));
    }
    if info.cycle_count > 0 {
        meta_parts.push(format!("{} cycles", info.cycle_count));
    }
    if !info.technology.is_empty() {
        meta_parts.push(info.technology.clone());
    }
    if meta_parts.is_empty() {
        health_label.set_text("Battery telemetry active");
    } else {
        health_label.set_text(&meta_parts.join("  ·  "));
    }

    if let Some(warn) = profile_warning {
        warning_label.set_text(&format!("⚠ {}", warn));
        warning_label.show();
    } else {
        warning_label.hide();
    }

    let bt_batteries = bt_monitor.get_batteries();
    if bt_batteries.is_empty() {
        bt_label.hide();
    } else {
        let bt_text: Vec<String> = bt_batteries
            .iter()
            .map(|b| format!("󰂯 {} {}%", b.name, b.percentage))
            .collect();
        bt_label.set_text(&bt_text.join("   "));
        bt_label.show();
    }
}

fn nice_y_max(max_w: f64) -> f64 {
    let target = (max_w * 1.15).max(4.0);
    for step in [4.0, 8.0, 12.0, 16.0, 20.0, 25.0, 30.0, 40.0, 50.0, 60.0, 80.0, 100.0, 120.0, 160.0] {
        if target <= step {
            return step;
        }
    }
    (target / 20.0).ceil() * 20.0
}

fn status_color(status: PowerStatus) -> (f64, f64, f64) {
    match status {
        PowerStatus::Charging => (0.16, 0.58, 0.36),    // emerald green
        PowerStatus::Discharging => (0.82, 0.36, 0.16), // warm terracotta
        PowerStatus::Full | PowerStatus::NotCharging | PowerStatus::Unknown => {
            (0.35, 0.48, 0.62) // slate blue
        }
    }
}

fn status_bucket(status: PowerStatus) -> u8 {
    match status {
        PowerStatus::Charging => 1,
        PowerStatus::Discharging => 2,
        _ => 3,
    }
}

fn draw_rounded_rect(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(
        x + r,
        y + h - r,
        r,
        std::f64::consts::FRAC_PI_2,
        std::f64::consts::PI,
    );
    cr.arc(
        x + r,
        y + r,
        r,
        std::f64::consts::PI,
        std::f64::consts::PI * 1.5,
    );
    cr.close_path();
}

fn draw_power_chart(da: &DrawingArea, cr: &gtk::cairo::Context, state: &ChartState) {
    let alloc = da.allocation();
    let w = alloc.width() as f64;
    let h = alloc.height() as f64;
    if w <= PAD_LEFT + PAD_RIGHT + 10.0 || h <= PAD_TOP + PAD_BOTTOM + 10.0 {
        return;
    }

    let plot_x = PAD_LEFT;
    let plot_y = PAD_TOP;
    let plot_w = w - PAD_LEFT - PAD_RIGHT;
    let plot_h = h - PAD_TOP - PAD_BOTTOM;

    // Plot background
    draw_rounded_rect(cr, plot_x, plot_y, plot_w, plot_h, 6.0);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.58);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.10);
    cr.set_line_width(1.0);
    let _ = cr.stroke();

    let max_w = state
        .samples
        .iter()
        .map(|s| s.power_w)
        .fold(0.0_f64, f64::max);
    let y_max = nice_y_max(max_w);

    // Horizontal grid lines + Y-axis labels (Watts on left, % on right)
    cr.select_font_face("sans-serif", FontSlant::Normal, FontWeight::Normal);
    cr.set_font_size(10.0);

    let grid_steps = 4;
    for i in 0..=grid_steps {
        let frac = i as f64 / grid_steps as f64;
        let gy = plot_y + plot_h - frac * plot_h;

        if i > 0 && i < grid_steps {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.07);
            cr.set_line_width(1.0);
            cr.set_dash(&[2.5, 3.0], 0.0);
            cr.move_to(plot_x + 1.0, gy);
            cr.line_to(plot_x + plot_w - 1.0, gy);
            let _ = cr.stroke();
            cr.set_dash(&[], 0.0);
        }

        // Left Watt label
        let watts_val = y_max * frac;
        let w_label = if watts_val.fract().abs() < 0.05 {
            format!("{:.0}W", watts_val)
        } else {
            format!("{:.1}W", watts_val)
        };
        if let Ok(ext) = cr.text_extents(&w_label) {
            cr.set_source_rgba(0.28, 0.28, 0.28, 0.85);
            cr.move_to(plot_x - ext.width() - 6.0, gy + ext.height() / 2.0 - 1.0);
            let _ = cr.show_text(&w_label);
        }

        // Right Battery % label (0%, 50%, 100%)
        if i == 0 || i == 2 || i == 4 {
            let pct_label = format!("{}%", (frac * 100.0).round() as i32);
            if let Ok(ext) = cr.text_extents(&pct_label) {
                cr.set_source_rgba(0.27, 0.43, 0.65, 0.72);
                cr.move_to(plot_x + plot_w + 5.0, gy + ext.height() / 2.0 - 1.0);
                let _ = cr.show_text(&pct_label);
            }
        }
    }

    // X-axis vertical ticks & time labels
    let start_ts = state.now_ts - state.range.duration_secs();
    let span = state.range.duration_secs().max(1) as f64;
    let x_ticks = 4;
    for i in 0..=x_ticks {
        let frac = i as f64 / x_ticks as f64;
        let gx = plot_x + frac * plot_w;
        let ts = start_ts + (frac * span).round() as i64;

        if i > 0 && i < x_ticks {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.05);
            cr.set_line_width(1.0);
            cr.move_to(gx, plot_y + 1.0);
            cr.line_to(gx, plot_y + plot_h - 1.0);
            let _ = cr.stroke();
        }

        let t_label = if i == x_ticks {
            "Now".to_string()
        } else {
            Local
                .timestamp_opt(ts, 0)
                .single()
                .map(|dt| match state.range {
                    TimeRange::Day7 => dt.format("%m-%d").to_string(),
                    _ => dt.format("%H:%M").to_string(),
                })
                .unwrap_or_default()
        };

        if let Ok(ext) = cr.text_extents(&t_label) {
            let tx = if i == 0 {
                plot_x
            } else if i == x_ticks {
                plot_x + plot_w - ext.width()
            } else {
                gx - ext.width() / 2.0
            };
            cr.set_source_rgba(0.32, 0.32, 0.32, 0.85);
            cr.move_to(tx, plot_y + plot_h + 15.0);
            let _ = cr.show_text(&t_label);
        }
    }

    if state.samples.is_empty() {
        let layout = da.create_pango_layout(Some("Collecting power history (1 sample / min)…"));
        let (tw, th) = layout.pixel_size();
        let tx = plot_x + (plot_w - tw as f64) / 2.0;
        let ty = plot_y + (plot_h - th as f64) / 2.0;
        gtk::render_layout(&da.style_context(), cr, tx, ty, &layout);
        return;
    }

    // Clip to plot area for curves
    let _ = cr.save();
    draw_rounded_rect(cr, plot_x + 0.5, plot_y + 0.5, plot_w - 1.0, plot_h - 1.0, 5.5);
    cr.clip();

    let to_x = |ts: i64| -> f64 { plot_x + ((ts - start_ts) as f64 / span) * plot_w };
    let to_y_power = |pw: f64| -> f64 {
        let norm = (pw / y_max).clamp(0.0, 1.0);
        plot_y + plot_h - norm * plot_h
    };
    let to_y_cap = |cap: u8| -> f64 {
        let norm = (cap as f64 / 100.0).clamp(0.0, 1.0);
        plot_y + plot_h - norm * plot_h
    };

    let gap_secs = state.range.gap_break_secs();

    // 1) Secondary dashed battery percentage curve (0–100%)
    cr.set_source_rgba(0.27, 0.43, 0.65, 0.50);
    cr.set_line_width(1.2);
    cr.set_dash(&[3.5, 3.0], 0.0);
    let mut prev_ts: Option<i64> = None;
    for sample in &state.samples {
        let x = to_x(sample.timestamp);
        let y = to_y_cap(sample.capacity);
        let is_break = prev_ts.is_none_or(|p| sample.timestamp - p > gap_secs);
        if is_break {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
        prev_ts = Some(sample.timestamp);
    }
    let _ = cr.stroke();
    cr.set_dash(&[], 0.0);

    // 2) Primary power curve segmented by time gaps and charging status
    let mut seg_start = 0usize;
    while seg_start < state.samples.len() {
        let seg_status = state.samples[seg_start].status;
        let seg_bucket = status_bucket(seg_status);
        let mut seg_end = seg_start;

        while seg_end + 1 < state.samples.len() {
            let cur = &state.samples[seg_end];
            let next = &state.samples[seg_end + 1];
            if next.timestamp - cur.timestamp > gap_secs {
                break;
            }
            if status_bucket(next.status) != seg_bucket {
                break;
            }
            seg_end += 1;
        }

        let (r, g, b) = status_color(seg_status);
        let slice = &state.samples[seg_start..=seg_end];

        if slice.len() == 1 {
            let x = to_x(slice[0].timestamp);
            let y = to_y_power(slice[0].power_w);

            // Subtle dashed guide line for single-point clarity
            cr.set_source_rgba(r, g, b, 0.25);
            cr.set_line_width(1.0);
            cr.set_dash(&[3.0, 3.0], 0.0);
            cr.move_to(plot_x, y);
            cr.line_to(plot_x + plot_w, y);
            let _ = cr.stroke();
            cr.set_dash(&[], 0.0);

            cr.set_source_rgba(r, g, b, 0.24);
            cr.arc(x, y, 7.0, 0.0, TAU);
            let _ = cr.fill();

            cr.set_source_rgba(r, g, b, 0.95);
            cr.arc(x, y, 3.5, 0.0, TAU);
            let _ = cr.fill();
        } else {
            // Area fill gradient
            let grad = LinearGradient::new(0.0, plot_y, 0.0, plot_y + plot_h);
            grad.add_color_stop_rgba(0.0, r, g, b, 0.34);
            grad.add_color_stop_rgba(1.0, r, g, b, 0.04);

            let first_x = to_x(slice[0].timestamp);
            let last_x = to_x(slice[slice.len() - 1].timestamp);

            cr.move_to(first_x, plot_y + plot_h);
            for s in slice {
                cr.line_to(to_x(s.timestamp), to_y_power(s.power_w));
            }
            cr.line_to(last_x, plot_y + plot_h);
            cr.close_path();
            let _ = cr.set_source(&grad);
            let _ = cr.fill();

            // Stroke line
            cr.set_source_rgba(r, g, b, 0.95);
            cr.set_line_width(1.9);
            cr.set_line_join(gtk::cairo::LineJoin::Round);
            cr.set_line_cap(gtk::cairo::LineCap::Round);
            for (i, s) in slice.iter().enumerate() {
                let x = to_x(s.timestamp);
                let y = to_y_power(s.power_w);
                if i == 0 {
                    cr.move_to(x, y);
                } else {
                    cr.line_to(x, y);
                }
            }
            let _ = cr.stroke();
        }

        // If the next sample is contiguous in time (just a status change), draw a connector
        if seg_end + 1 < state.samples.len() {
            let cur = &state.samples[seg_end];
            let next = &state.samples[seg_end + 1];
            if next.timestamp - cur.timestamp <= gap_secs {
                let (nr, ng, nb) = status_color(next.status);
                cr.set_source_rgba(nr, ng, nb, 0.75);
                cr.set_line_width(1.6);
                cr.move_to(to_x(cur.timestamp), to_y_power(cur.power_w));
                cr.line_to(to_x(next.timestamp), to_y_power(next.power_w));
                let _ = cr.stroke();
            }
        }

        seg_start = seg_end + 1;
    }

    // 3) Hover crosshair & point highlight
    if let Some(idx) = state.hovered_idx {
        if let Some(sample) = state.samples.get(idx) {
            let hx = to_x(sample.timestamp);
            let hy = to_y_power(sample.power_w);
            let hy_cap = to_y_cap(sample.capacity);
            let (r, g, b) = status_color(sample.status);

            cr.set_source_rgba(0.15, 0.15, 0.15, 0.30);
            cr.set_line_width(1.0);
            cr.set_dash(&[2.5, 2.5], 0.0);
            cr.move_to(hx, plot_y);
            cr.line_to(hx, plot_y + plot_h);
            let _ = cr.stroke();
            cr.set_dash(&[], 0.0);

            // Battery % dot
            cr.set_source_rgba(0.27, 0.43, 0.65, 0.90);
            cr.arc(hx, hy_cap, 2.6, 0.0, TAU);
            let _ = cr.fill();

            // Power dot with white ring
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
            cr.arc(hx, hy, 5.0, 0.0, TAU);
            let _ = cr.fill();

            cr.set_source_rgba(r, g, b, 1.0);
            cr.arc(hx, hy, 3.4, 0.0, TAU);
            let _ = cr.fill();
        }
    }

    let _ = cr.restore();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_y_max_scales_cleanly() {
        assert_eq!(nice_y_max(0.0), 4.0);
        assert_eq!(nice_y_max(3.0), 4.0);
        assert_eq!(nice_y_max(5.5), 8.0);
        assert_eq!(nice_y_max(15.0), 20.0);
        assert_eq!(nice_y_max(45.0), 60.0);
    }
}

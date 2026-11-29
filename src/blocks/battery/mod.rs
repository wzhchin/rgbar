use crate::datahodler::channel::DualChannel;

use crate::util::gtk_icon_loader::{load_fixed_status_image, load_fixed_status_surface};
use crate::util::timeutil::second_to_human;
use crate::widgets::dropdown::DropdownFactory;
use crate::window::WidgetShareInfo;

use self::bluetooth::BluetoothBatteryMonitor;
use self::common::get_battery_info;
use self::dropdown::build_battery_dropdown;
#[cfg(feature = "ideapad")]
use self::ideapad::{get_conservation_mode, ConvervationMode};
use self::store::{BatteryStore, PowerSample, TimeRange};

use super::Block;

use crate::prelude::*;
use batdiff::seconds_now;
use batdiff::BatDiff;
use chin_tools::AResult;
use chrono::Utc;
use gtk::gio::{self, prelude::DBusProxyExt};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::{mpsc, Arc, Mutex, OnceLock};

mod batdiff;
mod bluetooth;
mod common;
mod dropdown;
#[cfg(feature = "ideapad")]
mod ideapad;
mod store;

pub(super) const POWER_PROFILES_SERVICE: &str = "org.freedesktop.UPower.PowerProfiles";
pub(super) const POWER_PROFILES_PATH: &str = "/org/freedesktop/UPower/PowerProfiles";
const RECORD_INTERVAL_SECS: i64 = 60;
const SUSPEND_GAP_SECS: i64 = 30;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum PowerStatus {
    NotCharging = 1,
    Discharging = 2,
    Charging = 3,
    Full = 4,
    Unknown = 5,
}

impl PowerStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            PowerStatus::NotCharging => "NotCharging",
            PowerStatus::Discharging => "Discharging",
            PowerStatus::Charging => "Charging",
            PowerStatus::Full => "Full",
            PowerStatus::Unknown => "Unknown",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s {
            "NotCharging" => PowerStatus::NotCharging,
            "Discharging" => PowerStatus::Discharging,
            "Charging" => PowerStatus::Charging,
            "Full" => PowerStatus::Full,
            _ => PowerStatus::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PowerStatus::NotCharging => "AC",
            PowerStatus::Discharging => "Discharging",
            PowerStatus::Charging => "Charging",
            PowerStatus::Full => "Full",
            PowerStatus::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct BatteryInfo {
    pub name: String,
    pub status: PowerStatus,
    pub present: u8,
    pub technology: String,
    pub cycle_count: u32,
    pub voltage_min_design: u32,
    pub voltage_now: u32,
    pub current_now: u32,
    pub power_now: u32,
    pub energy_full_design: u32,
    pub energy_full: u32,
    pub energy_now: u32,
    pub capacity: u8,
    pub capacity_level: String,
    pub model_name: String,
    pub manufacturer: String,
    pub serial_numer: String,
}

impl BatteryInfo {
    pub fn get_percent(&self) -> u8 {
        self.capacity
    }

    pub fn power_watts(&self) -> f64 {
        self.power_now as f64 / 1_000_000.0
    }

    pub fn energy_now_wh(&self) -> f64 {
        self.energy_now as f64 / 1_000_000.0
    }

    pub fn energy_full_wh(&self) -> f64 {
        self.energy_full as f64 / 1_000_000.0
    }

    #[allow(dead_code)]
    pub fn energy_full_design_wh(&self) -> f64 {
        self.energy_full_design as f64 / 1_000_000.0
    }

    pub fn voltage_volts(&self) -> f64 {
        self.voltage_now as f64 / 1_000_000.0
    }

    pub fn health_percent(&self) -> Option<f64> {
        if self.energy_full_design > 0 && self.energy_full > 0 {
            Some((self.energy_full as f64 / self.energy_full_design as f64 * 100.0).min(100.0))
        } else {
            None
        }
    }

    fn to_power_sample(&self, timestamp: i64, power_w: f64) -> PowerSample {
        let energy_wh = (self.energy_now > 0).then(|| self.energy_now_wh());
        let voltage_v = (self.voltage_now > 0).then(|| self.voltage_volts());
        PowerSample {
            timestamp,
            power_w,
            capacity: self.capacity,
            status: self.status,
            energy_wh,
            voltage_v,
        }
    }
}

#[derive(Clone)]
pub enum BatteryOut {
    #[cfg(feature = "ideapad")]
    ConvervationMode(ConvervationMode),
    BatteryInfo {
        info: BatteryInfo,
        profile_warning: Option<&'static str>,
    },
    HistoryRecorded,
    UnknownBatteryInfo,
}

#[derive(Clone)]
pub enum BatteryIn {}

struct PowerSampleAccumulator {
    last_flush_ts: i64,
    last_poll_ts: i64,
    power_sum_w: f64,
    sample_count: u32,
}

impl PowerSampleAccumulator {
    fn new(last_flush_ts: i64, now_ts: i64) -> Self {
        Self {
            last_flush_ts,
            last_poll_ts: now_ts,
            power_sum_w: 0.0,
            sample_count: 0,
        }
    }

    fn push_and_maybe_flush(&mut self, info: &BatteryInfo, now_ts: i64) -> Option<PowerSample> {
        if now_ts - self.last_poll_ts > SUSPEND_GAP_SECS {
            self.power_sum_w = 0.0;
            self.sample_count = 0;
        }
        self.last_poll_ts = now_ts;

        self.power_sum_w += info.power_watts();
        self.sample_count += 1;

        if now_ts - self.last_flush_ts >= RECORD_INTERVAL_SECS {
            let avg_power = self.power_sum_w / self.sample_count.max(1) as f64;
            self.power_sum_w = 0.0;
            self.sample_count = 0;
            self.last_flush_ts = now_ts;
            Some(info.to_power_sample(now_ts, avg_power))
        } else {
            None
        }
    }
}

pub struct BatteryBlock {
    dualchannel: DualChannel<BatteryOut, BatteryIn>,
    init_bat_info: BatteryInfo,
    latest_info: Arc<Mutex<BatteryInfo>>,
    latest_profile_warning: Arc<Mutex<Option<&'static str>>>,
    profile_proxy: Arc<OnceLock<gio::DBusProxy>>,
    bt_monitor: BluetoothBatteryMonitor,
    store: Option<BatteryStore>,
    remembered_range: Rc<Cell<TimeRange>>,
}

impl BatteryBlock {
    pub fn new() -> AResult<Self> {
        let dualchannel = DualChannel::new(100);
        let init_bat_info = get_battery_info()?;
        let latest_info = Arc::new(Mutex::new(init_bat_info.clone()));
        let latest_profile_warning = Arc::new(Mutex::new(None));
        let profile_proxy = Arc::new(OnceLock::new());
        let bt_monitor = BluetoothBatteryMonitor::new();
        let store = match BatteryStore::open_default() {
            Ok(store) => {
                if let Some(p) = store.db_path() {
                    log::info!("battery power sqlite store opened at {}", p.display());
                }
                Some(store)
            }
            Err(e) => {
                log::warn!("failed to open battery sqlite store: {e:?}");
                None
            }
        };

        Ok(Self {
            dualchannel,
            init_bat_info,
            latest_info,
            latest_profile_warning,
            profile_proxy,
            bt_monitor,
            store,
            remembered_range: Rc::new(Cell::new(TimeRange::Hour1)),
        })
    }
}

impl Block for BatteryBlock {
    type Out = BatteryOut;
    type In = BatteryIn;

    fn run(&mut self) -> AResult<()> {
        let sender = self.dualchannel.get_out_sender();
        self.bt_monitor.start();

        let now_ts = Utc::now().timestamp();
        let (db_tx, initial_flush_ts): (Option<mpsc::Sender<PowerSample>>, i64) =
            if let Some(store) = self.store.clone() {
                let last_ts = store.latest_timestamp().ok().flatten();
                let (tx, rx) = mpsc::channel::<PowerSample>();

                // Record an initial point right away if no recent sample exists in DB
                let flush_ts = match last_ts {
                    Some(ts) if now_ts - ts < RECORD_INTERVAL_SECS => ts,
                    _ => {
                        let initial = self
                            .init_bat_info
                            .to_power_sample(now_ts, self.init_bat_info.power_watts());
                        let _ = tx.send(initial);
                        now_ts
                    }
                };

                let notify_sender = sender.clone();
                std::thread::spawn(move || {
                    while let Ok(sample) = rx.recv() {
                        if let Err(e) = store.insert(&sample) {
                            log::warn!("failed to insert battery power sample: {e:?}");
                        } else {
                            let _ = notify_sender.send(BatteryOut::HistoryRecorded);
                        }
                    }
                });

                (Some(tx), flush_ts)
            } else {
                (None, now_ts)
            };
        let mut accumulator = PowerSampleAccumulator::new(initial_flush_ts, now_ts);

        let profile_proxy = self.profile_proxy.clone();
        let profile_proxy_ready = profile_proxy.clone();
        MainContext::ref_thread_default().spawn_local(async move {
            if let Ok(proxy) = gio::DBusProxy::for_bus_future(
                gio::BusType::System,
                gio::DBusProxyFlags::DO_NOT_AUTO_START,
                None,
                POWER_PROFILES_SERVICE,
                POWER_PROFILES_PATH,
                POWER_PROFILES_SERVICE,
            )
            .await
            {
                let _ = profile_proxy_ready.set(proxy);
            }
        });

        let latest_info = self.latest_info.clone();
        let latest_profile_warning = self.latest_profile_warning.clone();
        timeout_add_seconds(2, move || {
            let message = match get_battery_info() {
                Ok(info) => {
                    let active_profile = profile_proxy
                        .get()
                        .and_then(|proxy| proxy.cached_property("ActiveProfile"));
                    let profile_warning = active_profile
                        .as_ref()
                        .and_then(|profile| power_profile_warning(info.status, profile.str()?));

                    if let Ok(mut guard) = latest_info.lock() {
                        *guard = info.clone();
                    }
                    if let Ok(mut guard) = latest_profile_warning.lock() {
                        *guard = profile_warning;
                    }

                    if let Some(ref tx) = db_tx {
                        let ts = Utc::now().timestamp();
                        if let Some(sample) = accumulator.push_and_maybe_flush(&info, ts) {
                            let _ = tx.send(sample);
                        }
                    }

                    Self::Out::BatteryInfo {
                        info,
                        profile_warning,
                    }
                }
                Err(_) => {
                    if let Ok(mut guard) = latest_profile_warning.lock() {
                        *guard = None;
                    }
                    Self::Out::UnknownBatteryInfo
                }
            };
            sender.send(message).expect("send battery info message");

            #[cfg(feature = "ideapad")]
            sender
                .send(BatteryOut::ConvervationMode(get_conservation_mode()))
                .unwrap();
            ControlFlow::Continue
        });

        Ok(())
    }

    fn widget(&self, _share_info: &WidgetShareInfo) -> gtk::Widget {
        let holder = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .build();

        let percent_icon = gtk::Image::new();
        let power_status_icon = gtk::Image::new();
        let profile_warning_icon = load_fixed_status_image(StatusName::BatteryPowerProfileWarning);
        profile_warning_icon.set_no_show_all(true);
        let percent_label = gtk::Label::builder().build();
        let remain_time_label = gtk::Label::builder().build();
        remain_time_label.set_no_show_all(true);

        percent_label.style_context().add_class("battery-label");
        remain_time_label.style_context().add_class("battery-remain");

        #[cfg(feature = "ideapad")]
        let convervation_icon = load_fixed_status_image(StatusName::BatteryConservationOff);

        holder.pack_start(&percent_icon, false, false, 0);
        holder.pack_start(&power_status_icon, false, false, 0);
        holder.pack_start(&profile_warning_icon, false, false, 0);
        #[cfg(feature = "ideapad")]
        holder.pack_start(&convervation_icon, false, false, 0);
        holder.pack_start(&percent_label, false, false, 0);
        holder.pack_start(&remain_time_label, false, false, 0);

        #[cfg(feature = "ideapad")]
        let mut cm_status = ConvervationMode::Unknown;

        let mut bat_diff = BatDiff {
            last_power_status: PowerStatus::Unknown,
            last_percent: 0,
            energy_diff: 0,
            time_diff: 0,
            last_record_seconds: seconds_now(),
            last_record_energy: self.init_bat_info.energy_now as usize,
            last_remain_time_notify_sec: 0,
            last_remain_time_label_time: seconds_now(),
        };

        bat_diff.check_percent(&self.init_bat_info, |percent, mapped| {
            percent_label.set_label(&format!("{}%", percent));
            percent_icon.set_from_surface(load_fixed_status_surface(mapped).as_ref());
        });

        bat_diff.check_power_status(&self.init_bat_info, |mapped| {
            power_status_icon.set_from_surface(load_fixed_status_surface(mapped).as_ref());
        });

        let bt_monitor = self.bt_monitor.clone();
        let current_battery_info = self.latest_info.clone();
        let current_profile_warning = Rc::new(Cell::new(None));
        let tooltip_profile_warning = current_profile_warning.clone();

        let mut receiver = self.dualchannel.get_out_receiver();
        MainContext::ref_thread_default().spawn_local(async move {
            loop {
                if let Ok(msg) = receiver.recv().await {
                    match msg {
                        #[cfg(feature = "ideapad")]
                        BatteryOut::ConvervationMode(cm) => {
                            if cm_status != cm {
                                cm_status = cm;
                                let mapped = match cm_status {
                                    ConvervationMode::Enable => StatusName::BatteryConservationOn,
                                    ConvervationMode::Disable => StatusName::BatteryConservationOff,
                                    ConvervationMode::Unknown => {
                                        StatusName::BatteryConservationUnknown
                                    }
                                };
                                convervation_icon
                                    .set_from_surface(load_fixed_status_surface(mapped).as_ref())
                            }
                        }
                        BatteryOut::BatteryInfo {
                            info: bi,
                            profile_warning,
                        } => {
                            current_profile_warning.set(profile_warning);
                            profile_warning_icon.set_visible(profile_warning.is_some());
                            bat_diff.check_percent(&bi, |percent, mapped| {
                                tracing::info!("set battery");
                                percent_label.set_label(&format!("{}%", percent));
                                percent_icon
                                    .set_from_surface(load_fixed_status_surface(mapped).as_ref());
                            });

                            bat_diff.check_power_status(&bi, |mapped| {
                                power_status_icon
                                    .set_from_surface(load_fixed_status_surface(mapped).as_ref());
                            });

                            bat_diff.check_remain_time(&bi, |mapped| {
                                if let Some(time) = mapped {
                                    remain_time_label
                                        .set_label(&format!("({})", second_to_human(time)));
                                    remain_time_label.show();
                                } else {
                                    remain_time_label.set_label("");
                                    remain_time_label.hide();
                                }
                            });
                        }
                        BatteryOut::HistoryRecorded => {}
                        BatteryOut::UnknownBatteryInfo => {
                            current_profile_warning.set(None);
                            profile_warning_icon.hide();
                        }
                    }
                }
            }
        });

        let bt_monitor_tooltip = bt_monitor.clone();
        let battery_info_tooltip = current_battery_info.clone();
        holder.connect_query_tooltip(move |_widget, _x, _y, _keyboard, tooltip| {
            let info = battery_info_tooltip.lock().unwrap();
            let percent = info.capacity;
            let watts = info.power_watts();
            let icon = get_battery_icon(percent);
            let mut text = if watts > 0.0 {
                format!("{}  {}  {}%  ({:.1}W)", icon, info.name, percent, watts)
            } else {
                format!("{}  {}  {}%", icon, info.name, percent)
            };
            drop(info);

            if let Some(warning) = tooltip_profile_warning.get() {
                text.push('\n');
                text.push_str(warning);
            }

            let bt_batteries = bt_monitor_tooltip.get_batteries();
            for bt in &bt_batteries {
                text.push_str(&format!("\n󰂯  {}  {}%", bt.name, bt.percentage));
            }

            tooltip.set_text(Some(&text));
            true
        });
        holder.set_has_tooltip(true);

        holder.upcast()
    }

    fn dropdown(&self, _share_info: &WidgetShareInfo) -> Option<DropdownFactory> {
        let store = self.store.clone();
        let latest_info = self.latest_info.clone();
        let latest_profile_warning = self.latest_profile_warning.clone();
        let profile_proxy = self.profile_proxy.clone();
        let bt_monitor = self.bt_monitor.clone();
        let dualchannel = self.dualchannel.clone();
        let remembered_range = self.remembered_range.clone();

        Some(Rc::new(move || {
            build_battery_dropdown(
                store.clone(),
                latest_info.clone(),
                latest_profile_warning.clone(),
                profile_proxy.clone(),
                bt_monitor.clone(),
                dualchannel.clone(),
                remembered_range.clone(),
            )
        }))
    }
}

pub(super) fn power_profile_warning(
    status: PowerStatus,
    active_profile: &str,
) -> Option<&'static str> {
    let (expected_profile, warning) = match status {
        PowerStatus::Discharging => ("power-saver", "On battery: switch to Power Saver"),
        PowerStatus::Charging | PowerStatus::NotCharging | PowerStatus::Full => {
            ("performance", "Plugged in: switch to Performance")
        }
        PowerStatus::Unknown => return None,
    };
    (active_profile != expected_profile).then_some(warning)
}

fn get_battery_icon(percent: u8) -> &'static str {
    match percent {
        n if n >= 90 => "󰥈",
        n if n >= 80 => "󰥅",
        n if n >= 70 => "󰥄",
        n if n >= 60 => "󰥃",
        n if n >= 50 => "󰥂",
        n if n >= 40 => "󰥁",
        n if n >= 30 => "󰥀",
        n if n >= 20 => "󰤿",
        n if n >= 10 => "󰤾",
        _ => "󰤾",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_info(power_uw: u32) -> BatteryInfo {
        BatteryInfo {
            name: "BATT".to_string(),
            status: PowerStatus::Discharging,
            present: 1,
            technology: "Li-ion".to_string(),
            cycle_count: 100,
            voltage_min_design: 11_550_000,
            voltage_now: 12_000_000,
            current_now: 500_000,
            power_now: power_uw,
            energy_full_design: 60_000_000,
            energy_full: 54_000_000,
            energy_now: 40_000_000,
            capacity: 74,
            capacity_level: "Normal".to_string(),
            model_name: String::new(),
            manufacturer: String::new(),
            serial_numer: String::new(),
        }
    }

    #[test]
    fn accumulator_averages_over_one_minute() {
        let mut acc = PowerSampleAccumulator::new(1000, 1000);
        assert!(acc.push_and_maybe_flush(&sample_info(4_000_000), 1020).is_none());
        assert!(acc.push_and_maybe_flush(&sample_info(6_000_000), 1040).is_none());
        let flushed = acc
            .push_and_maybe_flush(&sample_info(8_000_000), 1060)
            .expect("should flush after 60s");
        assert_eq!(flushed.timestamp, 1060);
        assert!((flushed.power_w - 6.0).abs() < 1e-6);
    }

    #[test]
    fn accumulator_resets_after_suspend_gap() {
        let mut acc = PowerSampleAccumulator::new(1000, 1000);
        assert!(acc.push_and_maybe_flush(&sample_info(20_000_000), 1010).is_none());
        // Simulate 1-hour suspend; post-wake reading should not average with pre-sleep 20W
        let flushed = acc
            .push_and_maybe_flush(&sample_info(5_000_000), 4610)
            .expect("should flush after suspend");
        assert_eq!(flushed.timestamp, 4610);
        assert!((flushed.power_w - 5.0).abs() < 1e-6);
    }
}

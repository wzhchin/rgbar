use std::path::Path;

use chin_tools::{aanyhow, AResult};

use crate::util::fileutil;

use super::PowerStatus::{Charging, Discharging, Full, NotCharging, Unknown};
use super::{BatteryInfo, PowerStatus};

static POWER_INFO_CANDIDATES: &[&str] = &[
    "/sys/class/power_supply/BATT/uevent",
    "/sys/class/power_supply/BAT0/uevent",
    "/sys/class/power_supply/BAT1/uevent",
];

pub fn get_battery_info() -> AResult<BatteryInfo> {
    let path = POWER_INFO_CANDIDATES
        .iter()
        .copied()
        .find(|p| Path::new(p).exists())
        .ok_or_else(|| {
            aanyhow!(
                "battery device not found at any of {:?}",
                POWER_INFO_CANDIDATES
            )
        })?;
    read_event(path)
}

fn read_event(path: &str) -> AResult<BatteryInfo> {
    let lines = fileutil::read_lines(path)?;
    parse_uevent_lines(lines.map_while(Result::ok))
}

fn parse_u32_abs(v: &str) -> AResult<u32> {
    let parsed: i64 = v.trim().parse()?;
    Ok(parsed.unsigned_abs().min(u32::MAX as u64) as u32)
}

fn parse_uevent_lines<I>(lines: I) -> AResult<BatteryInfo>
where
    I: IntoIterator<Item = String>,
{
    let mut name: String = String::new();
    let mut status: PowerStatus = Unknown;
    let mut present: u8 = 0;
    let mut technology: String = String::new();
    let mut cycle_count: u32 = 0;
    let mut voltage_min_design: u32 = 0;
    let mut voltage_now: u32 = 0;
    let mut current_now: u32 = 0;
    let mut power_now: u32 = 0;
    let mut energy_full_design: u32 = 0;
    let mut energy_full: u32 = 0;
    let mut energy_now: u32 = 0;
    let mut charge_full_design: u32 = 0;
    let mut charge_full: u32 = 0;
    let mut charge_now: u32 = 0;
    let mut capacity: u8 = 0;
    let mut capacity_level: String = String::new();
    let mut model_name: String = String::new();
    let mut manufacturer: String = String::new();
    let mut serial_numer: String = String::new();

    for line in lines {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim();
        match k {
            "POWER_SUPPLY_NAME" => name = v.to_string(),
            "POWER_SUPPLY_STATUS" => {
                status = match v.to_lowercase().as_str() {
                    "charging" => Charging,
                    "not charging" => NotCharging,
                    "discharging" => Discharging,
                    "full" => Full,
                    _ => Unknown,
                };
            }
            "POWER_SUPPLY_PRESENT" => present = v.parse().unwrap_or(0),
            "POWER_SUPPLY_TECHNOLOGY" => technology = v.to_string(),
            "POWER_SUPPLY_CYCLE_COUNT" => cycle_count = v.parse().unwrap_or(0),
            "POWER_SUPPLY_VOLTAGE_MIN_DESIGN" => voltage_min_design = parse_u32_abs(v).unwrap_or(0),
            "POWER_SUPPLY_VOLTAGE_NOW" => voltage_now = parse_u32_abs(v).unwrap_or(0),
            "POWER_SUPPLY_CURRENT_NOW" => current_now = parse_u32_abs(v).unwrap_or(0),
            "POWER_SUPPLY_POWER_NOW" => power_now = parse_u32_abs(v).unwrap_or(0),
            "POWER_SUPPLY_ENERGY_FULL_DESIGN" => energy_full_design = parse_u32_abs(v).unwrap_or(0),
            "POWER_SUPPLY_ENERGY_FULL" => energy_full = parse_u32_abs(v).unwrap_or(0),
            "POWER_SUPPLY_ENERGY_NOW" => energy_now = parse_u32_abs(v).unwrap_or(0),
            "POWER_SUPPLY_CHARGE_FULL_DESIGN" => charge_full_design = parse_u32_abs(v).unwrap_or(0),
            "POWER_SUPPLY_CHARGE_FULL" => charge_full = parse_u32_abs(v).unwrap_or(0),
            "POWER_SUPPLY_CHARGE_NOW" => charge_now = parse_u32_abs(v).unwrap_or(0),
            "POWER_SUPPLY_CAPACITY" => capacity = v.parse().unwrap_or(0),
            "POWER_SUPPLY_CAPACITY_LEVEL" => capacity_level = v.to_string(),
            "POWER_SUPPLY_MODEL_NAME" => model_name = v.to_string(),
            "POWER_SUPPLY_MANUFACTURER" => manufacturer = v.to_string(),
            "POWER_SUPPLY_SERIAL_NUMBER" => serial_numer = v.to_string(),
            _ => (),
        }
    }

    if power_now == 0 && current_now > 0 && voltage_now > 0 {
        power_now = ((voltage_now as u64 * current_now as u64) / 1_000_000)
            .min(u32::MAX as u64) as u32;
    }

    let ref_voltage = if voltage_min_design > 0 {
        voltage_min_design as u64
    } else {
        voltage_now as u64
    };
    if ref_voltage > 0 {
        if energy_now == 0 && charge_now > 0 {
            energy_now = ((charge_now as u64 * ref_voltage) / 1_000_000).min(u32::MAX as u64) as u32;
        }
        if energy_full == 0 && charge_full > 0 {
            energy_full =
                ((charge_full as u64 * ref_voltage) / 1_000_000).min(u32::MAX as u64) as u32;
        }
        if energy_full_design == 0 && charge_full_design > 0 {
            energy_full_design = ((charge_full_design as u64 * ref_voltage) / 1_000_000)
                .min(u32::MAX as u64) as u32;
        }
    }

    Ok(BatteryInfo {
        name,
        status,
        present,
        technology,
        cycle_count,
        voltage_min_design,
        voltage_now,
        current_now,
        power_now,
        energy_full_design,
        energy_full,
        energy_now,
        capacity,
        capacity_level,
        model_name,
        manufacturer,
        serial_numer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_charge_and_current_based_battery() {
        let raw = "\
POWER_SUPPLY_NAME=BATT
POWER_SUPPLY_STATUS=Discharging
POWER_SUPPLY_PRESENT=1
POWER_SUPPLY_CYCLE_COUNT=169
POWER_SUPPLY_VOLTAGE_MIN_DESIGN=11550000
POWER_SUPPLY_VOLTAGE_NOW=12337000
POWER_SUPPLY_CURRENT_NOW=433000
POWER_SUPPLY_CHARGE_FULL_DESIGN=5145000
POWER_SUPPLY_CHARGE_FULL=4612000
POWER_SUPPLY_CHARGE_NOW=3635000
POWER_SUPPLY_CAPACITY=79
";
        let info = parse_uevent_lines(raw.lines().map(str::to_string)).unwrap();
        assert_eq!(info.name, "BATT");
        assert_eq!(info.status, Discharging);
        assert_eq!(info.capacity, 79);
        assert!((info.power_watts() - 5.341921).abs() < 0.001);
        assert!((info.energy_now_wh() - 41.98425).abs() < 0.01);
        assert!((info.energy_full_wh() - 53.2686).abs() < 0.01);
        assert!((info.energy_full_design_wh() - 59.42475).abs() < 0.01);
    }

    #[test]
    fn parses_power_and_energy_based_battery() {
        let raw = "\
POWER_SUPPLY_NAME=BAT0
POWER_SUPPLY_STATUS=Charging
POWER_SUPPLY_VOLTAGE_NOW=12000000
POWER_SUPPLY_POWER_NOW=25000000
POWER_SUPPLY_ENERGY_FULL_DESIGN=60000000
POWER_SUPPLY_ENERGY_FULL=55000000
POWER_SUPPLY_ENERGY_NOW=30000000
POWER_SUPPLY_CAPACITY=54
";
        let info = parse_uevent_lines(raw.lines().map(str::to_string)).unwrap();
        assert_eq!(info.status, Charging);
        assert!((info.power_watts() - 25.0).abs() < 0.001);
        assert!((info.energy_now_wh() - 30.0).abs() < 0.001);
    }
}

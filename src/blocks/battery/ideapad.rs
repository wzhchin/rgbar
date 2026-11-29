use std::fs;
use std::path::Path;

const CONSERVATION_MODE_PATH: &str =
    "/sys/bus/platform/drivers/ideapad_acpi/VPC2004:00/conservation_mode";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ConservationMode {
    On,
    Off,
    Unavailable,
}

pub(super) fn detect_conservation_mode_path() -> Option<&'static Path> {
    let path = Path::new(CONSERVATION_MODE_PATH);
    path.is_file().then_some(path)
}

pub(super) fn get_conservation_mode(path: &Path) -> ConservationMode {
    match fs::read_to_string(path).as_deref().map(str::trim) {
        Ok("1") => ConservationMode::On,
        Ok("0") => ConservationMode::Off,
        _ => ConservationMode::Unavailable,
    }
}

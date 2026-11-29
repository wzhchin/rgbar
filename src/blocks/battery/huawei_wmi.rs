use gtk::gio::{self, prelude::FileExt};

pub(super) const CHARGE_THRESHOLDS_PATH: &str =
    "/sys/devices/platform/huawei-wmi/charge_control_thresholds";

pub(super) async fn read_charge_thresholds(file: &gio::File) -> Option<(u8, u8)> {
    let (contents, _) = file.load_contents_future().await.ok()?;
    parse_charge_thresholds(&contents)
}

fn parse_charge_thresholds(contents: &[u8]) -> Option<(u8, u8)> {
    let mut thresholds = std::str::from_utf8(contents).ok()?.split_ascii_whitespace();
    let start = thresholds.next()?.parse::<u8>().ok()?;
    let stop = thresholds.next()?.parse::<u8>().ok()?;

    (thresholds.next().is_none() && start <= 100 && stop <= 100).then_some((start, stop))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_huawei_charge_thresholds() {
        assert_eq!(parse_charge_thresholds(b"40 70\n"), Some((40, 70)));
        assert_eq!(parse_charge_thresholds(b"0 100\n"), Some((0, 100)));
        assert_eq!(parse_charge_thresholds(b"0 0\n"), Some((0, 0)));
        for invalid in [b"40".as_slice(), b"40 70 90", b"40 101", b"-1 70", b"\xff"] {
            assert_eq!(parse_charge_thresholds(invalid), None);
        }
    }
}

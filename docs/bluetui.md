# How bluetui reads Bluetooth battery levels

## Project overview

bluetui is a terminal interface for managing Bluetooth on Linux, written in Rust. [Source repository](https://github.com/pythops/bluetui)

## Dependencies

```toml
bluer = { version = "0.17", features = ["full"] }
libdbus-sys = { version = "0.2", features = ["vendored"] }
```

## Reading battery levels

### Source file

`src/bluetooth.rs`

### Implementation

bluetui uses `bluer` to read battery levels over D-Bus from BlueZ, the Linux Bluetooth stack.

```rust
// Device definition
#[derive(Debug, Clone)]
pub struct Device {
    device: BTDevice,
    pub addr: Address,
    pub icon: &'static str,
    pub alias: String,
    pub is_paired: bool,
    pub is_favorite: bool,
    pub is_trusted: bool,
    pub is_connected: bool,
    pub battery_percentage: Option<u8>,
}

// Read battery levels when listing devices.
pub async fn get_all_devices(
    adapter: &Adapter,
    favorite_devices: &[Address],
) -> AppResult<(Vec<Device>, Vec<Device>)> {
    // ...
    for addr in connected_devices_addresses {
        let device = adapter.device(addr)?;
        
        // Read the battery percentage through bluer.
        let battery_percentage = device.battery_percentage().await?;
        
        // ...
    }
}
```

### Battery display

`src/app.rs` picks a Nerd Font icon based on the battery percentage.

```rust
{
    if let Some(battery_percentage) = d.battery_percentage {
        match battery_percentage {
            n if n >= 90 => format!("{battery_percentage}% 󰥈 "),
            n if (80..90).contains(&n) => format!("{battery_percentage}% 󰥅 "),
            n if (70..80).contains(&n) => format!("{battery_percentage}% 󰥄 "),
            n if (60..70).contains(&n) => format!("{battery_percentage}% 󰥃 "),
            n if (50..60).contains(&n) => format!("{battery_percentage}% 󰥂 "),
            n if (40..50).contains(&n) => format!("{battery_percentage}% 󰥁 "),
            n if (30..40).contains(&n) => format!("{battery_percentage}% 󰥀 "),
            n if (20..30).contains(&n) => format!("{battery_percentage}% 󰤿 "),
            n if (10..20).contains(&n) => format!("{battery_percentage}% 󰤾 "),
            _ => format!("{battery_percentage}% 󰤾 "),
        }
    } else {
        String::new()
    }
}
```

## Technical details

1. The `bluer` crate provides asynchronous Rust bindings for BlueZ over D-Bus. [API documentation](https://docs.rs/bluer/)

2. BlueZ exposes battery levels through the `org.bluez.Battery1` interface. The device must be connected, and GATT devices report their battery level through the Battery Service.

3. The app refreshes device status every second through `tick()`.

## References

- [BlueZ D-Bus Battery API](https://github.com/bluez/bluez/blob/master/doc/battery-api.txt)
- [`bluer` crate](https://crates.io/crates/bluer)

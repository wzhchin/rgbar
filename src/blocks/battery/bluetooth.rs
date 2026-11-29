use gtk::{gio, glib};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

type Properties = HashMap<String, glib::Variant>;
type Interfaces = HashMap<String, Properties>;
type ManagedObjects = HashMap<glib::variant::ObjectPath, Interfaces>;

#[derive(Debug, Clone)]
pub struct BluetoothBattery {
    pub name: String,
    pub percentage: u8,
}

#[derive(Clone)]
pub struct BluetoothBatteryMonitor {
    batteries: Rc<RefCell<Vec<BluetoothBattery>>>,
}

impl BluetoothBatteryMonitor {
    pub fn new() -> Self {
        Self {
            batteries: Rc::new(RefCell::new(Vec::new())),
        }
    }

    pub fn start(&self) {
        let batteries = Rc::downgrade(&self.batteries);

        glib::MainContext::ref_thread_default().spawn_local(async move {
            let connection = match gio::bus_get_future(gio::BusType::System).await {
                Ok(connection) => connection,
                Err(e) => {
                    tracing::error!("Failed to connect to the system bus: {e}");
                    return;
                }
            };

            while let Some(cache) = batteries.upgrade() {
                match Self::read_batteries(&connection).await {
                    Ok(updated) => {
                        tracing::info!("Bluetooth batteries updated: {updated:?}");
                        *cache.borrow_mut() = updated;
                    }
                    Err(e) => tracing::error!("Error refreshing bluetooth batteries: {e}"),
                }
                drop(cache);
                glib::timeout_future(Duration::from_secs(5)).await;
            }
        });
    }

    async fn read_batteries(
        connection: &gio::DBusConnection,
    ) -> Result<Vec<BluetoothBattery>, glib::Error> {
        let reply = connection
            .call_future(
                Some("org.bluez"),
                "/",
                "org.freedesktop.DBus.ObjectManager",
                "GetManagedObjects",
                None,
                None,
                gio::DBusCallFlags::NONE,
                3000,
            )
            .await?;
        let (objects,) = reply.get::<(ManagedObjects,)>().ok_or_else(|| {
            glib::Error::new(
                gio::IOErrorEnum::InvalidData,
                "Invalid response from BlueZ GetManagedObjects",
            )
        })?;

        Ok(objects
            .values()
            .filter_map(|interfaces| {
                let device = interfaces.get("org.bluez.Device1")?;
                if !device.get("Connected")?.get::<bool>()? {
                    return None;
                }

                let battery = interfaces.get("org.bluez.Battery1")?;
                let percentage = battery.get("Percentage")?.get::<u8>()?;
                let name = device
                    .get("Alias")
                    .and_then(glib::Variant::str)
                    .or_else(|| device.get("Address").and_then(glib::Variant::str))?
                    .to_owned();
                Some(BluetoothBattery { name, percentage })
            })
            .collect())
    }

    pub fn get_batteries(&self) -> Vec<BluetoothBattery> {
        self.batteries.borrow().clone()
    }
}

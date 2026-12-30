use gio::{
    glib::{variant::ObjectPath, Variant},
    BusType, DBusCallFlags, DBusConnection,
};
use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver},
    time::Duration,
};

type Properties = HashMap<String, Variant>;
type Objects = HashMap<ObjectPath, HashMap<String, Properties>>;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Link {
    #[default]
    Unavailable,
    Off,
    Idle,
    Connected(Option<u8>),
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Status {
    pub volume: Option<(u16, bool)>,
    pub brightness: Option<u16>,
    pub wifi: Link,
    pub bluetooth: Link,
}

fn objects(bus: &DBusConnection, name: &str, path: &str) -> Option<Objects> {
    let reply = bus
        .call_sync(
            Some(name),
            path,
            "org.freedesktop.DBus.ObjectManager",
            "GetManagedObjects",
            None,
            None,
            DBusCallFlags::NO_AUTO_START,
            1500,
            None::<&gio::Cancellable>,
        )
        .ok()?;
    reply.child_value(0).get()
}

fn wifi(objects: &Objects) -> Link {
    const NM: &str = "org.freedesktop.NetworkManager";
    let mut state = Link::Unavailable;
    for interfaces in objects.values() {
        let Some(radio) = interfaces.get("org.freedesktop.NetworkManager.Device.Wireless") else {
            continue;
        };
        let Some(device) = interfaces.get("org.freedesktop.NetworkManager.Device") else {
            continue;
        };
        state = Link::Idle;
        if device.get("State").and_then(Variant::get::<u32>) == Some(100) {
            let strength = radio
                .get("ActiveAccessPoint")
                .and_then(Variant::get::<ObjectPath>)
                .and_then(|path| objects.get(&path))
                .and_then(|i| i.get("org.freedesktop.NetworkManager.AccessPoint"))
                .and_then(|props| props.get("Strength"))
                .and_then(Variant::get::<u8>);
            return Link::Connected(strength);
        }
    }
    if state == Link::Idle
        && objects.values().filter_map(|i| i.get(NM)).any(|p| {
            ["WirelessEnabled", "WirelessHardwareEnabled"]
                .iter()
                .any(|k| p.get(*k).and_then(Variant::get::<bool>) == Some(false))
        })
    {
        Link::Off
    } else {
        state
    }
}

fn bluetooth(objects: &Objects) -> Link {
    let mut state = Link::Unavailable;
    for interfaces in objects.values() {
        if let Some(adapter) = interfaces.get("org.bluez.Adapter1") {
            if adapter.get("Powered").and_then(Variant::get::<bool>) == Some(true) {
                state = Link::Idle;
            } else if state == Link::Unavailable {
                state = Link::Off;
            }
        }
        if let Some(device) = interfaces.get("org.bluez.Device1") {
            if device.get("Connected").and_then(Variant::get::<bool>) == Some(true) {
                // Approximate signal bars, not a battery or throughput percentage.
                let signal = device
                    .get("RSSI")
                    .and_then(Variant::get::<i16>)
                    .map(|dbm| ((dbm.clamp(-100, -50) + 100) * 2) as u8);
                return Link::Connected(signal);
            }
        }
    }
    state
}

fn get_volume() -> Option<(u16, bool)> {
    let output = std::process::Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = std::str::from_utf8(&output.stdout).ok()?;
    let value = text.split_whitespace().nth(1)?.parse::<f64>().ok()?;
    Some(((value * 100.).round() as u16, text.contains("MUTED")))
}

fn get_brightness() -> Option<u16> {
    let mut paths: Vec<_> = std::fs::read_dir("/sys/class/backlight")
        .ok()?
        .flatten()
        .map(|d| d.path())
        .collect();
    paths.sort();
    paths.into_iter().find_map(|path| {
        let read = |key: &str| {
            std::fs::read_to_string(path.join(key))
                .ok()?
                .trim()
                .parse::<f64>()
                .ok()
        };
        let max = read("max_brightness")?;
        let level = read("brightness")?;
        (max > 0.).then(|| (100. * level / max).round() as u16)
    })
}

fn read() -> Status {
    let levels = Status {
        volume: get_volume(),
        brightness: get_brightness(),
        ..Status::default()
    };
    let Ok(bus) = gio::bus_get_sync(BusType::System, None::<&gio::Cancellable>) else {
        return levels;
    };
    Status {
        wifi: objects(&bus, "org.freedesktop.NetworkManager", "/org/freedesktop")
            .as_ref()
            .map(wifi)
            .unwrap_or_default(),
        bluetooth: objects(&bus, "org.bluez", "/")
            .as_ref()
            .map(bluetooth)
            .unwrap_or_default(),
        ..levels
    }
}

#[derive(Default)]
pub struct Monitor {
    stream: Option<Receiver<Status>>,
    last: Status,
}
impl Monitor {
    pub fn status(&mut self) -> Status {
        let rx = self.stream.get_or_insert_with(|| {
            let (tx, rx) = mpsc::sync_channel(1);
            std::thread::spawn(move || {
                while tx.send(read()).is_ok() {
                    std::thread::sleep(Duration::from_secs(2));
                }
            });
            rx
        });
        if let Ok(status) = rx.try_recv() {
            self.last = status;
        }
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gio::glib::variant::ToVariant;

    #[test]
    fn wifi_states() {
        let path = ObjectPath::try_from("/device").unwrap();
        let ap = ObjectPath::try_from("/ap").unwrap();
        let mut objects = Objects::new();
        assert_eq!(wifi(&objects), Link::Unavailable);
        let interfaces = objects.entry(path.clone()).or_default();
        interfaces.insert(
            "org.freedesktop.NetworkManager.Device.Wireless".into(),
            HashMap::from([("ActiveAccessPoint".into(), ap.to_variant())]),
        );
        interfaces.insert(
            "org.freedesktop.NetworkManager.Device".into(),
            HashMap::from([("State".into(), 30u32.to_variant())]),
        );
        assert_eq!(wifi(&objects), Link::Idle);
        objects.get_mut(&path).unwrap().insert(
            "org.freedesktop.NetworkManager".into(),
            HashMap::from([("WirelessEnabled".into(), false.to_variant())]),
        );
        assert_eq!(wifi(&objects), Link::Off);
        let interfaces = objects.get_mut(&path).unwrap();
        interfaces.remove("org.freedesktop.NetworkManager");
        interfaces
            .get_mut("org.freedesktop.NetworkManager.Device")
            .unwrap()
            .insert("State".into(), 100u32.to_variant());
        assert_eq!(wifi(&objects), Link::Connected(None));
        objects.entry(ap).or_default().insert(
            "org.freedesktop.NetworkManager.AccessPoint".into(),
            HashMap::from([("Strength".into(), 75u8.to_variant())]),
        );
        assert_eq!(wifi(&objects), Link::Connected(Some(75)));
    }

    #[test]
    fn bluetooth_states() {
        let path = ObjectPath::try_from("/adapter").unwrap();
        let mut objects = Objects::new();
        assert_eq!(bluetooth(&objects), Link::Unavailable);
        for (on, expected) in [(false, Link::Off), (true, Link::Idle)] {
            objects.entry(path.clone()).or_default().insert(
                "org.bluez.Adapter1".into(),
                HashMap::from([("Powered".into(), on.to_variant())]),
            );
            assert_eq!(bluetooth(&objects), expected);
        }
        let device = ObjectPath::try_from("/device").unwrap();
        objects.entry(device.clone()).or_default().insert(
            "org.bluez.Device1".into(),
            HashMap::from([("Connected".into(), true.to_variant())]),
        );
        assert_eq!(bluetooth(&objects), Link::Connected(None));
        objects
            .get_mut(&device)
            .unwrap()
            .get_mut("org.bluez.Device1")
            .unwrap()
            .insert("RSSI".into(), (-75i16).to_variant());
        assert_eq!(bluetooth(&objects), Link::Connected(Some(50)));
    }

    #[test]
    #[ignore = "read live NetworkManager and BlueZ state"]
    fn live() {
        println!("{:?}", super::read());
    }
}

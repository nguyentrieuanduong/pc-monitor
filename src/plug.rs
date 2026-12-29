//! Counts how often plug-in devices disappear. Fed by Windows' plug events, so it costs nothing in between.

const WINDOW_MS: u64 = 10 * 60 * 1000;
/// Keeps a device that flaps for hours from using ever more memory.
const MAX_DROPS: usize = 1000;
const MAX_DEVICES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    Arrived,
    Removed,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Label {
    /// Built in, or part of another device, so not worth a row.
    Hidden,
    Shown(String),
}

#[derive(Debug, PartialEq)]
pub struct DeviceState {
    pub name: String,
    pub connected: bool,
    pub recent_drops: usize,
    /// Milliseconds since 1970.
    pub last_drop: Option<u64>,
}

#[derive(Default)]
pub struct Plugs {
    devices: Vec<Device>,
}

struct Device {
    /// Windows' instance ids; the same device has another one on every port.
    latest_id: String,
    present: Vec<String>,
    drops: Vec<u64>,
    last_drop: Option<u64>,
    label: Option<Label>,
}

impl Plugs {
    /// `now` is in milliseconds since 1970.
    pub fn change(&mut self, id: &str, change: Change, now: u64) {
        let id = id.to_ascii_uppercase();
        let Some(model) = model(&id) else { return };
        let known = self.devices.iter().position(|d| self::model(&d.latest_id) == Some(model));
        let at = match (known, change) {
            (Some(at), _) => at,
            (None, Change::Arrived) if self.devices.len() < MAX_DEVICES => {
                self.devices.push(Device::new(id.clone()));
                self.devices.len() - 1
            }
            _ => return,
        };
        self.devices[at].change(id, change, now);
    }

    /// Ids of devices that still need `set_label`.
    pub fn unlabelled(&self) -> Vec<String> {
        self.devices.iter().filter(|d| d.label.is_none()).map(|d| d.latest_id.clone()).collect()
    }

    pub fn set_label(&mut self, id: &str, label: Label) {
        let id = id.to_ascii_uppercase();
        if let Some(device) = self.devices.iter_mut().find(|d| model(&d.latest_id) == model(&id)) {
            device.label = Some(label);
        }
    }

    pub fn report(&self, now: u64) -> Vec<DeviceState> {
        self.devices.iter().filter_map(|d| d.report(now)).collect()
    }
}

impl Device {
    fn new(id: String) -> Self {
        Device { latest_id: id, present: Vec::new(), drops: Vec::new(), last_drop: None, label: None }
    }

    fn change(&mut self, id: String, change: Change, now: u64) {
        let place = self.present.iter().position(|p| *p == id);
        match (change, place) {
            (Change::Arrived, None) => {
                self.latest_id.clone_from(&id);
                self.present.push(id);
            }
            (Change::Removed, Some(place)) => {
                self.present.swap_remove(place);
                self.drops.retain(|&at| is_recent(at, now));
                if self.drops.len() == MAX_DROPS {
                    self.drops.remove(0);
                }
                self.drops.push(now);
                self.last_drop = Some(now);
            }
            _ => {}
        }
    }

    fn report(&self, now: u64) -> Option<DeviceState> {
        let Some(Label::Shown(name)) = &self.label else { return None };
        Some(DeviceState {
            name: name.clone(),
            connected: !self.present.is_empty(),
            recent_drops: self.drops.iter().filter(|&&at| is_recent(at, now)).count(),
            last_drop: self.last_drop,
        })
    }
}

fn is_recent(at: u64, now: u64) -> bool {
    now.saturating_sub(at) <= WINDOW_MS
}

/// The part of an instance id that stays the same on every port: `USB4\VID_174C&PID_2461`.
fn model(id: &str) -> Option<&str> {
    let (model, place) = id.rsplit_once('\\')?;
    // A USB4 device that fails before it can say what it is has vendor 0000.
    let is_followed =
        (model.starts_with(r"USB4\VID_") && !model.starts_with(r"USB4\VID_0000")) || model.starts_with(r"PCI\VEN_");
    (is_followed && !place.is_empty() && model.matches('\\').count() == 1).then_some(model)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: &str = r"USB4\VID_174C&PID_2461\6&10278D45&0&2";
    const RIGHT: &str = r"USB4\VID_174C&PID_2461\6&C6DA351&0&2";
    const GPU: &str = r"PCI\VEN_1002&DEV_7551&SUBSYS_54131849&REV_C0\8&123D2DED&0&000000000021";
    const MINUTE: u64 = 60_000;

    fn plugged(id: &str, name: &str) -> Plugs {
        let mut plugs = Plugs::default();
        plugs.change(id, Change::Arrived, 0);
        plugs.set_label(id, Label::Shown(name.into()));
        plugs
    }

    fn state(name: &str, connected: bool, recent_drops: usize, last_drop: Option<u64>) -> DeviceState {
        DeviceState { name: name.into(), connected, recent_drops, last_drop }
    }

    #[test]
    fn a_connected_device_has_no_drops() {
        assert_eq!(plugged(LEFT, "Adapter").report(5), [state("Adapter", true, 0, None)]);
    }

    #[test]
    fn each_disconnect_counts_once_and_reconnecting_keeps_the_count() {
        let mut plugs = plugged(LEFT, "Adapter");
        plugs.change(LEFT, Change::Removed, 10);
        plugs.change(LEFT, Change::Removed, 11);
        assert_eq!(plugs.report(12), [state("Adapter", false, 1, Some(10))]);
        plugs.change(LEFT, Change::Arrived, 20);
        plugs.change(LEFT, Change::Arrived, 21);
        plugs.change(LEFT, Change::Removed, 30);
        plugs.change(LEFT, Change::Arrived, 40);
        assert_eq!(plugs.report(50), [state("Adapter", true, 2, Some(30))]);
    }

    #[test]
    fn drops_leave_the_count_after_ten_minutes_but_the_last_one_stays_known() {
        let mut plugs = plugged(LEFT, "Adapter");
        plugs.change(LEFT, Change::Removed, MINUTE);
        assert_eq!(plugs.report(11 * MINUTE)[0].recent_drops, 1);
        assert_eq!(plugs.report(11 * MINUTE + 1), [state("Adapter", false, 0, Some(MINUTE))]);
    }

    #[test]
    fn moving_to_another_port_continues_the_count() {
        let mut plugs = plugged(LEFT, "Adapter");
        plugs.change(LEFT, Change::Removed, 10);
        plugs.change(RIGHT, Change::Arrived, 20);
        plugs.change(RIGHT, Change::Removed, 30);
        assert_eq!(plugs.report(40), [state("Adapter", false, 2, Some(30))]);
    }

    #[test]
    fn one_of_two_equal_devices_can_drop_while_the_other_stays() {
        let mut plugs = plugged(LEFT, "Adapter");
        plugs.change(RIGHT, Change::Arrived, 1);
        plugs.change(LEFT, Change::Removed, 10);
        assert_eq!(plugs.report(11), [state("Adapter", true, 1, Some(10))]);
    }

    #[test]
    fn letter_case_of_ids_does_not_matter() {
        let mut plugs = plugged(&LEFT.to_lowercase(), "Adapter");
        plugs.change(LEFT, Change::Removed, 10);
        assert_eq!(plugs.report(11), [state("Adapter", false, 1, Some(10))]);
    }

    #[test]
    fn only_labelled_devices_that_are_not_hidden_are_reported() {
        let mut plugs = plugged(GPU, "Card");
        plugs.change(LEFT, Change::Arrived, 0);
        assert_eq!(plugs.unlabelled(), [LEFT]);
        plugs.set_label(LEFT, Label::Hidden);
        assert!(plugs.unlabelled().is_empty());
        assert_eq!(plugs.report(1), [state("Card", true, 0, None)]);
    }

    #[test]
    fn a_device_flapping_for_hours_stays_bounded() {
        let mut plugs = plugged(LEFT, "Adapter");
        for i in 0..50_000 {
            plugs.change(LEFT, Change::Removed, i * 10);
            plugs.change(LEFT, Change::Arrived, i * 10 + 5);
        }
        assert_eq!(plugs.report(500_000)[0].recent_drops, MAX_DROPS);
        assert!(plugs.devices[0].drops.len() <= MAX_DROPS);
    }

    #[test]
    fn only_usb4_and_pci_devices_are_followed() {
        assert_eq!(model(LEFT), Some(r"USB4\VID_174C&PID_2461"));
        assert_eq!(model(GPU), Some(r"PCI\VEN_1002&DEV_7551&SUBSYS_54131849&REV_C0"));
        for other in [
            "", r"\", r"\\", "USB4", r"USB4\VID_174C&PID_2461", r"USB4\VID_174C&PID_2461\", r"USB4\VID_0000&PID_0000\6&1",
            r"USB4\ROOT_DEVICE_ROUTER&VID_1022&PID_1669\5&1", r"USB\VID_046D&PID_C52B\5", r"SWD\PRINTENUM\{97FA911A}",
        ] {
            assert_eq!(model(other), None, "{other}");
        }
    }

    #[test]
    fn generated_ids_never_panic_and_only_whole_ids_are_followed() {
        let pieces = [r"USB4\VID_", r"PCI\VEN_", r"\", "&", "0000", "174C", "é", "\u{FFFD}", "\0", "x"];
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = |limit: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % limit as u64) as usize
        };
        let mut plugs = Plugs::default();
        let mut followed = 0;
        for now in 0..100_000 {
            let id: String = (0..next(7)).map(|_| pieces[next(pieces.len())]).collect();
            let change = if next(2) == 0 { Change::Arrived } else { Change::Removed };
            plugs.change(&id, change, now);
            if let Some(model) = model(&id) {
                followed += 1;
                assert!(id.starts_with(model) && id.len() > model.len() + 1 && id.matches('\\').count() == 2, "{id}");
            }
        }
        assert!(followed > 100);
        assert!(plugs.devices.len() <= MAX_DEVICES);
    }
}

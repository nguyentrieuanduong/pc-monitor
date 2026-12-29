//! Pure calculations: raw Windows counters in, percentages and JSON out.

use crate::plug::DeviceState;
use std::fmt::Write;

#[derive(Clone, Copy, Default)]
pub struct CpuTimes {
    pub idle: u64,
    /// Windows includes idle time in kernel time.
    pub kernel: u64,
    pub user: u64,
}

#[derive(Clone, Copy, Default)]
pub struct DiskCounters {
    pub read: u64,
    pub written: u64,
    pub idle: u64,
    pub clock: u64,
}

#[derive(Debug, PartialEq)]
pub struct DiskLoad {
    pub id: u32,
    pub read_per_sec: u64,
    pub write_per_sec: u64,
    pub busy: f32,
    /// In °C.
    pub temp: Option<i16>,
}

#[derive(Debug, PartialEq)]
pub struct GpuLoad {
    pub name: String,
    /// None when Windows does not provide GPU engine counters.
    pub load: Option<f32>,
    pub vram_used: u64,
    pub vram_total: u64,
    /// In °C.
    pub temp: Option<f32>,
}

pub struct Sample {
    pub cpu: f32,
    pub ram_used: u64,
    pub ram_total: u64,
    pub disks: Vec<DiskLoad>,
    pub gpus: Vec<GpuLoad>,
    /// None when Windows does not report plugging and unplugging.
    pub devices: Option<Vec<DeviceState>>,
}

pub fn percent(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        return 0.0;
    }
    (part as f64 * 100.0 / whole as f64).min(100.0) as f32
}

pub fn cpu_load(before: CpuTimes, now: CpuTimes) -> f32 {
    let idle = now.idle.saturating_sub(before.idle);
    let total = now.kernel.saturating_sub(before.kernel) + now.user.saturating_sub(before.user);
    percent(total.saturating_sub(idle), total)
}

/// `idle` and `clock` count 100 ns units.
pub fn disk_load(id: u32, before: DiskCounters, now: DiskCounters) -> DiskLoad {
    let elapsed = now.clock.saturating_sub(before.clock);
    let idle = now.idle.saturating_sub(before.idle);
    let per_sec = |from: u64, to: u64| (to.saturating_sub(from) as u128 * 10_000_000 / elapsed.max(1) as u128) as u64;
    DiskLoad {
        id,
        read_per_sec: per_sec(before.read, now.read),
        write_per_sec: per_sec(before.written, now.written),
        busy: percent(elapsed.saturating_sub(idle), elapsed),
        temp: None,
    }
}

/// Windows reports tenths of a degree, and 0 when the driver has no reading.
pub fn gpu_temperature(tenths: u32) -> Option<f32> {
    (1..=2_000).contains(&tenths).then_some(tenths as f32 / 10.0)
}

/// Reads the drive's overall temperature from a STORAGE_TEMPERATURE_DATA_DESCRIPTOR.
pub fn drive_temperature(descriptor: &[u8]) -> Option<i16> {
    const COUNT_AT: usize = 12;
    const FIRST_SENSOR_AT: usize = 24;
    const SENSOR_SIZE: usize = 16;
    const OVERALL: i16 = 0;
    let i16_at = |at: usize| Some(i16::from_le_bytes(descriptor.get(at..at + 2)?.try_into().ok()?));
    let count = i16_at(COUNT_AT)? as u16 as usize;
    let sensors = descriptor.get(FIRST_SENSOR_AT..)?.len() / SENSOR_SIZE;
    (0..count.min(sensors))
        .map(|i| FIRST_SENSOR_AT + i * SENSOR_SIZE)
        .find(|&at| i16_at(at) == Some(OVERALL))
        .and_then(|at| i16_at(at + 2))
        .filter(|temp| (-50..=200).contains(temp))
}

pub fn write_json(sample: &Sample, out: &mut String) {
    out.clear();
    append_json(sample, out).expect("writing to a String cannot fail");
}

fn append_json(sample: &Sample, out: &mut String) -> std::fmt::Result {
    write!(out, r#"{{"cpu":{:.1},"ram":[{},{}],"disks":["#, sample.cpu, sample.ram_used, sample.ram_total)?;
    for (i, d) in sample.disks.iter().enumerate() {
        let comma = if i == 0 { "" } else { "," };
        write!(
            out,
            r#"{comma}{{"id":{},"read":{},"write":{},"busy":{:.1},"temp":"#,
            d.id, d.read_per_sec, d.write_per_sec, d.busy
        )?;
        match d.temp {
            Some(temp) => write!(out, "{temp}}}")?,
            None => out.push_str("null}"),
        }
    }
    out.push_str(r#"],"gpus":["#);
    for (i, g) in sample.gpus.iter().enumerate() {
        out.push_str(if i == 0 { r#"{"name":""# } else { r#",{"name":""# });
        append_escaped(&g.name, out);
        out.push_str(r#"","load":"#);
        match g.load {
            Some(load) => write!(out, "{load:.1}")?,
            None => out.push_str("null"),
        }
        write!(out, r#","vram":[{},{}],"temp":"#, g.vram_used, g.vram_total)?;
        match g.temp {
            Some(temp) => write!(out, "{temp:.1}}}")?,
            None => out.push_str("null}"),
        }
    }
    out.push_str(r#"],"devices":"#);
    let Some(devices) = &sample.devices else {
        out.push_str("null}");
        return Ok(());
    };
    out.push('[');
    for (i, d) in devices.iter().enumerate() {
        out.push_str(if i == 0 { r#"{"name":""# } else { r#",{"name":""# });
        append_escaped(&d.name, out);
        write!(out, r#"","connected":{},"drops":{},"last":"#, d.connected, d.recent_drops)?;
        match d.last_drop {
            Some(at) => write!(out, "{at}}}")?,
            None => out.push_str("null}"),
        }
    }
    out.push_str("]}");
    Ok(())
}

fn append_escaped(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '"' | '\\' => out.extend(['\\', ch]),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_is_bounded_and_survives_a_zero_total() {
        assert_eq!(percent(1, 4), 25.0);
        assert_eq!(percent(5, 4), 100.0);
        assert_eq!(percent(5, 0), 0.0);
    }

    #[test]
    fn cpu_load_does_not_count_idle_time_inside_kernel_time() {
        let before = CpuTimes { idle: 100, kernel: 200, user: 50 };
        let now = CpuTimes { idle: 160, kernel: 280, user: 70 };
        assert_eq!(cpu_load(before, now), 40.0);
    }

    #[test]
    fn cpu_load_is_zero_when_counters_go_backwards() {
        let before = CpuTimes { idle: 100, kernel: 200, user: 50 };
        assert_eq!(cpu_load(before, CpuTimes::default()), 0.0);
    }

    #[test]
    fn disk_load_reports_bytes_per_second_and_busy_share() {
        let before = DiskCounters { read: 1_000, written: 0, idle: 0, clock: 0 };
        let now = DiskCounters { read: 5_000, written: 2_000, idle: 15_000_000, clock: 20_000_000 };
        let expected = DiskLoad { id: 3, read_per_sec: 2_000, write_per_sec: 1_000, busy: 25.0, temp: None };
        assert_eq!(disk_load(3, before, now), expected);
    }

    #[test]
    fn disk_load_is_zero_when_no_time_passed_or_disk_was_swapped() {
        let big = DiskCounters { read: 9, written: 9, idle: 9, clock: 9 };
        let idle = DiskLoad { id: 0, read_per_sec: 0, write_per_sec: 0, busy: 0.0, temp: None };
        assert_eq!(disk_load(0, big, big), idle);
        assert_eq!(disk_load(0, big, DiskCounters::default()), idle);
    }

    #[test]
    fn json_has_every_reading_and_escapes_device_names() {
        let sample = Sample {
            cpu: 12.34,
            ram_used: 5,
            ram_total: 10,
            disks: vec![DiskLoad { id: 0, read_per_sec: 1, write_per_sec: 2, busy: 3.0, temp: Some(60) }],
            gpus: vec![
                GpuLoad { name: "A\"\\\n<b>".into(), load: Some(99.96), vram_used: 7, vram_total: 8, temp: Some(29.04) },
                GpuLoad { name: "B".into(), load: None, vram_used: 0, vram_total: 1, temp: None },
            ],
            devices: Some(vec![
                DeviceState { name: "C\"".into(), connected: true, recent_drops: 4, last_drop: Some(9) },
                DeviceState { name: "D".into(), connected: false, recent_drops: 0, last_drop: None },
            ]),
        };
        let mut out = String::from("stale");
        write_json(&sample, &mut out);
        assert_eq!(
            out,
            r#"{"cpu":12.3,"ram":[5,10],"disks":[{"id":0,"read":1,"write":2,"busy":3.0,"temp":60}],"gpus":[{"name":"A\"\\ <b>","load":100.0,"vram":[7,8],"temp":29.0},{"name":"B","load":null,"vram":[0,1],"temp":null}],"devices":[{"name":"C\"","connected":true,"drops":4,"last":9},{"name":"D","connected":false,"drops":0,"last":null}]}"#
        );
    }

    #[test]
    fn json_says_when_plug_events_are_unavailable() {
        let sample = Sample { cpu: 0.0, ram_used: 0, ram_total: 1, disks: vec![], gpus: vec![], devices: None };
        let mut out = String::new();
        write_json(&sample, &mut out);
        assert_eq!(out, r#"{"cpu":0.0,"ram":[0,1],"disks":[],"gpus":[],"devices":null}"#);
    }

    #[test]
    fn gpu_temperature_is_in_tenths_and_missing_or_absurd_values_are_dropped() {
        assert_eq!(gpu_temperature(291), Some(29.1));
        assert_eq!(gpu_temperature(0), None);
        assert_eq!(gpu_temperature(u32::MAX), None);
    }

    /// As returned by this PC's SK Hynix drive: 60 °C overall, sensors at 70 and 60 °C.
    const DRIVE: &str = "28000000480000005700560003000000000000000000000000003c0056000080010101000000000001004600eefe\
        0080010101000000000002003c00eefe00800101010000000000";

    fn drive_bytes() -> Vec<u8> {
        (0..DRIVE.len() / 2).map(|i| u8::from_str_radix(&DRIVE[i * 2..i * 2 + 2], 16).unwrap()).collect()
    }

    #[test]
    fn drive_temperature_is_the_overall_one() {
        assert_eq!(drive_temperature(&drive_bytes()), Some(60));
    }

    #[test]
    fn drives_without_a_reading_have_no_temperature() {
        let mut bytes = drive_bytes();
        bytes[26..28].copy_from_slice(&i16::MIN.to_le_bytes());
        assert_eq!(drive_temperature(&bytes), None);
        assert_eq!(drive_temperature(&drive_bytes()[..24]), None);
        assert_eq!(drive_temperature(&[]), None);
    }

    #[test]
    fn damaged_drive_descriptors_never_panic_or_give_absurd_values() {
        let good = drive_bytes();
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..100_000 {
            let mut bad = good.clone();
            for _ in 0..3 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let at = (seed >> 8) as usize % bad.len();
                bad[at] = seed as u8;
            }
            bad.truncate((seed >> 32) as usize % (good.len() + 1));
            if let Some(temp) = drive_temperature(&bad) {
                assert!((-50..=200).contains(&temp), "{temp}");
            }
        }
    }
}

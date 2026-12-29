//! Turns two successive counter readings into one sample.

use crate::calc::{self, CpuTimes, DiskCounters, GpuLoad, Sample};
use crate::engines::{self, Reading};
use crate::win::{self, EngineCounters, Gpu};
use std::time::{Duration, Instant};

const MAX_DISKS: usize = 8;
/// How soon a GPU that was plugged in or reset shows up.
const GPU_RESCAN: Duration = Duration::from_secs(30);
/// Asking a drive takes about 10 ms and its temperature changes slowly.
const DRIVE_TEMPERATURE_EVERY: Duration = Duration::from_secs(10);

pub struct Sampler {
    cpu: CpuTimes,
    disks: [Option<DiskCounters>; MAX_DISKS],
    disk_temps: [Option<i16>; MAX_DISKS],
    disk_temps_read: Option<Instant>,
    gpus: Vec<Gpu>,
    gpus_listed: Option<Instant>,
    engine_counters: Option<EngineCounters>,
    engines: Option<Reading>,
}

impl Sampler {
    pub fn new() -> Self {
        Sampler {
            cpu: CpuTimes::default(),
            disks: Default::default(),
            disk_temps: Default::default(),
            disk_temps_read: None,
            gpus: Vec::new(),
            gpus_listed: None,
            engine_counters: EngineCounters::open(),
            engines: None,
        }
    }

    /// Loads cover the time since the previous call; the first call only sets the baseline.
    pub fn take(&mut self) -> Sample {
        let cpu_before = std::mem::replace(&mut self.cpu, win::cpu_times());
        let (ram_used, ram_total) = win::memory();
        Sample {
            cpu: calc::cpu_load(cpu_before, self.cpu),
            ram_used,
            ram_total,
            disks: self.take_disks(),
            gpus: self.take_gpus(),
            devices: None,
        }
    }

    fn take_disks(&mut self) -> Vec<calc::DiskLoad> {
        let read_temps = self.disk_temps_read.is_none_or(|t| t.elapsed() >= DRIVE_TEMPERATURE_EVERY);
        if read_temps {
            self.disk_temps_read = Some(Instant::now());
        }
        let mut loads = Vec::new();
        for (id, slot) in self.disks.iter_mut().enumerate() {
            let before = std::mem::replace(slot, win::disk(id as u32));
            if let Some(now) = *slot {
                if read_temps {
                    self.disk_temps[id] = win::drive_temperature(id as u32);
                }
                let load = calc::disk_load(id as u32, before.unwrap_or(now), now);
                loads.push(calc::DiskLoad { temp: self.disk_temps[id], ..load });
            }
        }
        loads
    }

    fn take_gpus(&mut self) -> Vec<GpuLoad> {
        if self.gpus_listed.is_none_or(|t| t.elapsed() >= GPU_RESCAN) {
            self.gpus = win::gpus();
            self.gpus_listed = Some(Instant::now());
        }
        let now = self.engine_counters.as_mut().and_then(EngineCounters::read);
        let before = std::mem::replace(&mut self.engines, now).unwrap_or_default();
        let loads: Vec<GpuLoad> = self
            .gpus
            .iter()
            .filter_map(|gpu| {
                Some(GpuLoad {
                    name: gpu.name.clone(),
                    load: self.engines.as_ref().map(|now| engines::load(&before, now, gpu.luid)),
                    vram_used: gpu.vram_used()?,
                    vram_total: gpu.vram_total,
                    temp: gpu.temperature(),
                })
            })
            .collect();
        if loads.len() < self.gpus.len() {
            self.gpus_listed = None;
        }
        loads
    }
}

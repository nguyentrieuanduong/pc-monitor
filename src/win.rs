//! Direct Windows calls. Struct layouts follow Microsoft's Win32 and WDK headers.

use crate::calc::{self, CpuTimes, DiskCounters};
use crate::engines::{self, Luid, Reading};
use std::ffi::c_void;
use std::mem::{size_of, size_of_val, zeroed};
use std::ptr::{null, null_mut};

#[link(name = "kernel32")]
extern "system" {
    fn GetSystemTimes(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    fn GlobalMemoryStatusEx(status: *mut MemoryStatus) -> i32;
    fn CreateFileW(
        name: *const u16, access: u32, share: u32, security: *const c_void, mode: u32, flags: u32, template: *mut c_void,
    ) -> *mut c_void;
    fn DeviceIoControl(
        file: *mut c_void, code: u32, input: *const c_void, input_len: u32, output: *mut c_void, output_len: u32,
        returned: *mut u32, overlapped: *mut c_void,
    ) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn D3DKMTEnumAdapters2(list: *mut AdapterList) -> i32;
    fn D3DKMTQueryAdapterInfo(query: *mut AdapterQuery) -> i32;
    fn D3DKMTQueryStatistics(query: *mut Statistics) -> i32;
    fn D3DKMTCloseAdapter(handle: *const u32) -> i32;
    fn D3DKMTOpenAdapterFromLuid(adapter: *mut OpenedAdapter) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn PerfOpenQueryHandle(machine: *const u16, query: *mut *mut c_void) -> u32;
    fn PerfAddCounters(query: *mut c_void, counter: *mut CounterId, size: u32) -> u32;
    fn PerfQueryCounterData(query: *mut c_void, block: *mut c_void, size: u32, needed: *mut u32) -> u32;
    fn PerfCloseQueryHandle(query: *mut c_void) -> u32;
}

#[link(name = "ws2_32")]
extern "system" {
    fn WSAPoll(fds: *mut PollFd, count: u32, timeout_ms: i32) -> i32;
}

#[repr(C)]
struct MemoryStatus {
    size: u32,
    load: u32,
    total: u64,
    available: u64,
    unused: [u64; 5],
}

/// DISK_PERFORMANCE
#[repr(C)]
struct DiskPerformance {
    read: u64,
    written: u64,
    read_time: u64,
    write_time: u64,
    idle_time: u64,
    counts: [u32; 4],
    query_time: u64,
    device: u32,
    manager: [u16; 8],
}

/// D3DKMT_ADAPTERINFO
#[repr(C)]
#[derive(Clone, Default)]
struct AdapterEntry {
    handle: u32,
    luid: Luid,
    sources: u32,
    precise_present: i32,
}

/// D3DKMT_ENUMADAPTERS2
#[repr(C)]
struct AdapterList {
    count: u32,
    adapters: *mut AdapterEntry,
}

/// D3DKMT_QUERYADAPTERINFO
#[repr(C)]
struct AdapterQuery {
    handle: u32,
    kind: u32,
    data: *mut c_void,
    size: u32,
}

/// D3DKMT_OPENADAPTERFROMLUID
#[repr(C)]
struct OpenedAdapter {
    luid: Luid,
    handle: u32,
}

/// D3DKMT_ADAPTER_PERFDATA
#[repr(C)]
#[derive(Default)]
struct AdapterPerformance {
    index: u32,
    memory_and_bus: [u64; 5],
    fan_rpm: u32,
    power: u32,
    temperature: u32,
    power_state_override: u8,
}

/// D3DKMT_QUERYSTATISTICS: `result` is a union read at fixed offsets, `item` is
/// the segment or engine number.
#[repr(C)]
struct Statistics {
    kind: u32,
    luid: Luid,
    process: *mut c_void,
    result: [u64; 97],
    item: u64,
}

/// PERF_COUNTER_IDENTIFIER followed by the instance name
#[repr(C, align(8))]
struct CounterId {
    set: [u8; 16],
    status: u32,
    size: u32,
    counter: u32,
    instance: u32,
    index: u32,
    reserved: u32,
    name: [u16; 4],
}

const _: () = assert!(size_of::<CounterId>() == 48);
const _: () = assert!(size_of::<MemoryStatus>() == 64);
const _: () = assert!(size_of::<DiskPerformance>() == 88);
const _: () = assert!(size_of::<AdapterEntry>() == 20);
const _: () = assert!(size_of::<Statistics>() == 808);
const _: () = assert!(size_of::<AdapterPerformance>() == 64);

const IOCTL_DISK_PERFORMANCE: u32 = 0x70020;
const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x2D1400;
const DEVICE_TEMPERATURE: u32 = 52;
const SHARE_READ_WRITE: u32 = 3;
const OPEN_EXISTING: u32 = 3;
const INVALID_HANDLE: *mut c_void = -1isize as *mut c_void;

const INFO_SEGMENT_SIZE: u32 = 3;
const INFO_REGISTRY: u32 = 8;
const INFO_PERFORMANCE: u32 = 62;
const STATS_ADAPTER: u32 = 0;
const STATS_SEGMENT: u32 = 3;

/// {978c167d-4764-4d9c-9824-14747351dc81}, "GPU Engine"
const GPU_ENGINE_SET: [u8; 16] =
    [0x7d, 0x16, 0x8c, 0x97, 0x64, 0x47, 0x9c, 0x4d, 0x98, 0x24, 0x14, 0x74, 0x73, 0x51, 0xdc, 0x81];
const RUNNING_TIME: u32 = 2;
const ANY: u32 = u32::MAX;

pub fn cpu_times() -> CpuTimes {
    let mut t = CpuTimes::default();
    // SAFETY: FILETIME is a little-endian 64-bit value; all three pointers are valid.
    unsafe { GetSystemTimes(&mut t.idle, &mut t.kernel, &mut t.user) };
    t
}

/// Used and total bytes.
pub fn memory() -> (u64, u64) {
    // SAFETY: plain integers, for which all zeroes is valid; `size` is set as required.
    let mut m: MemoryStatus = unsafe { zeroed() };
    m.size = size_of::<MemoryStatus>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut m) };
    (m.total.saturating_sub(m.available), m.total)
}

pub fn disk(id: u32) -> Option<DiskCounters> {
    // SAFETY: plain integers, for which all zeroes is valid.
    let mut p: DiskPerformance = unsafe { zeroed() };
    ask_drive(id, IOCTL_DISK_PERFORMANCE, &[], &mut p)?;
    Some(DiskCounters { read: p.read, written: p.written, idle: p.idle_time, clock: p.query_time })
}

/// In °C.
pub fn drive_temperature(id: u32) -> Option<i16> {
    let mut descriptor = [0u8; 512];
    let returned = ask_drive(id, IOCTL_STORAGE_QUERY_PROPERTY, &[DEVICE_TEMPERATURE, 0, 0], &mut descriptor)?;
    calc::drive_temperature(descriptor.get(..returned)?)
}

/// Returns how many bytes Windows wrote to `answer`.
fn ask_drive<T>(id: u32, question: u32, input: &[u32], answer: &mut T) -> Option<usize> {
    let path: Vec<u16> = format!(r"\\.\PhysicalDrive{id}").encode_utf16().chain([0]).collect();
    // SAFETY: `path` is NUL-terminated and both buffers match the sizes passed; callers use types
    // that are valid for any bytes. Asking for no access rights is what lets this run without admin.
    unsafe {
        let file = CreateFileW(path.as_ptr(), 0, SHARE_READ_WRITE, null(), OPEN_EXISTING, 0, null_mut());
        if file == INVALID_HANDLE {
            return None;
        }
        let mut returned = 0;
        let ok = DeviceIoControl(
            file, question, input.as_ptr().cast(), size_of_val(input) as u32, (&raw mut *answer).cast(),
            size_of::<T>() as u32, &mut returned, null_mut(),
        );
        CloseHandle(file);
        (ok != 0).then_some(returned as usize)
    }
}

pub struct Gpu {
    pub luid: Luid,
    pub name: String,
    pub vram_total: u64,
    segments: u32,
}

impl Gpu {
    pub fn vram_used(&self) -> Option<u64> {
        let mut used = 0;
        for i in 0..self.segments {
            let r = statistics(self.luid, STATS_SEGMENT, i)?;
            let (resident, is_system_memory) = (r[2], r[5] as u32 != 0);
            if !is_system_memory {
                used += resident;
            }
        }
        Some(used)
    }

    /// In °C. The adapter is opened only for the call, so that an external GPU can still be unplugged.
    pub fn temperature(&self) -> Option<f32> {
        let mut adapter = OpenedAdapter { luid: self.luid, handle: 0 };
        // SAFETY: `adapter` has the layout of D3DKMT_OPENADAPTERFROMLUID.
        if unsafe { D3DKMTOpenAdapterFromLuid(&mut adapter) } != 0 {
            return None;
        }
        let mut performance = AdapterPerformance::default();
        let answered = adapter_info(adapter.handle, INFO_PERFORMANCE, &mut performance);
        // SAFETY: opened above and closed once.
        unsafe { D3DKMTCloseAdapter(&adapter.handle) };
        answered.and_then(|()| calc::gpu_temperature(performance.temperature))
    }
}

/// GPUs with memory of their own, which leaves out software and remote-display adapters.
pub fn gpus() -> Vec<Gpu> {
    let mut list = AdapterList { count: 0, adapters: null_mut() };
    // SAFETY: a null pointer asks only for the count; the second call gets that much room.
    let adapters = unsafe {
        if D3DKMTEnumAdapters2(&mut list) != 0 {
            return Vec::new();
        }
        let mut adapters = vec![AdapterEntry::default(); list.count as usize];
        list.adapters = adapters.as_mut_ptr();
        if D3DKMTEnumAdapters2(&mut list) != 0 {
            return Vec::new();
        }
        adapters.truncate(list.count as usize);
        adapters
    };
    let found = adapters.iter().filter_map(describe).collect();
    for a in &adapters {
        // SAFETY: the handle came from the call above and is closed once. Holding it
        // open could stop an external GPU from being unplugged.
        unsafe { D3DKMTCloseAdapter(&a.handle) };
    }
    found
}

fn describe(adapter: &AdapterEntry) -> Option<Gpu> {
    let mut sizes = [0u64; 3];
    adapter_info(adapter.handle, INFO_SEGMENT_SIZE, &mut sizes)?;
    if sizes[0] == 0 {
        return None;
    }
    let mut names = [[0u16; 260]; 4];
    adapter_info(adapter.handle, INFO_REGISTRY, &mut names)?;
    let name = names[0].split(|&c| c == 0).next().unwrap_or_default();
    let segments = statistics(adapter.luid, STATS_ADAPTER, 0)?[0] as u32;
    Some(Gpu {
        luid: adapter.luid,
        name: String::from_utf16_lossy(name),
        vram_total: sizes[0],
        segments,
    })
}

fn adapter_info<T>(handle: u32, kind: u32, out: &mut T) -> Option<()> {
    let mut query = AdapterQuery { handle, kind, data: (out as *mut T).cast(), size: size_of::<T>() as u32 };
    // SAFETY: `data` points at `size` writable bytes for the length of the call.
    (unsafe { D3DKMTQueryAdapterInfo(&mut query) } == 0).then_some(())
}

fn statistics(luid: Luid, kind: u32, item: u32) -> Option<[u64; 97]> {
    let mut s = Statistics { kind, luid, process: null_mut(), result: [0; 97], item: item as u64 };
    // SAFETY: `s` has the size and layout of D3DKMT_QUERYSTATISTICS, checked above.
    (unsafe { D3DKMTQueryStatistics(&mut s) } == 0).then_some(s.result)
}

/// Windows' "GPU Engine" counters, read without the PDH library and its several megabytes.
pub struct EngineCounters {
    query: *mut c_void,
    block: Vec<u64>,
}

impl EngineCounters {
    pub fn open() -> Option<Self> {
        let mut counters = EngineCounters { query: null_mut(), block: Vec::new() };
        let size = size_of::<CounterId>() as u32;
        let mut id = CounterId {
            set: GPU_ENGINE_SET, status: 0, size, counter: RUNNING_TIME, instance: ANY, index: 0, reserved: 0,
            name: [b'*' as u16, 0, 0, 0],
        };
        // SAFETY: both pointers are valid and `size` covers the identifier and its name.
        unsafe {
            if PerfOpenQueryHandle(null(), &mut counters.query) != 0 {
                return None;
            }
            (PerfAddCounters(counters.query, &mut id, size) == 0 && id.status == 0).then_some(counters)
        }
    }

    pub fn read(&mut self) -> Option<Reading> {
        const NOT_ENOUGH_MEMORY: u32 = 8;
        loop {
            let size = self.block.len() * 8;
            let mut needed = 0;
            // SAFETY: the pointer and size describe the same buffer.
            let status =
                unsafe { PerfQueryCounterData(self.query, self.block.as_mut_ptr().cast(), size as u32, &mut needed) };
            if status == NOT_ENOUGH_MEMORY && needed as usize > size {
                // An eighth to spare, because processes come and go between calls.
                self.block = vec![0; (needed + needed / 8).div_ceil(8) as usize];
                continue;
            }
            if status != 0 {
                return None;
            }
            // SAFETY: u64s may be viewed as bytes, and `needed` never exceeds the buffer here.
            let bytes = unsafe { std::slice::from_raw_parts(self.block.as_ptr().cast(), size.min(needed as usize)) };
            return engines::decode(bytes);
        }
    }
}

impl Drop for EngineCounters {
    fn drop(&mut self) {
        if !self.query.is_null() {
            // SAFETY: opened by this struct and closed once.
            unsafe { PerfCloseQueryHandle(self.query) };
        }
    }
}

#[repr(C)]
pub struct PollFd {
    pub socket: u64,
    events: i16,
    pub ready: i16,
}

impl PollFd {
    pub fn readable(socket: u64) -> Self {
        const POLLRDNORM: i16 = 0x100;
        PollFd { socket, events: POLLRDNORM, ready: 0 }
    }
}

/// Sleeps until a socket needs attention or the time is up; -1 waits for ever.
pub fn poll(fds: &mut [PollFd], timeout_ms: i32) -> std::io::Result<()> {
    // SAFETY: pointer and length describe the same slice.
    if unsafe { WSAPoll(fds.as_mut_ptr(), fds.len() as u32, timeout_ms) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

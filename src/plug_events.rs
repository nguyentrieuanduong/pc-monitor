//! Tells `Plugs` about devices that come and go, through Windows' configuration manager.

use crate::plug::{Change, Label, Plugs};
use std::ffi::{c_void, CStr};
use std::mem::{size_of, transmute};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, reserved: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const i8) -> *mut c_void;
}

type Callback = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *const u8, u32) -> u32;
type Register = unsafe extern "system" fn(*const Filter, *mut c_void, Callback, *mut *mut c_void) -> u32;
type IdListSize = unsafe extern "system" fn(*mut u32, *const u16, u32) -> u32;
type IdList = unsafe extern "system" fn(*const u16, *mut u16, u32, u32) -> u32;
type Locate = unsafe extern "system" fn(*mut u32, *const u16, u32) -> u32;
type Property = unsafe extern "system" fn(u32, u32, *mut u32, *mut c_void, *mut u32, u32) -> u32;

/// CM_NOTIFY_FILTER for device instances
#[repr(C)]
struct Filter {
    size: u32,
    flags: u32,
    kind: u32,
    reserved: u32,
    instance_id: [u16; 200],
}

const _: () = assert!(size_of::<Filter>() == 416);

const SUCCESS: u32 = 0;
const FILTER_ALL_INSTANCES: u32 = 2;
const FILTER_KIND_INSTANCE: u32 = 2;
const ACTION_ENUMERATED: u32 = 7;
const ACTION_REMOVED: u32 = 9;
/// Offset of the instance id in CM_NOTIFY_EVENT_DATA.
const EVENT_ID_AT: usize = 8;

const LIST_BY_ENUMERATOR: u32 = 1;
const LIST_PRESENT: u32 = 0x100;
/// Also finds a device that has just been unplugged.
const LOCATE_PHANTOM: u32 = 1;

const PROPERTY_DESCRIPTION: u32 = 0x01;
const PROPERTY_CLASS: u32 = 0x08;
const PROPERTY_FRIENDLY_NAME: u32 = 0x0D;
const PROPERTY_REMOVAL_POLICY: u32 = 0x20;
const REMOVAL_NOT_EXPECTED: u32 = 1;

pub struct PlugEvents {
    plugs: &'static Mutex<Plugs>,
    locate: Locate,
    property: Property,
}

impl PlugEvents {
    /// Counts from now on until the program ends. None when Windows refuses.
    pub fn watch() -> Option<Self> {
        let library = wide("cfgmgr32.dll");
        const SEARCH_SYSTEM32: u32 = 0x800;
        // SAFETY: the name is NUL-terminated and only System32 is searched.
        let module = unsafe { LoadLibraryExW(library.as_ptr(), null_mut(), SEARCH_SYSTEM32) };
        if module.is_null() {
            return None;
        }
        // SAFETY: the types above follow cfgmgr32.h; the module is never unloaded.
        let (register, id_list_size, id_list, locate, property) = unsafe {
            (
                transmute::<*mut c_void, Register>(function(module, c"CM_Register_Notification")?),
                transmute::<*mut c_void, IdListSize>(function(module, c"CM_Get_Device_ID_List_SizeW")?),
                transmute::<*mut c_void, IdList>(function(module, c"CM_Get_Device_ID_ListW")?),
                transmute::<*mut c_void, Locate>(function(module, c"CM_Locate_DevNodeW")?),
                transmute::<*mut c_void, Property>(function(module, c"CM_Get_DevNode_Registry_PropertyW")?),
            )
        };
        // Leaked on purpose: Windows calls back into it for as long as the program runs.
        let plugs: &'static Mutex<Plugs> = Box::leak(Box::default());
        let filter = Filter {
            size: size_of::<Filter>() as u32, flags: FILTER_ALL_INSTANCES, kind: FILTER_KIND_INSTANCE, reserved: 0,
            instance_id: [0; 200],
        };
        let mut registration = null_mut();
        // SAFETY: the context is a `&'static Mutex<Plugs>`, which is what `on_event` expects.
        let status = unsafe { register(&filter, (&raw const *plugs).cast_mut().cast(), on_event, &mut registration) };
        if status != SUCCESS {
            return None;
        }
        // Listed after registering, so nothing that is plugged in meanwhile is missed.
        for enumerator in ["USB4", "PCI"] {
            for id in present_ids(id_list_size, id_list, enumerator) {
                lock(plugs).change(&id, Change::Arrived, now_ms());
            }
        }
        Some(PlugEvents { plugs, locate, property })
    }

    pub fn report(&self) -> Vec<crate::plug::DeviceState> {
        // Not looked up under the lock, because that would hold up Windows' event thread.
        let unlabelled = lock(self.plugs).unlabelled();
        for id in unlabelled {
            if let Some(label) = self.label(&id) {
                lock(self.plugs).set_label(&id, label);
            }
        }
        lock(self.plugs).report(now_ms())
    }

    /// None when Windows does not know the device yet, so that it is asked again later.
    fn label(&self, id: &str) -> Option<Label> {
        let mut device = 0;
        // SAFETY: the id is NUL-terminated.
        if unsafe { (self.locate)(&mut device, wide(id).as_ptr(), LOCATE_PHANTOM) } != SUCCESS {
            return None;
        }
        if id.starts_with("PCI") {
            let class = self.text(device, PROPERTY_CLASS)?;
            let is_built_in = self.property::<2>(device, PROPERTY_REMOVAL_POLICY)
                .is_some_and(|p| p.first() == Some(&(REMOVAL_NOT_EXPECTED as u16)));
            if class != "Display" || is_built_in {
                return Some(Label::Hidden);
            }
        }
        let name = self.text(device, PROPERTY_FRIENDLY_NAME).or_else(|| self.text(device, PROPERTY_DESCRIPTION))?;
        Some(Label::Shown(name))
    }

    fn text(&self, device: u32, property: u32) -> Option<String> {
        Some(until_nul(&self.property::<256>(device, property)?))
    }

    fn property<const WORDS: usize>(&self, device: u32, property: u32) -> Option<Vec<u16>> {
        let mut value = [0u16; WORDS];
        let mut size = size_of::<[u16; WORDS]>() as u32;
        // SAFETY: the buffer is writable and `size` is its length in bytes.
        let status =
            unsafe { (self.property)(device, property, null_mut(), value.as_mut_ptr().cast(), &mut size, 0) };
        (status == SUCCESS).then(|| value[..WORDS.min(size as usize / 2)].to_vec())
    }
}

/// Called by Windows on a thread of its own.
unsafe extern "system" fn on_event(_: *mut c_void, context: *mut c_void, action: u32, data: *const u8, size: u32) -> u32 {
    let change = match action {
        ACTION_ENUMERATED => Change::Arrived,
        ACTION_REMOVED => Change::Removed,
        _ => return SUCCESS,
    };
    // SAFETY: Windows passes `size` readable bytes, and `context` is the pointer given to `register`.
    let (event, plugs) = unsafe { (std::slice::from_raw_parts(data, size as usize), &*context.cast::<Mutex<Plugs>>()) };
    lock(plugs).change(&event_id(event), change, now_ms());
    SUCCESS
}

fn event_id(event: &[u8]) -> String {
    let id = event.get(EVENT_ID_AT..).unwrap_or_default();
    until_nul(&id.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
}

fn present_ids(id_list_size: IdListSize, id_list: IdList, enumerator: &str) -> Vec<String> {
    let filter = wide(enumerator);
    let flags = LIST_BY_ENUMERATOR | LIST_PRESENT;
    let mut length = 0;
    // SAFETY: the filter is NUL-terminated.
    if unsafe { id_list_size(&mut length, filter.as_ptr(), flags) } != SUCCESS {
        return Vec::new();
    }
    let mut ids = vec![0u16; length as usize];
    // SAFETY: the buffer holds `length` characters.
    if unsafe { id_list(filter.as_ptr(), ids.as_mut_ptr(), length, flags) } != SUCCESS {
        return Vec::new();
    }
    ids.split(|&c| c == 0).filter(|id| !id.is_empty()).map(String::from_utf16_lossy).collect()
}

/// SAFETY: `module` must be a loaded library.
unsafe fn function(module: *mut c_void, name: &CStr) -> Option<*mut c_void> {
    let found = unsafe { GetProcAddress(module, name.as_ptr().cast()) };
    (found != null::<c_void>().cast_mut()).then_some(found)
}

/// The program aborts on panic, so a poisoned lock cannot be seen.
fn lock(plugs: &Mutex<Plugs>) -> MutexGuard<'_, Plugs> {
    plugs.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn until_nul(text: &[u16]) -> String {
    String::from_utf16_lossy(text.split(|&c| c == 0).next().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: &str) -> Vec<u8> {
        let header = [2u32, 0].into_iter().flat_map(u32::to_le_bytes);
        header.chain(wide(id).into_iter().flat_map(u16::to_le_bytes)).collect()
    }

    fn send(plugs: &'static Mutex<Plugs>, action: u32, event: &[u8]) {
        let context = (&raw const *plugs).cast_mut().cast();
        // SAFETY: the same kind of pointers Windows passes.
        assert_eq!(unsafe { on_event(null_mut(), context, action, event.as_ptr(), event.len() as u32) }, SUCCESS);
    }

    #[test]
    fn windows_events_are_counted() {
        const STARTED: u32 = 8;
        let plugs: &'static Mutex<Plugs> = Box::leak(Box::default());
        let id = r"USB4\VID_174C&PID_2461\6&C6DA351&0&2";
        for action in [ACTION_ENUMERATED, STARTED, ACTION_REMOVED, ACTION_ENUMERATED, ACTION_REMOVED] {
            send(plugs, action, &event(id));
        }
        lock(plugs).set_label(id, Label::Shown("Adapter".into()));
        let report = lock(plugs).report(now_ms());
        assert_eq!((report[0].recent_drops, report[0].connected), (2, false));
    }

    #[test]
    fn damaged_events_are_ignored() {
        let plugs: &'static Mutex<Plugs> = Box::leak(Box::default());
        let good = event(r"USB4\VID_174C&PID_2461\6&C6DA351&0&2");
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..20_000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let mut bad = good.clone();
            let at = (seed >> 8) as usize % bad.len();
            bad[at] = seed as u8;
            bad.truncate((seed >> 32) as usize % (good.len() + 1));
            send(plugs, ACTION_ENUMERATED + (seed >> 60) as u32 % 3, &bad);
        }
        assert_eq!(event_id(&[]), "");
    }

    #[test]
    fn this_pc_can_be_watched_and_its_built_in_gpu_has_no_row() {
        let events = PlugEvents::watch().expect("Windows accepts the registration");
        for device in events.report() {
            assert!(device.connected && device.recent_drops == 0 && !device.name.is_empty(), "{device:?}");
            assert_ne!(device.name, "AMD Radeon Graphics");
        }
        assert!(lock(events.plugs).unlabelled().is_empty());
    }
}

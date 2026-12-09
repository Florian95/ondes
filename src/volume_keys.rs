//! The keyboard's volume keys on the speakers: while the group on screen
//! plays, volume up, volume down and mute go to it instead of the Mac.
//! macOS hands them out as system-defined events, which a tap on the
//! session's events can take before the system does; it asks for the
//! Accessibility permission.

use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use objc2_app_kit::{NSEvent, NSEventModifierFlags};
use objc2_core_foundation::{CFMachPort, CFRunLoop, kCFRunLoopCommonModes};
use objc2_core_graphics::{
    CGEvent, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy,
    CGEventType, CGPreflightPostEventAccess, CGRequestPostEventAccess,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Up,
    Down,
    Mute,
}

/// A key pressed, and whether Option and Shift were held, for a finer
/// step, as macOS does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Press {
    pub key: Key,
    pub fine: bool,
}

/// Where the keys stand, for the settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    /// macOS has not allowed Ondes to take them yet.
    Waiting,
    Working,
}

/// The volume after a press: two points a press, one with Option and
/// Shift.
pub fn next_volume(volume: u8, press: Press) -> u8 {
    let step = if press.fine { 1 } else { 2 };
    match press.key {
        Key::Up => volume.saturating_add(step).min(100),
        Key::Down => volume.saturating_sub(step),
        Key::Mute => volume,
    }
}

/// The key a system-defined event's `data1` carries, and whether it
/// went down; none for the other keys (brightness, play, …).
fn decode(data1: isize) -> Option<(Key, bool)> {
    let code = (data1 >> 16) & 0xFFFF;
    let state = (data1 >> 8) & 0xFF;
    let key = match code {
        0 => Key::Up,
        1 => Key::Down,
        7 => Key::Mute,
        _ => return None,
    };
    Some((key, state == 0x0A))
}

/// The media keys' events among the system-defined ones.
const MEDIA_KEYS: i16 = 8;
const SYSTEM_DEFINED: u32 = 14;

struct Shared {
    /// Whether the keys go to the speakers now: switched on, and the
    /// group on screen plays.
    take: AtomicBool,
    /// Whether the tap should run at all.
    wanted: AtomicBool,
    status: AtomicU8,
    presses: Mutex<Vec<Press>>,
    /// The tap, to switch it on again when macOS turns it off.
    port: AtomicPtr<CFMachPort>,
    wake: egui::Context,
}

pub struct VolumeKeys {
    shared: Arc<Shared>,
}

impl VolumeKeys {
    /// Starts the tap on a thread of its own, so a busy window never
    /// keeps a key waiting. Until macOS allows it, it asks once and
    /// tries again every two seconds.
    pub fn start(wake: egui::Context) -> Self {
        let shared = Arc::new(Shared {
            take: AtomicBool::new(false),
            wanted: AtomicBool::new(true),
            status: AtomicU8::new(Status::Waiting as u8),
            presses: Mutex::new(Vec::new()),
            port: AtomicPtr::new(null_mut()),
            wake,
        });
        let thread = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("touches-volume".into())
            .spawn(move || run(&thread))
            .ok();
        Self { shared }
    }

    /// Says whether the keys go to the speakers from now on.
    pub fn take(&self, take: bool) {
        self.shared.take.store(take, Ordering::Relaxed);
    }

    /// The presses since the last frame.
    pub fn presses(&self) -> Vec<Press> {
        self.shared
            .presses
            .lock()
            .map(|mut p| std::mem::take(&mut *p))
            .unwrap_or_default()
    }

    pub fn status(&self) -> Status {
        if self.shared.status.load(Ordering::Relaxed) == Status::Working as u8 {
            Status::Working
        } else {
            Status::Waiting
        }
    }
}

impl Drop for VolumeKeys {
    /// Switched off: the tap goes, and the keys are the Mac's again.
    fn drop(&mut self) {
        self.shared.take.store(false, Ordering::Relaxed);
        self.shared.wanted.store(false, Ordering::Relaxed);
        let port = self.shared.port.load(Ordering::Acquire);
        if let Some(port) = unsafe { port.as_ref() } {
            port.invalidate();
        }
    }
}

fn run(shared: &Arc<Shared>) {
    let mut asked = false;
    let port = loop {
        if !shared.wanted.load(Ordering::Relaxed) {
            return;
        }
        let info = Arc::as_ptr(shared).cast_mut().cast::<c_void>();
        // SAFETY: the callback matches the type, and `info` points to
        // the shared state this thread keeps alive while the tap runs.
        let port = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                1 << SYSTEM_DEFINED,
                Some(on_event),
                info,
            )
        };
        if let Some(port) = port {
            break port;
        }
        if !asked && !CGPreflightPostEventAccess() {
            log::info!("touches de volume : autorisation Accessibilité demandée");
            CGRequestPostEventAccess();
            asked = true;
        }
        std::thread::sleep(Duration::from_secs(2));
    };
    log::info!("touches de volume : prises");
    // Switched off while macOS was asked: give the keys back at once.
    if !shared.wanted.load(Ordering::Relaxed) {
        port.invalidate();
        return;
    }
    let raw: &CFMachPort = &port;
    shared
        .port
        .store((raw as *const CFMachPort).cast_mut(), Ordering::Release);
    shared
        .status
        .store(Status::Working as u8, Ordering::Relaxed);
    shared.wake.request_repaint();
    let Some(source) = CFMachPort::new_run_loop_source(None, Some(&port), 0) else {
        return;
    };
    let Some(run_loop) = CFRunLoop::current() else {
        return;
    };
    // SAFETY: a constant CoreFoundation exports.
    let modes = unsafe { kCFRunLoopCommonModes };
    run_loop.add_source(Some(&source), modes);
    CGEvent::tap_enable(&port, true);
    // Runs until the port is invalidated, when the keys are switched off.
    CFRunLoop::run();
    shared.port.store(null_mut(), Ordering::Release);
    log::info!("touches de volume : rendues au Mac");
}

/// Takes a volume key while the group on screen plays; leaves every
/// other event, and every key while it does not, to macOS.
unsafe extern "C-unwind" fn on_event(
    _proxy: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    info: *mut c_void,
) -> *mut CGEvent {
    let pass = event.as_ptr();
    // SAFETY: `info` is the shared state, alive while the tap runs.
    let Some(shared) = (unsafe { info.cast::<Shared>().as_ref() }) else {
        return pass;
    };
    // macOS turns a slow tap off: turn it on again.
    if kind == CGEventType::TapDisabledByTimeout || kind == CGEventType::TapDisabledByUserInput {
        let port = shared.port.load(Ordering::Acquire);
        if let Some(port) = unsafe { port.as_ref() } {
            CGEvent::tap_enable(port, true);
        }
        return pass;
    }
    if kind.0 != SYSTEM_DEFINED || !shared.take.load(Ordering::Relaxed) {
        return pass;
    }
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: the event is valid for the callback's length.
        let Some(ns) = NSEvent::eventWithCGEvent(unsafe { event.as_ref() }) else {
            return pass;
        };
        if ns.subtype().0 != MEDIA_KEYS {
            return pass;
        }
        let Some((key, down)) = decode(ns.data1()) else {
            return pass;
        };
        if down {
            let flags = ns.modifierFlags();
            let fine = flags.contains(NSEventModifierFlags::Option | NSEventModifierFlags::Shift);
            if let Ok(mut presses) = shared.presses.lock() {
                presses.push(Press { key, fine });
            }
            shared.wake.request_repaint();
        }
        // Down and up both stay here: macOS sees neither.
        null_mut()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_volume_keys_are_read_from_the_event() {
        // Volume up pressed, then released; a repeat while held.
        assert_eq!(decode(0x0000_0A00), Some((Key::Up, true)));
        assert_eq!(decode(0x0000_0B00), Some((Key::Up, false)));
        assert_eq!(decode(0x0001_0A01), Some((Key::Down, true)));
        assert_eq!(decode(0x0007_0A00), Some((Key::Mute, true)));
        // Play, brightness: not ours.
        assert_eq!(decode(0x0010_0A00), None);
        assert_eq!(decode(0x0002_0A00), None);
    }

    #[test]
    fn a_press_moves_the_volume_within_its_range() {
        let up = Press {
            key: Key::Up,
            fine: false,
        };
        let down = Press {
            key: Key::Down,
            fine: false,
        };
        let fine_up = Press {
            key: Key::Up,
            fine: true,
        };
        assert_eq!(next_volume(20, up), 22);
        assert_eq!(next_volume(20, fine_up), 21);
        assert_eq!(next_volume(99, up), 100);
        assert_eq!(next_volume(1, down), 0);
        assert_eq!(next_volume(0, down), 0);
    }
}

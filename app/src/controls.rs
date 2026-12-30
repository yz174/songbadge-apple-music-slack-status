use std::ptr::{self, NonNull};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use logic::gesture::{Action, GESTURES, Gesture, Kind, Signal};
use logic::model::{Event, Hud};
use logic::tour::is_real;
use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectHasProperty, AudioObjectIsPropertySettable, AudioObjectPropertyAddress,
    AudioObjectSetPropertyData, kAudioDevicePropertyMute, kAudioHardwarePropertyDefaultInputDevice,
    kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal,
    kAudioObjectPropertyScopeInput, kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject,
};
use objc2_core_graphics::{CGDisplayIsBuiltin, CGError, CGEvent, CGEventFlags, CGEventTapLocation, CGGetActiveDisplayList};

use crate::hud::BRIGHTNESS;
use crate::touch::{Tick, library, sym, teaching, tick, trusted};

/// The main volume the volume keys move. No constant for it in the crate.
const VOLUME: u32 = u32::from_be_bytes(*b"vmvc");
const TAB_KEY: u16 = 48;
const DIM: f32 = 1.0 / 64.0;

/// Its own thread, so slow CoreAudio calls never hold up a touch frame.
pub fn start() -> Sender<Signal> {
    let (signals, inbox) = mpsc::channel();
    let _ = thread::Builder::new().name("controls".into()).spawn(move || work(inbox));
    signals
}

fn work(inbox: Receiver<Signal>) {
    let mut run = Run::default();
    let mut next = None;
    while let Some(mut signal) = next.take().or_else(|| inbox.recv().ok()) {
        // Moves pile up while CoreAudio is slow.
        while let Kind::Moved(amount) = signal.kind {
            match inbox.try_recv() {
                Ok(Signal { gesture, kind: Kind::Moved(more) }) if gesture == signal.gesture => signal.kind = Kind::Moved(amount + more),
                Ok(other) => {
                    next = Some(other);
                    break;
                }
                Err(_) => break,
            }
        }
        run.handle(signal);
    }
}

#[derive(Default)]
struct Run {
    level: Option<f32>,
    target: u32,
    muted: bool,
    sum: f32,
    sent: i32,
    /// Without Accessibility macOS drops the keys that switch tabs, so the same slide skips a song.
    songs: bool,
    ticks: i32,
}

impl Run {
    fn handle(&mut self, signal @ Signal { gesture, kind }: Signal) {
        let Some(g) = GESTURES.get(gesture) else { return };
        if teaching() {
            crate::on_main(move |app| app.tour.signal(signal));
            if !is_real(g.action) && kind != Kind::Ended {
                if matches!(kind, Kind::Began | Kind::Fired) {
                    tick(Tick::Firm);
                }
                return;
            }
        }
        match kind {
            Kind::Began => {
                self.begin(g);
                tick(Tick::Firm);
            }
            Kind::Moved(amount) => self.moved(g, amount),
            Kind::Ended if g.action == Action::Scrub => crate::post(Event::ScrubDone),
            Kind::Ended => {}
            Kind::Fired => {
                fire(g.action);
                tick(Tick::Firm);
            }
        }
    }

    fn begin(&mut self, g: &Gesture) {
        *self = Run::default();
        match g.action {
            Action::Volume => {
                if let Some(dev) = device(kAudioHardwarePropertyDefaultOutputDevice) {
                    self.target = dev;
                    self.level = volume(dev);
                    self.muted = get::<u32>(dev, mute(kAudioObjectPropertyScopeOutput)).is_some_and(|m| m != 0);
                }
                if self.level.is_none() {
                    show("speaker.slash.fill", None, "Volume not available");
                }
            }
            Action::Brightness => {
                if let Some(display) = built_in() {
                    self.target = display;
                    self.level = brightness(display);
                }
                // A shut lid takes the built-in display off the list.
                if self.level.is_none() {
                    show(BRIGHTNESS, None, "Brightness not available");
                }
            }
            Action::Tab => self.songs = !trusted(),
            _ => {}
        }
        self.ticks = (self.level.unwrap_or(0.0) / g.tick).round() as i32;
    }

    fn moved(&mut self, g: &Gesture, amount: f32) {
        let value = match g.action {
            Action::Volume => {
                let Some(level) = self.level else { return };
                let level = (level + amount).clamp(0.0, 1.0);
                set(self.target, address(VOLUME, kAudioObjectPropertyScopeOutput), level);
                if amount > 0.0 && self.muted && set(self.target, mute(kAudioObjectPropertyScopeOutput), 0u32) {
                    self.muted = false;
                }
                self.level = Some(level);
                show(speaker(level, self.muted), Some(level), "Volume");
                level
            }
            Action::Brightness => {
                let Some(level) = self.level else { return };
                let level = (level + amount).clamp(DIM, 1.0);
                set_brightness(self.target, level);
                self.level = Some(level);
                show(BRIGHTNESS, Some(level), "Brightness");
                level
            }
            Action::Tab if self.songs => {
                self.sum += amount;
                if self.sent == 0 && self.sum.abs() >= 1.0 {
                    let next = self.sum > 0.0;
                    self.sent = if next { 1 } else { -1 };
                    crate::post(if next { Event::Next } else { Event::Previous });
                    show(if next { "forward.fill" } else { "backward.fill" }, None, if next { "Next song" } else { "Previous song" });
                }
                self.sent as f32
            }
            Action::Tab => {
                self.sum += amount;
                let want = self.sum.round() as i32;
                while self.sent != want {
                    let back = want < self.sent;
                    switch_tab(back);
                    self.sent += if back { -1 } else { 1 };
                }
                self.sum
            }
            Action::Scrub => {
                crate::post(Event::ScrubBy(amount.into()));
                self.sum += amount;
                self.sum
            }
            Action::PlayPause | Action::MicMute => return,
        };
        let ticks = (value / g.tick).round() as i32;
        if ticks != self.ticks {
            self.ticks = ticks;
            tick(Tick::Light);
        }
    }
}

fn fire(action: Action) {
    match action {
        Action::PlayPause => {
            crate::post(Event::PlayPause);
            show("playpause.fill", None, "Play or pause");
        }
        Action::MicMute => match toggle_mic() {
            Some(true) => show("mic.slash.fill", None, "Microphone muted"),
            Some(false) => show("mic.fill", None, "Microphone on"),
            None => show("mic.fill", None, "Mic can't be muted"),
        },
        _ => {}
    }
}

fn show(icon: &'static str, level: Option<f32>, text: &str) {
    let hud = Hud { icon, level, text: text.into() };
    crate::on_main(move |app| app.hud.show(&hud));
}

fn speaker(level: f32, muted: bool) -> &'static str {
    match level {
        _ if muted || level <= 0.0 => "speaker.slash.fill",
        l if l < 1.0 / 3.0 => "speaker.wave.1.fill",
        l if l < 2.0 / 3.0 => "speaker.wave.2.fill",
        _ => "speaker.wave.3.fill",
    }
}

fn address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain }
}

fn mute(scope: u32) -> AudioObjectPropertyAddress {
    address(kAudioDevicePropertyMute, scope)
}

fn get<T: Default>(object: u32, addr: AudioObjectPropertyAddress) -> Option<T> {
    let mut value = T::default();
    let mut size = size_of::<T>() as u32;
    // SAFETY: the buffer is a T and `size` says so.
    let status = unsafe {
        AudioObjectGetPropertyData(object, NonNull::from(&addr), 0, ptr::null(), NonNull::from(&mut size), NonNull::from(&mut value).cast())
    };
    (status == 0 && size == size_of::<T>() as u32).then_some(value)
}

fn set<T>(object: u32, addr: AudioObjectPropertyAddress, value: T) -> bool {
    // SAFETY: the data is a T and its size is given.
    let status = unsafe {
        AudioObjectSetPropertyData(object, NonNull::from(&addr), 0, ptr::null(), size_of::<T>() as u32, NonNull::from(&value).cast())
    };
    status == 0
}

fn settable(object: u32, addr: AudioObjectPropertyAddress) -> bool {
    let mut yes = 0;
    // SAFETY: both pointers are to locals that outlive the calls.
    unsafe {
        AudioObjectHasProperty(object, NonNull::from(&addr))
            && AudioObjectIsPropertySettable(object, NonNull::from(&addr), NonNull::from(&mut yes)) == 0
            && yes != 0
    }
}

fn device(selector: u32) -> Option<u32> {
    get::<u32>(kAudioObjectSystemObject as u32, address(selector, kAudioObjectPropertyScopeGlobal)).filter(|&id| id != 0)
}

fn volume(dev: u32) -> Option<f32> {
    let addr = address(VOLUME, kAudioObjectPropertyScopeOutput);
    if settable(dev, addr) { get(dev, addr) } else { None }
}

/// Muted or not, as the device reports after the change. None: it has no mute to set.
fn toggle_mic() -> Option<bool> {
    let addr = mute(kAudioObjectPropertyScopeInput);
    let dev = device(kAudioHardwarePropertyDefaultInputDevice).filter(|&dev| settable(dev, addr))?;
    let was = get::<u32>(dev, addr)? != 0;
    set(dev, addr, u32::from(!was));
    get::<u32>(dev, addr).map(|m| m != 0)
}

type GetBrightness = unsafe extern "C" fn(u32, *mut f32) -> i32;
type SetBrightness = unsafe extern "C" fn(u32, f32) -> i32;

fn display_services() -> Option<(GetBrightness, SetBrightness)> {
    static DS: OnceLock<Option<(GetBrightness, SetBrightness)>> = OnceLock::new();
    *DS.get_or_init(|| unsafe {
        let lib = library(c"/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices")?;
        Some((sym(lib, c"DisplayServicesGetBrightness")?, sym(lib, c"DisplayServicesSetBrightness")?))
    })
}

fn built_in() -> Option<u32> {
    let mut ids = [0u32; 16];
    let mut n = 0u32;
    // SAFETY: the buffer holds `max` ids.
    let status = unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut n) };
    if status != CGError::Success {
        return None;
    }
    ids.get(..n as usize)?.iter().copied().find(|&id| CGDisplayIsBuiltin(id))
}

fn brightness(display: u32) -> Option<f32> {
    let (get, _) = display_services()?;
    let mut level = 0.0;
    (unsafe { get(display, &mut level) } == 0).then_some(level)
}

fn set_brightness(display: u32, level: f32) {
    if let Some((_, set)) = display_services() {
        unsafe { set(display, level) };
    }
}

/// Session level, past the HID state `since_key` reads, so our own keys never count as typing.
fn switch_tab(back: bool) {
    let flags = if back { CGEventFlags::MaskControl | CGEventFlags::MaskShift } else { CGEventFlags::MaskControl };
    for down in [true, false] {
        if let Some(key) = CGEvent::new_keyboard_event(None, TAB_KEY, down) {
            CGEvent::set_flags(Some(&key), flags);
            CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&key));
        }
    }
}

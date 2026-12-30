use std::ffi::{CStr, c_char, c_void};
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering::*};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, MutexGuard, Once, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchTime};
use logic::gesture::{Finger, Frame, GESTURES, Mm, Recogniser, Rows, Scroll, Signal, Verdict};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFMachPort, CFNotificationCenter, CFNotificationName, CFNotificationSuspensionBehavior, CFRetained,
    CFRunLoop, CFString, kCFRunLoopCommonModes,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventMask, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement,
    CGEventTapProxy, CGEventType, CGMomentumScrollPhase, CGScrollPhase,
};
use objc2_foundation::{NSPoint, NSString, NSUserDefaults};

use crate::shield::ShieldState;

/// GUESS: community layout, 96 bytes, not Apple's. The first frames are checked: state 0 to 7 and
/// positions within -0.1 to 1.1. If not, gestures switch off and the menu says so.
#[repr(C)]
struct MTTouch {
    _frame: i32,
    _timestamp: f64,
    id: i32,
    state: i32, // 3 and 4: touching
    _finger: i32,
    _hand: i32,
    position: [f32; 2], // 0 to 1, times the surface size
    _velocity: [f32; 2],
    _total: f32,
    _pressure: i32,
    _angle: f32,
    major: f32,
    _minor: f32,
    _absolute: [f32; 4],
    _unknown: [i32; 2],
    _density: f32,
}
const _: () = assert!(size_of::<MTTouch>() == 96);

type Callback = extern "C" fn(*mut c_void, *const MTTouch, i32, f64, i32) -> i32;

/// MultitouchSupport is private, so every symbol comes from dlsym and a missing one is no crash.
struct Mt {
    create_list: unsafe extern "C" fn() -> *mut CFArray,
    register: unsafe extern "C" fn(*mut c_void, Callback),
    start: unsafe extern "C" fn(*mut c_void, i32) -> i32,
    dimensions: unsafe extern "C" fn(*mut c_void, *mut i32, *mut i32) -> i32,
    unregister: unsafe extern "C" fn(*mut c_void, Callback),
    stop: unsafe extern "C" fn(*mut c_void) -> i32,
    device_id: Option<unsafe extern "C" fn(*mut c_void, *mut u64) -> i32>,
    actuator: Option<unsafe extern "C" fn(u64) -> *mut c_void>,
    open: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
    actuate: Option<unsafe extern "C" fn(*mut c_void, i32, u32, f32, f32) -> i32>,
}

pub(crate) fn library(path: &CStr) -> Option<NonNull<c_void>> {
    NonNull::new(unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW) })
}

/// # Safety
/// `T` must be the function pointer type of the symbol.
pub(crate) unsafe fn sym<T>(lib: NonNull<c_void>, name: &CStr) -> Option<T> {
    let p = unsafe { libc::dlsym(lib.as_ptr(), name.as_ptr()) };
    (!p.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
}

fn mt() -> Option<&'static Mt> {
    static MT: OnceLock<Option<Mt>> = OnceLock::new();
    MT.get_or_init(|| unsafe {
        let lib = library(c"/System/Library/PrivateFrameworks/MultitouchSupport.framework/MultitouchSupport")?;
        Some(Mt {
            create_list: sym(lib, c"MTDeviceCreateList")?,
            register: sym(lib, c"MTRegisterContactFrameCallback")?,
            start: sym(lib, c"MTDeviceStart")?,
            dimensions: sym(lib, c"MTDeviceGetSensorSurfaceDimensions")?,
            unregister: sym(lib, c"MTUnregisterContactFrameCallback")?,
            stop: sym(lib, c"MTDeviceStop")?,
            device_id: sym(lib, c"MTDeviceGetDeviceID"),
            actuator: sym(lib, c"MTActuatorCreateFromDeviceID"),
            open: sym(lib, c"MTActuatorOpen"),
            actuate: sym(lib, c"MTActuatorActuate"),
        })
    })
    .as_ref()
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    safe fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: &CFDictionary) -> u8;
    static kAXTrustedCheckOptionPrompt: Option<&'static CFString>;
}

/// macOS allows the event tap and the ctrl-tab of the tab gesture only to a trusted app.
pub fn trusted() -> bool {
    AXIsProcessTrusted() != 0
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IONotificationPortCreate(main: u32) -> *mut c_void;
    fn IONotificationPortSetDispatchQueue(port: *mut c_void, queue: &DispatchQueue);
    fn IOServiceMatching(class: *const c_char) -> *mut c_void;
    fn IOServiceAddMatchingNotification(
        port: *mut c_void,
        kind: *const c_char,
        matching: *mut c_void,
        found: extern "C" fn(*mut c_void, u32),
        context: *mut c_void,
        list: *mut u32,
    ) -> i32;
    fn IOIteratorNext(list: u32) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
}

#[derive(Clone, Copy)]
struct Pad {
    device: usize,
    size: Mm,
    actuator: usize,
}

struct Live {
    rec: Recogniser,
    pads: Vec<Pad>,
    /// The pad whose fingers are down.
    owner: Option<usize>,
    /// These fingers made a gesture.
    made: bool,
}

static LIVE: Mutex<Option<Live>> = Mutex::new(None);
static SIGNALS: OnceLock<Sender<Signal>> = OnceLock::new();
static SHIELD: Mutex<ShieldState> = Mutex::new(ShieldState::Down);
static TAP: AtomicPtr<CFMachPort> = AtomicPtr::new(ptr::null_mut());
static TAP_ON: Mutex<bool> = Mutex::new(false);
static DEVICES: AtomicPtr<CFArray> = AtomicPtr::new(ptr::null_mut());
/// Open for the life of the app, one per trackpad id.
static ACTUATORS: Mutex<Vec<(u64, usize)>> = Mutex::new(Vec::new());
/// Of the pad that made the last gesture.
static ACTUATOR: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static CHECKED: AtomicU32 = AtomicU32::new(0);
static BROKEN: AtomicBool = AtomicBool::new(false);
static PRINT: AtomicBool = AtomicBool::new(false);
/// The only rows that are on while the tour is open, whatever the menu says.
static TEACHING: Mutex<Option<Rows>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

// HID state only, so the ctrl-tab this app posts does not count as typing.
fn since_key() -> f64 {
    CGEventSource::seconds_since_last_event_type(CGEventSourceStateID::HIDSystemState, CGEventType::KeyDown)
}

pub fn start(signals: Sender<Signal>) {
    SIGNALS.set(signals).ok();
    watch_accessibility();
    watch_trackpads();
    restart();
}

pub fn restart() {
    sync_permission();
    if let Some(mt) = mt().filter(|_| !BROKEN.load(Relaxed)) {
        restart_devices(mt);
    }
}

pub fn working() -> bool {
    !BROKEN.load(Relaxed) && !DEVICES.load(Acquire).is_null()
}

fn watch_trackpads() {
    // SAFETY: the port, both lists and the main queue live as long as the app, and `add` takes over `matching`.
    unsafe {
        let port = IONotificationPortCreate(0);
        if port.is_null() {
            return;
        }
        IONotificationPortSetDispatchQueue(port, DispatchQueue::main());
        for kind in [c"IOServiceFirstMatch", c"IOServiceTerminate"] {
            let matching = IOServiceMatching(c"AppleMultitouchDevice".as_ptr());
            let mut list = 0;
            if IOServiceAddMatchingNotification(port, kind.as_ptr(), matching, on_trackpad, ptr::null_mut(), &mut list) == 0 {
                empty(list);
            }
        }
    }
}

/// IOKit sends the next notification only once the list of the last one is empty.
fn empty(list: u32) {
    // SAFETY: IOKit gave us the list, and every object in it is ours to release.
    unsafe {
        while let object @ 1.. = IOIteratorNext(list) {
            IOObjectRelease(object);
        }
    }
}

extern "C" fn on_trackpad(_: *mut c_void, list: u32) {
    empty(list);
    // A new trackpad needs a moment before it reports.
    if let Ok(later) = DispatchTime::try_from(Duration::from_secs(1)) {
        DispatchQueue::main().after(later, restart).ok();
    }
}

fn sync_permission() {
    let mut on = lock(&TAP_ON);
    if !trusted() {
        if let Some(old) = unsafe { TAP.swap(ptr::null_mut(), AcqRel).as_ref() } {
            CGEvent::tap_enable(old, false);
        }
        *on = false;
    } else if TAP.load(Acquire).is_null() {
        make_tap(PRINT.load(Relaxed));
    }
}

fn devices(list: &CFArray) -> impl Iterator<Item = *mut c_void> + '_ {
    (0..list.count()).map(|i| unsafe { list.value_at_index(i) }.cast_mut()).filter(|d| !d.is_null())
}

fn restart_devices(mt: &Mt) {
    if let Some(old) = NonNull::new(DEVICES.swap(ptr::null_mut(), AcqRel)) {
        // Dropping the list releases the devices, once they no longer call us.
        let old = unsafe { CFRetained::from_raw(old) };
        for dev in devices(&old) {
            unsafe {
                (mt.unregister)(dev, on_frame);
                (mt.stop)(dev);
            }
        }
    }
    let ended = lock(&LIVE).take().and_then(|live| live.rec.end());
    send(ended);
    sync_tap(false);
    sync_shield(ShieldState::Down);
    crate::on_main(|app| app.tour.fingers(&[]));
    let Some(list) = NonNull::new(unsafe { (mt.create_list)() }) else { return };
    let list = unsafe { CFRetained::from_raw(list) };
    let pads: Vec<Pad> = devices(&list)
        .filter_map(|dev| {
            let (mut w, mut h) = (0, 0);
            let ok = unsafe { (mt.dimensions)(dev, &mut w, &mut h) } == 0 && w > 0 && h > 0;
            let size = Mm { x: w as f32 / 100.0, y: h as f32 / 100.0 };
            ok.then(|| Pad { device: dev as usize, size, actuator: actuator(mt, dev).unwrap_or(0) })
        })
        .collect();
    if pads.is_empty() {
        return;
    }
    *lock(&LIVE) = Some(Live { rec: Recogniser::new(live_rows()), pads: pads.clone(), owner: None, made: false });
    for pad in &pads {
        unsafe {
            (mt.register)(pad.device as *mut c_void, on_frame);
            (mt.start)(pad.device as *mut c_void, 0);
        }
    }
    DEVICES.store(CFRetained::into_raw(list).as_ptr(), Release);
}

fn actuator(mt: &Mt, dev: *mut c_void) -> Option<usize> {
    let mut id = 0u64;
    if unsafe { mt.device_id?(dev, &mut id) } != 0 {
        return None;
    }
    let mut known = lock(&ACTUATORS);
    if let Some(&(_, open)) = known.iter().find(|(known, _)| *known == id) {
        return Some(open);
    }
    let new = unsafe { mt.actuator?(id) };
    if new.is_null() || unsafe { mt.open?(new) } != 0 {
        return None;
    }
    known.push((id, new as usize));
    Some(new as usize)
}

/// Patterns from community code: 3 is the weak click, 6 the strong one.
#[derive(Clone, Copy)]
pub enum Tick {
    Light = 3,
    Firm = 6,
}

pub fn tick(kind: Tick) {
    let actuator = ACTUATOR.load(Acquire);
    if let Some(actuate) = mt().and_then(|mt| mt.actuate)
        && !actuator.is_null()
    {
        unsafe { actuate(actuator, kind as i32, 0, 1.0, 2.0) };
    }
}

/// Our own thread with its own run loop, so a busy main thread never delays anybody's scrolling.
fn make_tap(print: bool) {
    let (made, wait) = mpsc::channel();
    let spawned = thread::Builder::new().name("tap".into()).spawn(move || {
        let mask: CGEventMask = [CGEventType::ScrollWheel, CGEventType::RightMouseDown, CGEventType::RightMouseUp]
            .iter()
            .fold(0, |mask, kind| mask | 1 << kind.0);
        let options = if print { CGEventTapOptions::ListenOnly } else { CGEventTapOptions::Default };
        let port = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                options,
                mask,
                Some(on_event),
                ptr::null_mut(),
            )
        };
        let Some(port) = port else { return };
        let source = CFMachPort::new_run_loop_source(None, Some(&*port), 0);
        let (Some(source), Some(here)) = (source, CFRunLoop::current()) else { return };
        here.add_source(Some(&*source), unsafe { kCFRunLoopCommonModes });
        CGEvent::tap_enable(&port, print);
        TAP.store(CFRetained::into_raw(port).as_ptr(), Release);
        let _ = made.send(());
        CFRunLoop::run();
    });
    if spawned.is_ok() {
        let _ = wait.recv();
    }
}

fn sync_tap(want: bool) {
    let Some(port) = (unsafe { TAP.load(Acquire).as_ref() }) else { return };
    let mut on = lock(&TAP_ON);
    if *on != want {
        CGEvent::tap_enable(port, want);
        *on = want;
    }
}

/// After a gesture the glide and the click still come. After anything else they belong to the page.
fn shield_state(held: bool, made: bool, touching: bool) -> ShieldState {
    match (held, made) {
        (true, _) => ShieldState::Up,
        (false, true) if touching => ShieldState::Up,
        (false, true) => ShieldState::Linger,
        (false, false) => ShieldState::Down,
    }
}

fn sync_shield(next: ShieldState) {
    let mut last = lock(&SHIELD);
    if *last != next {
        *last = next;
        crate::on_main(move |app| app.shield.set(next));
    }
}

fn layout_ok(raw: &[MTTouch]) -> bool {
    const CHECK: u32 = 64;
    if BROKEN.load(Relaxed) {
        return false;
    }
    if CHECKED.load(Relaxed) >= CHECK {
        return true;
    }
    let sane = raw.iter().all(|t| (0..=7).contains(&t.state) && t.position.iter().all(|p| (-0.1..=1.1).contains(p)));
    if !sane {
        BROKEN.store(true, Relaxed);
        sync_tap(false);
        sync_shield(ShieldState::Down);
        crate::on_main(|app| app.tour.close());
        return false;
    }
    CHECKED.fetch_add(raw.len() as u32, Relaxed);
    true
}

/// Runs on the framework's thread.
extern "C" fn on_frame(dev: *mut c_void, touches: *const MTTouch, n: i32, _t: f64, _frame: i32) -> i32 {
    let raw: &[MTTouch] = if touches.is_null() || n <= 0 { &[] } else { unsafe { std::slice::from_raw_parts(touches, n as usize) } };
    if !layout_ok(raw) {
        return 0;
    }
    let dev = dev as usize;
    let mut fingers = [Finger { id: 0, at: Mm { x: 0.0, y: 0.0 }, size: 0.0 }; 16];
    let t = now();
    let mut guard = lock(&LIVE);
    let Some(live) = guard.as_mut() else { return 0 };
    if live.owner.is_some_and(|owner| owner != dev) {
        return 0;
    }
    let Some(&Pad { size: pad, actuator, .. }) = live.pads.iter().find(|p| p.device == dev) else { return 0 };
    let mut count = 0;
    for touch in raw.iter().filter(|c| c.state == 3 || c.state == 4).take(fingers.len()) {
        let at = Mm { x: touch.position[0] * pad.x, y: touch.position[1] * pad.y };
        fingers[count] = Finger { id: touch.id, at, size: touch.major };
        count += 1;
    }
    let fingers = &fingers[..count];
    let lifted = count == 0 && live.owner.is_some();
    live.made &= live.owner.is_some() || count == 0;
    live.owner = (count > 0).then_some(dev);
    let signal = live.rec.frame(&Frame { t, pad, fingers }, since_key);
    live.made |= signal.is_some();
    let (want, shield) = (live.rec.wants_events(t), shield_state(live.rec.holds_scroll(), live.made, count > 0));
    drop(guard);
    if PRINT.load(Relaxed) {
        print_frame(t, fingers, signal);
        return 0;
    }
    sync_shield(if TAP.load(Acquire).is_null() { shield } else { ShieldState::Down });
    sync_tap(want);
    if signal.is_some() {
        ACTUATOR.store(actuator as *mut c_void, Release);
    }
    send(signal);
    if (count > 0 || lifted) && teaching() {
        let at: Vec<NSPoint> = fingers.iter().map(|f| NSPoint::new(f64::from(f.at.x / pad.x), f64::from(f.at.y / pad.y))).collect();
        crate::on_main(move |app| app.tour.fingers(&at));
    }
    0
}

fn send(signal: Option<Signal>) {
    if let (Some(signals), Some(signal)) = (SIGNALS.get(), signal) {
        signals.send(signal).ok();
    }
}

unsafe extern "C-unwind" fn on_event(_: CGEventTapProxy, kind: CGEventType, e: NonNull<CGEvent>, _: *mut c_void) -> *mut CGEvent {
    let event = unsafe { e.as_ref() };
    let t = now();
    let scroll = (kind == CGEventType::ScrollWheel).then(|| scroll_kind(event));
    let (verdict, want) = {
        let mut guard = lock(&LIVE);
        let Some(live) = guard.as_mut() else { return e.as_ptr() };
        let verdict = match (scroll, kind) {
            (Some(s), _) => Some(live.rec.scroll(s)),
            (None, CGEventType::RightMouseDown) => Some(live.rec.right_button(true, t)),
            (None, CGEventType::RightMouseUp) => Some(live.rec.right_button(false, t)),
            _ => None,
        };
        (verdict, live.rec.wants_events(t))
    };
    if PRINT.load(Relaxed) {
        match verdict {
            Some(v) => print_event(t, scroll, kind, v),
            None => sync_tap_after_timeout(true),
        }
        return e.as_ptr();
    }
    let Some(verdict) = verdict else {
        sync_tap_after_timeout(want);
        return e.as_ptr();
    };
    sync_tap(want);
    let phase = match verdict {
        Verdict::Pass => return e.as_ptr(),
        Verdict::Drop => return ptr::null_mut(),
        Verdict::PassAsEnded => CGScrollPhase::Ended,
        Verdict::PassAsCancelled => CGScrollPhase::Cancelled,
        Verdict::PassAsBegan => CGScrollPhase::Began,
    };
    let event = Some(event);
    CGEvent::set_integer_value_field(event, CGEventField::ScrollWheelEventScrollPhase, phase.0.into());
    for field in [
        CGEventField::ScrollWheelEventDeltaAxis1,
        CGEventField::ScrollWheelEventDeltaAxis2,
        CGEventField::ScrollWheelEventPointDeltaAxis1,
        CGEventField::ScrollWheelEventPointDeltaAxis2,
    ] {
        CGEvent::set_integer_value_field(event, field, 0);
    }
    for field in [CGEventField::ScrollWheelEventFixedPtDeltaAxis1, CGEventField::ScrollWheelEventFixedPtDeltaAxis2] {
        CGEvent::set_double_value_field(event, field, 0.0);
    }
    e.as_ptr()
}

/// macOS switched the tap off because it was slow or disabled by input.
fn sync_tap_after_timeout(want: bool) {
    *lock(&TAP_ON) = false;
    sync_tap(want);
}

fn scroll_kind(event: &CGEvent) -> Scroll {
    let field = |f| CGEvent::integer_value_field(Some(event), f);
    let momentum = field(CGEventField::ScrollWheelEventMomentumPhase);
    if momentum != i64::from(CGMomentumScrollPhase::None.0) {
        return Scroll::Momentum { last: momentum == i64::from(CGMomentumScrollPhase::End.0) };
    }
    match CGScrollPhase(field(CGEventField::ScrollWheelEventScrollPhase) as u32) {
        CGScrollPhase::MayBegin => Scroll::MayBegin,
        CGScrollPhase::Began => Scroll::Began,
        CGScrollPhase::Changed => Scroll::Changed,
        CGScrollPhase::Ended => Scroll::Ended,
        CGScrollPhase::Cancelled => Scroll::Cancelled,
        _ => Scroll::Wheel,
    }
}

fn watch_accessibility() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(center) = CFNotificationCenter::distributed_center() else { return };
        let name = CFString::from_static_str("com.apple.accessibility.api");
        unsafe {
            center.add_observer(
                ptr::null(),
                Some(on_accessibility),
                Some(&name),
                ptr::null(),
                CFNotificationSuspensionBehavior::DeliverImmediately,
            );
        }
    });
}

unsafe extern "C-unwind" fn on_accessibility(
    _: *mut CFNotificationCenter,
    _: *mut c_void,
    _: *const CFNotificationName,
    _: *const c_void,
    _: *const CFDictionary,
) {
    // The new setting lands a moment after the notification.
    let _ = thread::Builder::new().name("accessibility".into()).spawn(|| {
        thread::sleep(Duration::from_secs(1));
        sync_permission();
    });
}

pub fn ask_permission() {
    let Some(key) = (unsafe { kAXTrustedCheckOptionPrompt }) else { return };
    let options = CFDictionary::from_slices(&[key], &[CFBoolean::new(true)]);
    unsafe { AXIsProcessTrustedWithOptions(options.as_opaque()) };
}

fn row_key(i: usize) -> objc2::rc::Retained<NSString> {
    NSString::from_str(&format!("gesture.{}", GESTURES[i].key))
}

pub fn rows() -> Rows {
    let defaults = NSUserDefaults::standardUserDefaults();
    (0..GESTURES.len()).fold(Rows::ALL, |rows, i| {
        let key = row_key(i);
        rows.with(i, defaults.objectForKey(&key).is_none() || defaults.boolForKey(&key))
    })
}

pub fn set_rows(rows: Rows) {
    let defaults = NSUserDefaults::standardUserDefaults();
    for i in 0..GESTURES.len() {
        defaults.setBool_forKey(rows.has(i), &row_key(i));
    }
    let rows = live_rows();
    if let Some(live) = lock(&LIVE).as_mut() {
        live.rec.set_on(rows);
    }
}

/// Until `stop_teaching`. None turns every gesture off.
pub fn teach(row: Option<usize>) {
    set_teaching(Some(row.map_or(Rows(0), |i| Rows(0).with(i, true))));
}

pub fn stop_teaching() {
    set_teaching(None);
}

fn set_teaching(only: Option<Rows>) {
    *lock(&TEACHING) = only;
    let rows = live_rows();
    let ended = lock(&LIVE).as_mut().and_then(|live| live.rec.switch(rows));
    send(ended);
}

pub fn teaching() -> bool {
    lock(&TEACHING).is_some()
}

fn live_rows() -> Rows {
    let only = *lock(&TEACHING);
    only.unwrap_or_else(rows)
}

pub fn print_touches() -> ! {
    PRINT.store(true, Relaxed);
    let (signals, _unused) = mpsc::channel();
    start(signals);
    if !working() {
        eprintln!("No trackpad found, or its touch data does not look right.");
        std::process::exit(1);
    }
    let pads = lock(&LIVE).as_ref().map(|live| live.pads.clone()).unwrap_or_default();
    for Pad { size, .. } in pads {
        println!("Trackpad {:.1} x {:.1} mm", size.x, size.y);
    }
    if !trusted() {
        println!("Accessibility is off, so only touches are shown.");
    }
    loop {
        thread::park();
    }
}

fn print_frame(t: f64, fingers: &[Finger], signal: Option<Signal>) {
    if fingers.is_empty() && signal.is_none() {
        return;
    }
    let mut line = format!("{t:9.3}");
    for f in fingers {
        line += &format!("  #{} {:5.1} {:5.1} size {:4.1}", f.id, f.at.x, f.at.y, f.size);
    }
    if let Some(s) = signal {
        line += &format!("  -> {} {:?}", GESTURES.get(s.gesture).map_or("?", |g| g.key), s.kind);
    }
    println!("{line}");
}

fn print_event(t: f64, scroll: Option<Scroll>, kind: CGEventType, verdict: Verdict) {
    let what = match scroll {
        Some(s) => format!("scroll {s:?}"),
        None if kind == CGEventType::RightMouseDown => "right button down".into(),
        None => "right button up".into(),
    };
    println!("{t:9.3}  {what} -> {verdict:?}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shield_stays_only_after_a_gesture() {
        assert!(shield_state(true, false, true) == ShieldState::Up, "two fingers on an edge");
        assert!(shield_state(false, false, false) == ShieldState::Down, "a right-click tap at an edge reaches the page");
        assert!(shield_state(false, true, true) == ShieldState::Up, "one finger lifts a moment later");
        assert!(shield_state(false, true, false) == ShieldState::Linger, "the glide and the click are still to come");
    }
}

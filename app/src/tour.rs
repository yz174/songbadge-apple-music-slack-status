use std::{
    cell::Cell,
    ptr::{self, NonNull},
    time::Duration,
};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime};
use logic::{
    gesture::{GESTURES, Gesture, Motion, Signal, Zone},
    tour::{Tour, is_real, lesson},
};
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained, runtime::AnyObject, sel};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityAnnouncementKey, NSAccessibilityAnnouncementRequestedNotification, NSAccessibilityGroupRole,
    NSAccessibilityPostNotificationWithUserInfo, NSAccessibilityPriorityKey, NSAccessibilityPriorityLevel, NSAppearance,
    NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSApplication, NSBackingStoreType, NSButton, NSColor, NSEvent,
    NSFloatingWindowLevel, NSFontWeightBold, NSFontWeightRegular, NSFontWeightSemibold, NSImage, NSImageSymbolConfiguration, NSImageView,
    NSScreen, NSTextAlignment, NSTextField, NSView, NSWindow, NSWindowCollectionBehavior, NSWindowDidBecomeKeyNotification,
    NSWindowStyleMask, NSWindowTitleVisibility, NSWindowWillCloseNotification,
};
use objc2_core_foundation::CGAffineTransform;
use objc2_core_graphics::CGPath;
use objc2_foundation::{
    NSArray, NSDictionary, NSNotification, NSNotificationCenter, NSNumber, NSPoint, NSRect, NSString, NSUserDefaults, ns_string,
};
use objc2_quartz_core::{
    CABasicAnimation, CAKeyframeAnimation, CALayer, CAMediaTiming, CAPropertyAnimation, CAShapeLayer, CATransaction, kCAAnimationPaced,
};

use crate::{
    touch,
    ui::{Control, Flipped, Look, css_ease, ease, font, gradient, host, label, place, rect, rgb, screen_at, white},
};

const W: f64 = 520.0;
const H: f64 = 560.0;
const PAD_W: f64 = 400.0;
const PAD_H: f64 = 250.0;
const PAD_TOP: f64 = 84.0;
const FINGER: f64 = 26.0;
const CHECK_SHOWN_FOR: Duration = Duration::from_millis(1400);
const ALL_DONE: &str = "Right-click the music note in your menu bar to connect Slack, turn gestures on or off, or take this tour again.";

pub struct TourWindow {
    window: Retained<NSWindow>,
    progress: Retained<NSView>,
    steps: [Retained<CALayer>; GESTURES.len()],
    pad: Retained<NSView>,
    zones: [Retained<CALayer>; 2],
    pair: Retained<CALayer>,
    ghosts: [Retained<CALayer>; 2],
    ring: Retained<CAShapeLayer>,
    touches: [Retained<CALayer>; 10],
    check: Retained<NSImageView>,
    title: Retained<NSTextField>,
    how: Retained<NSTextField>,
    note: Retained<NSTextField>,
    skip: Retained<Control>,
    done: Retained<NSButton>,
    tour: Cell<Tour>,
    touching: Cell<bool>,
}

impl TourWindow {
    pub fn new(mtm: MainThreadMarker) -> TourWindow {
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::FullSizeContentView;
        let frame = rect(0.0, 0.0, W, H);
        // SAFETY: it is not released when closed, so the Retained stays valid.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, style, NSBackingStoreType::Buffered, false)
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(ns_string!("Gesture tour"));
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitlebarAppearsTransparent(true);
        window.setAppearance(NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref());
        window.setLevel(NSFloatingWindowLevel);
        window.setMovableByWindowBackground(true);
        // Most gestures are off while this is open, so it must never be open and out of sight.
        window.setCanHide(false);
        window.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary);
        window.setAutorecalculatesKeyViewLoop(true);

        let root = Flipped::view(mtm, frame);
        root.setWantsLayer(true);
        let (glow, layer) = host(mtm, frame);
        let plain = gradient([20, 18, 25], [46, 44, 52]);
        plain.setFrame(frame);
        layer.addSublayer(&plain);

        let (progress, layer) = host(mtm, rect(0.0, 52.0, W, 8.0));
        let steps = std::array::from_fn(|_| {
            let step = CALayer::new();
            step.setCornerRadius(4.0);
            layer.addSublayer(&step);
            step
        });
        progress.setAccessibilityElement(true);
        progress.setAccessibilityRole(Some(unsafe { NSAccessibilityGroupRole }));

        let (pad, layer) = host(mtm, rect((W - PAD_W) / 2.0, PAD_TOP, PAD_W, PAD_H));
        layer.setCornerRadius(18.0);
        layer.setBackgroundColor(Some(&rgb([255, 255, 255], 0.06)));
        layer.setBorderWidth(1.0);
        layer.setBorderColor(Some(&rgb([255, 255, 255], 0.14)));
        let zones = std::array::from_fn(|_| {
            let zone = CALayer::new();
            zone.setBackgroundColor(Some(&rgb([255, 255, 255], 0.1)));
            layer.addSublayer(&zone);
            zone
        });
        let disc = |side: f64, alpha: f64| {
            let disc = CALayer::new();
            disc.setBounds(rect(0.0, 0.0, side, side));
            disc.setCornerRadius(side / 2.0);
            disc.setBackgroundColor(Some(&rgb([255, 255, 255], alpha)));
            disc
        };
        let pair = CALayer::new();
        let ghosts = std::array::from_fn(|_| {
            let ghost = disc(FINGER, 0.3);
            ghost.setBorderWidth(1.5);
            ghost.setBorderColor(Some(&rgb([255, 255, 255], 0.7)));
            pair.addSublayer(&ghost);
            ghost
        });
        let ring = CAShapeLayer::new();
        let circle = unsafe { CGPath::with_ellipse_in_rect(rect(-30.0, -30.0, 60.0, 60.0), ptr::null()) };
        ring.setPath(Some(&circle));
        ring.setFillColor(None);
        ring.setStrokeColor(Some(&rgb([255, 255, 255], 0.9)));
        ring.setLineWidth(3.0);
        ring.setContentsScale(NSScreen::mainScreen(mtm).map_or(2.0, |s| s.backingScaleFactor()));
        pair.addSublayer(&ring);
        layer.addSublayer(&pair);
        let touches = std::array::from_fn(|_| {
            let dot = disc(FINGER - 4.0, 0.95);
            dot.setHidden(true);
            layer.addSublayer(&dot);
            dot
        });

        let over = rect((W - 80.0) / 2.0, PAD_TOP + (PAD_H - 80.0) / 2.0, 80.0, 80.0);
        let check = NSImageView::initWithFrame(NSImageView::alloc(mtm), over);
        let size = NSImageSymbolConfiguration::configurationWithPointSize_weight(56.0, unsafe { NSFontWeightSemibold });
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(ns_string!("checkmark.circle.fill"), None)
            .and_then(|i| i.imageWithSymbolConfiguration(&size));
        check.setImage(image.as_deref());
        check.setContentTintColor(Some(&NSColor::systemGreenColor()));

        let title = label(mtm, &font(24.0, unsafe { NSFontWeightBold }), 1.0);
        title.setAlignment(NSTextAlignment::Center);
        let how = NSTextField::wrappingLabelWithString(ns_string!(""), mtm);
        how.setFont(Some(&font(15.0, unsafe { NSFontWeightRegular })));
        how.setTextColor(Some(&white(0.76)));
        how.setAlignment(NSTextAlignment::Center);
        how.setSelectable(false);
        how.setMaximumNumberOfLines(2);
        let note = label(mtm, &font(12.0, unsafe { NSFontWeightRegular }), 0.6);
        note.setAlignment(NSTextAlignment::Center);
        note.setStringValue(ns_string!("Just practice. Nothing changes yet."));
        place(&note, 40.0, 452.0, W - 80.0, 16.0);
        let skip = Control::new(mtm, Look::Link, "Skip this one", |_| crate::on_main(|app| app.tour.next()));
        skip.setFrame(rect((W - 200.0) / 2.0, 496.0, 200.0, 28.0));
        let me: &AnyObject = &window;
        // SAFETY: performClose: is an NSWindow action, and the window outlives its button.
        let done = unsafe { NSButton::buttonWithTitle_target_action(ns_string!("Done"), Some(me), Some(sel!(performClose:)), mtm) };
        done.setKeyEquivalent(ns_string!("\r"));
        done.setFrame(rect((W - 120.0) / 2.0, 312.0, 120.0, 32.0));

        let views: [&NSView; 9] = [&glow, &progress, &pad, &check, &title, &how, &note, &skip, &done];
        for view in views {
            root.addSubview(view);
        }
        window.setContentView(Some(&root));

        // The red button closes the window without us, so this is the one place every way out passes.
        let closed = RcBlock::new(|_: NonNull<NSNotification>| {
            touch::stop_teaching();
            mark_seen();
        });
        let center = NSNotificationCenter::defaultCenter();
        let closing = unsafe { NSWindowWillCloseNotification };
        // SAFETY: without a queue the block runs where the window posts, which is the main thread.
        let _ = unsafe { center.addObserverForName_object_queue_usingBlock(Some(closing), Some(me), None, &closed) };
        // The panel sees only the clicks outside this app.
        let front = RcBlock::new(|_: NonNull<NSNotification>| crate::on_main(|app| app.panel.close()));
        let became_key = unsafe { NSWindowDidBecomeKeyNotification };
        // SAFETY: as above.
        let _ = unsafe { center.addObserverForName_object_queue_usingBlock(Some(became_key), Some(me), None, &front) };

        TourWindow {
            window,
            progress,
            steps,
            pad,
            zones,
            pair,
            ghosts,
            ring,
            touches,
            check,
            title,
            how,
            note,
            skip,
            done,
            tour: Cell::new(Tour::START),
            touching: Cell::new(false),
        }
    }

    pub fn open(&self) {
        let mtm = self.window.mtm();
        // An accessory app does not come forward on its own.
        NSApplication::sharedApplication(mtm).activate();
        if self.window.isVisible() && self.tour.get() != Tour::Finished {
            return self.window.makeKeyAndOrderFront(None);
        }
        let pointer = NSEvent::mouseLocation();
        if let Some(room) = screen_at(mtm, pointer).map(|s| s.visibleFrame()) {
            let (x, y) = (room.origin.x + (room.size.width - W) / 2.0, room.origin.y + (room.size.height - H) / 2.0);
            self.window.setFrame_display(rect(x, y, W, H), false);
        }
        self.window.makeKeyAndOrderFront(None);
        self.fingers(&[]);
        self.go(Tour::START);
    }

    pub fn close(&self) {
        if self.window.isVisible() {
            self.window.close();
        }
    }

    pub fn signal(&self, s: Signal) {
        if !self.window.isVisible() {
            return;
        }
        let mut tour = self.tour.get();
        if tour.signal(s) {
            self.go(tour);
        } else {
            self.tour.set(tour);
        }
    }

    pub fn fingers(&self, fractions: &[NSPoint]) {
        if !self.window.isVisible() {
            return;
        }
        self.touching.set(!fractions.is_empty());
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        for (i, dot) in self.touches.iter().enumerate() {
            if let Some(p) = fractions.get(i) {
                dot.setPosition(NSPoint::new(p.x * PAD_W, p.y * PAD_H));
            }
            dot.setHidden(i >= fractions.len());
        }
        self.show_ghosts();
        CATransaction::commit();
    }

    fn next(&self) {
        if !self.window.isVisible() {
            return;
        }
        let mut tour = self.tour.get();
        tour.next();
        self.go(tour);
    }

    fn go(&self, tour: Tour) {
        self.tour.set(tour);
        touch::teach(tour.gesture());
        if tour == Tour::Finished {
            mark_seen();
        }
        self.render();
        if let Tour::Made { .. } = tour
            && let Ok(later) = DispatchTime::try_from(CHECK_SHOWN_FOR)
        {
            let next = move || {
                crate::on_main(move |app| {
                    if app.tour.tour.get() == tour {
                        app.tour.next();
                    }
                })
            };
            DispatchQueue::main().after(later, next).ok();
        }
    }

    fn render(&self) {
        let tour = self.tour.get();
        let step = tour.gesture();
        let made = matches!(tour, Tour::Made { .. });
        let (title, line) = match step.map(|i| lesson(i, touch::trusted())) {
            Some(l) => (l.title, if made { l.made } else { l.how }),
            None => ("That's all seven", ALL_DONE),
        };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let current = step.unwrap_or(GESTURES.len());
        let wide = |i: usize| if i == current { 22.0 } else { 8.0 };
        let mut x = (W - (0..GESTURES.len()).map(|i| wide(i) + 8.0).sum::<f64>() + 8.0) / 2.0;
        for (i, dot) in self.steps.iter().enumerate() {
            dot.setFrame(rect(x, 0.0, wide(i), 8.0));
            dot.setBackgroundColor(Some(&rgb([255, 255, 255], if i > current { 0.25 } else { 1.0 })));
            x += wide(i) + 8.0;
        }
        if let Some(i) = step {
            self.show_gesture(&GESTURES[i]);
        }
        self.show_ghosts();
        CATransaction::commit();
        let spoken = match step {
            Some(i) => format!("Step {} of {}", i + 1, GESTURES.len()),
            None => "All seven done".into(),
        };
        self.progress.setAccessibilityLabel(Some(&NSString::from_str(&spoken)));

        self.title.setStringValue(&NSString::from_str(title));
        self.how.setStringValue(&NSString::from_str(line));
        let top = if step.is_some() { PAD_TOP + PAD_H + 28.0 } else { 200.0 };
        place(&self.title, 40.0, top, W - 80.0, 30.0);
        self.how.setFrame(rect(40.0, top + 38.0, W - 80.0, 44.0));
        self.pad.setHidden(step.is_none());
        self.check.setHidden(!made);
        self.note.setHidden(!step.is_some_and(|i| !is_real(GESTURES[i].action)));
        self.skip.setHidden(step.is_none());
        self.done.setHidden(step.is_some());
        announce(self.window.mtm(), &format!("{title}. {line}"));
    }

    fn show_ghosts(&self) {
        let made = matches!(self.tour.get(), Tour::Made { .. });
        self.pair.setHidden(made || self.touching.get());
    }

    fn show_gesture(&self, g: &Gesture) {
        for (zone, frame) in self.zones.iter().zip(highlight(g.zone)) {
            zone.setFrame(frame);
            zone.setCornerRadius(if g.zone == Zone::Middle { frame.size.width / 2.0 } else { 18.0 });
        }
        let [a, b] = ghosts(g.zone);
        let mid = NSPoint::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
        self.pair.setPosition(mid);
        for (ghost, at) in self.ghosts.iter().zip([a, b]) {
            ghost.setPosition(NSPoint::new(at.x - mid.x, at.y - mid.y));
        }
        self.pair.removeAllAnimations();
        self.ring.removeAllAnimations();
        self.ring.setHidden(g.motion != Motion::Hold);
        if ease(1.0) <= 0.0 {
            return;
        }
        match g.motion {
            Motion::Slide => {
                let side = matches!(g.zone, Zone::Left | Zone::Right);
                let (key, at, reach) = if side { ("position.y", mid.y, PAD_H / 4.0) } else { ("position.x", mid.x, PAD_W / 4.0) };
                let slide = basic(key, at - reach, at + reach);
                slide.setAutoreverses(true);
                slide.setTimingFunction(Some(&css_ease()));
                repeat(&self.pair, &slide, 1.2);
            }
            Motion::Tap => {
                let press = CAKeyframeAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
                let values = NSArray::from_retained_slice(&[0.0, 1.0, 1.0, 0.0, 0.0].map(NSNumber::new_f64));
                // SAFETY: a number is an object, and opacity takes numbers.
                unsafe { press.setValues(Some(values.cast_unchecked())) };
                press.setKeyTimes(Some(&NSArray::from_retained_slice(&[0.0, 0.1, 0.3, 0.4, 1.0].map(NSNumber::new_f64))));
                repeat(&self.pair, &press, 1.4);
            }
            Motion::Hold => repeat(&self.ring, &basic("strokeEnd", 0.0, 1.0), 1.2),
            Motion::Circle => {
                let orbit = CAKeyframeAnimation::animationWithKeyPath(Some(ns_string!("position")));
                // An ellipse runs counterclockwise, which is quieter. Upside down it runs clockwise.
                let flip = CGAffineTransform { a: 1.0, b: 0.0, c: 0.0, d: -1.0, tx: 0.0, ty: 2.0 * mid.y };
                let path = unsafe { CGPath::with_ellipse_in_rect(rect(mid.x - 30.0, mid.y - 30.0, 60.0, 60.0), &flip) };
                orbit.setPath(Some(&path));
                orbit.setCalculationMode(unsafe { kCAAnimationPaced });
                repeat(&self.pair, &orbit, 1.6);
            }
        }
    }
}

pub fn seen() -> bool {
    NSUserDefaults::standardUserDefaults().boolForKey(ns_string!("tourSeen"))
}

fn mark_seen() {
    NSUserDefaults::standardUserDefaults().setBool_forKey(true, ns_string!("tourSeen"));
}

fn announce(mtm: MainThreadMarker, text: &str) {
    let app = NSApplication::sharedApplication(mtm);
    let text = NSString::from_str(text);
    let high = NSNumber::new_isize(NSAccessibilityPriorityLevel::High.0);
    let values: [&AnyObject; 2] = [&text, &high];
    // SAFETY: the keys and the notification are AppKit's, and each value has the type its key asks for.
    unsafe {
        let info = NSDictionary::from_slices(&[NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey], &values);
        NSAccessibilityPostNotificationWithUserInfo(&app, NSAccessibilityAnnouncementRequestedNotification, Some(&info));
    }
}

fn basic(key: &str, from: f64, to: f64) -> Retained<CABasicAnimation> {
    let animation = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str(key)));
    let (from, to) = (NSNumber::new_f64(from), NSNumber::new_f64(to));
    // SAFETY: every key path here takes a number.
    unsafe {
        animation.setFromValue(Some(&from));
        animation.setToValue(Some(&to));
    }
    animation
}

fn repeat(layer: &CALayer, animation: &CAPropertyAnimation, seconds: f64) {
    animation.setDuration(seconds);
    animation.setRepeatCount(f32::INFINITY);
    layer.addAnimation_forKey(animation, None);
}

fn highlight(zone: Zone) -> [NSRect; 2] {
    let part = |x: f64, y: f64, w: f64, h: f64| rect(x * PAD_W, y * PAD_H, w * PAD_W, h * PAD_H);
    let none = NSRect::ZERO;
    match zone {
        Zone::Left => [part(0.0, 0.0, 0.22, 1.0), none],
        Zone::Right => [part(0.78, 0.0, 0.22, 1.0), none],
        Zone::Top => [part(0.0, 0.83, 1.0, 0.17), none],
        Zone::Bottom => [part(0.0, 0.0, 1.0, 0.17), none],
        Zone::TopCorners => [part(0.0, 0.8, 0.22, 0.2), part(0.78, 0.8, 0.22, 0.2)],
        Zone::Middle => [rect(PAD_W / 2.0 - 70.0, PAD_H / 2.0 - 70.0, 140.0, 140.0), none],
    }
}

/// On an edge one finger sits on the rim, since the recogniser wants one within 6 mm.
fn ghosts(zone: Zone) -> [NSPoint; 2] {
    let at = |x: f64, y: f64| NSPoint::new(x * PAD_W, y * PAD_H);
    match zone {
        Zone::Left => [at(0.035, 0.5), at(0.15, 0.5)],
        Zone::Right => [at(0.965, 0.5), at(0.85, 0.5)],
        Zone::Top => [at(0.44, 0.948), at(0.56, 0.9)],
        Zone::Bottom => [at(0.44, 0.052), at(0.56, 0.1)],
        Zone::TopCorners => [at(0.045, 0.875), at(0.12, 0.861)],
        Zone::Middle => [at(0.44, 0.5), at(0.56, 0.5)],
    }
}

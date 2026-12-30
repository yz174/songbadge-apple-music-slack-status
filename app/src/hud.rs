use std::{cell::RefCell, ptr::NonNull, time::Instant};

use block2::RcBlock;
use logic::model::Hud;
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSEvent, NSFont, NSFontWeightSemibold, NSImage, NSImageSymbolConfiguration, NSImageView, NSLineBreakMode,
    NSPanel, NSPopUpMenuWindowLevel, NSScreen, NSTextField, NSView, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_graphics::{CGColor, CGDisplayIsBuiltin};
use objc2_foundation::{NSNumber, NSRunLoop, NSRunLoopCommonModes, NSString, NSTimer, ns_string};
use objc2_quartz_core::{CALayer, CATransaction};

use crate::ui::{ease, host, rect, screen_at};

const W: f64 = 200.0;
const H: f64 = 56.0;
const BAR: f64 = 134.0;
const LINE: f64 = 16.0;
const STAY: f64 = 0.9;
/// This one shows on the screen it changes, the others where the pointer is.
pub const BRIGHTNESS: &str = "sun.max.fill";

pub struct HudWindow {
    window: Retained<NSPanel>,
    icon: Retained<NSImageView>,
    label: Retained<NSTextField>,
    bar: Retained<NSView>,
    fill: Retained<CALayer>,
    timer: RefCell<Option<Retained<NSTimer>>>,
}

impl HudWindow {
    pub fn new(mtm: MainThreadMarker) -> HudWindow {
        let frame = rect(0.0, 0.0, W, H);
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let window =
            NSPanel::initWithContentRect_styleMask_backing_defer(NSPanel::alloc(mtm), frame, style, NSBackingStoreType::Buffered, false);
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(true);
        window.setIgnoresMouseEvents(true);
        window.setHidesOnDeactivate(false);
        window.setLevel(NSPopUpMenuWindowLevel);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        unsafe { window.setReleasedWhenClosed(false) };

        let content = NSView::initWithFrame(NSView::alloc(mtm), frame);
        content.setWantsLayer(true);
        if let Some(layer) = content.layer() {
            layer.setBackgroundColor(Some(&CGColor::new_srgb(0.07, 0.063, 0.09, 0.92)));
            layer.setCornerRadius(16.0);
            layer.setMasksToBounds(true);
            layer.setBorderWidth(1.0);
            layer.setBorderColor(Some(&CGColor::new_srgb(1.0, 1.0, 1.0, 0.14)));
        }
        let icon = NSImageView::initWithFrame(NSImageView::alloc(mtm), rect(14.0, 14.0, 28.0, 28.0));
        icon.setContentTintColor(Some(&NSColor::whiteColor()));
        let label = NSTextField::labelWithString(ns_string!(""), mtm);
        label.setFont(Some(&NSFont::systemFontOfSize_weight(13.0, unsafe { NSFontWeightSemibold })));
        label.setTextColor(Some(&NSColor::whiteColor()));
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        let (bar, track) = host(mtm, rect(52.0, 15.0, BAR, 5.0));
        track.setBackgroundColor(Some(&CGColor::new_srgb(1.0, 1.0, 1.0, 0.25)));
        track.setCornerRadius(2.5);
        let fill = CALayer::new();
        fill.setBackgroundColor(Some(&CGColor::new_srgb(1.0, 1.0, 1.0, 1.0)));
        fill.setCornerRadius(2.5);
        track.addSublayer(&fill);
        content.addSubview(&icon);
        content.addSubview(&label);
        content.addSubview(&bar);
        window.setContentView(Some(&content));
        HudWindow { window, icon, label, bar, fill, timer: RefCell::new(None) }
    }

    pub fn show(&self, hud: &Hud) {
        let mtm = self.window.mtm();
        let size = NSImageSymbolConfiguration::configurationWithPointSize_weight(22.0, unsafe { NSFontWeightSemibold });
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(hud.icon), None)
            .and_then(|i| i.imageWithSymbolConfiguration(&size));
        self.icon.setImage(image.as_deref());
        self.label.setStringValue(&NSString::from_str(&hud.text));
        let y = if hud.level.is_some() { 26.0 } else { (H - LINE) / 2.0 };
        self.label.setFrame(rect(50.0, y, BAR + 4.0, LINE));
        self.bar.setHidden(hud.level.is_none());
        if let Some(level) = hud.level {
            CATransaction::begin();
            CATransaction::setDisableActions(true);
            self.fill.setFrame(rect(0.0, 0.0, BAR * f64::from(level.clamp(0.0, 1.0)), 5.0));
            CATransaction::commit();
        }
        if let Some(screen) = screen(hud.icon, mtm) {
            let (whole, room) = (screen.frame(), screen.visibleFrame());
            let x = whole.origin.x + (whole.size.width - W) / 2.0;
            self.window.setFrame_display(rect(x, room.origin.y + room.size.height - H - 12.0, W, H), false);
        }
        self.window.setAlphaValue(1.0);
        self.window.orderFrontRegardless();

        if let Some(old) = self.timer.take() {
            old.invalidate();
        }
        let (window, since, fade) = (self.window.clone(), Instant::now(), ease(0.3));
        let tick = RcBlock::new(move |timer: NonNull<NSTimer>| {
            let t = since.elapsed().as_secs_f64() - STAY;
            if t < 0.0 {
                return;
            }
            let alpha = if fade > 0.0 { 1.0 - t / fade } else { 0.0 };
            if alpha > 0.0 {
                window.setAlphaValue(alpha);
            } else {
                window.orderOut(None);
                unsafe { timer.as_ref() }.invalidate();
            }
        });
        let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(1.0 / 60.0, true, &tick) };
        // Common modes, so it also fades while a menu or the slider tracks the mouse.
        unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
        *self.timer.borrow_mut() = Some(timer);
    }
}

fn screen(icon: &str, mtm: MainThreadMarker) -> Option<Retained<NSScreen>> {
    if icon == BRIGHTNESS
        && let Some(builtin) = NSScreen::screens(mtm).iter().find(|s| display(s).is_some_and(CGDisplayIsBuiltin))
    {
        return Some(builtin);
    }
    screen_at(mtm, NSEvent::mouseLocation())
}

fn display(screen: &NSScreen) -> Option<u32> {
    let number = screen.deviceDescription().objectForKey(ns_string!("NSScreenNumber"))?;
    Some(number.downcast::<NSNumber>().ok()?.as_u32())
}

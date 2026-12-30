use std::{cell::Cell, time::Duration};

use dispatch2::{DispatchQueue, DispatchTime};
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSEvent, NSPanel, NSScreenSaverWindowLevel, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::NSPoint;

use crate::{on_main, ui::rect};

const SIDE: f64 = 60.0;
/// Long enough for the glide after a slide and for the secondary click after a tap.
const LINGER: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShieldState {
    Down,
    Up,
    Linger,
}

/// An invisible window under the pointer. During a gesture it takes the scrolling and the secondary
/// click that the page would get. Unlike the event tap in touch.rs, it needs no permission.
pub struct Shield {
    window: Retained<NSPanel>,
    change: Cell<u32>,
}

impl Shield {
    pub fn new(mtm: MainThreadMarker) -> Shield {
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let window = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            rect(0.0, 0.0, SIDE, SIDE),
            style,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(false);
        // Set explicitly, or macOS passes events through the clear parts.
        window.setIgnoresMouseEvents(false);
        window.setHidesOnDeactivate(false);
        window.setLevel(NSScreenSaverWindowLevel);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        unsafe { window.setReleasedWhenClosed(false) };
        Shield { window, change: Cell::new(0) }
    }

    pub fn set(&self, state: ShieldState) {
        let change = self.change.get().wrapping_add(1);
        self.change.set(change);
        match state {
            ShieldState::Down => self.window.orderOut(None),
            ShieldState::Up => {
                let at = NSEvent::mouseLocation();
                self.window.setFrameOrigin(NSPoint::new(at.x - SIDE / 2.0, at.y - SIDE / 2.0));
                self.window.orderFrontRegardless();
            }
            ShieldState::Linger => {
                let Ok(later) = DispatchTime::try_from(LINGER) else { return self.window.orderOut(None) };
                let down = move || {
                    on_main(move |app| {
                        if app.shield.change.get() == change {
                            app.shield.window.orderOut(None);
                        }
                    })
                };
                DispatchQueue::main().after(later, down).ok();
            }
        }
    }
}

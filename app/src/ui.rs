use std::cell::{Cell, OnceCell, RefCell};

use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, runtime::AnyObject, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityCheckBoxRole, NSAccessibilityRadioButtonRole, NSAccessibilitySwitchSubrole, NSApplication,
    NSAttributedStringNSStringDrawing, NSBezierPath, NSButton, NSColor, NSControl, NSEvent, NSEventType, NSFont, NSFontAttributeName,
    NSFontWeight, NSFontWeightRegular, NSFontWeightSemibold, NSForegroundColorAttributeName, NSGraphicsContext, NSImage,
    NSImageInterpolation, NSKernAttributeName, NSLineBreakMode, NSMutableParagraphStyle, NSParagraphStyleAttributeName, NSResponder,
    NSScreen, NSTextField, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWorkspace,
};
use objc2_core_foundation::{CFRetained, CFType};
use objc2_core_graphics::{CGColor, CGPath};
use objc2_foundation::{
    NSAffineTransform, NSArray, NSAttributedString, NSDictionary, NSNumber, NSObject, NSPoint, NSRect, NSSize, NSString, ns_string,
};
use objc2_quartz_core::{
    CAGradientLayer, CALayer, CAMediaTiming, CAMediaTimingFunction, CATransaction, CATransition, kCAMediaTimingFunctionDefault,
    kCATransitionFade,
};

/// Our own layers have y up, so a shadow that falls down has a negative y offset.
pub const DOWN: f64 = -1.0;

pub fn reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

pub fn ease(seconds: f64) -> f64 {
    if reduce_motion() { 0.0 } else { seconds }
}

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn inside(r: NSRect, p: NSPoint) -> bool {
    p.x >= r.origin.x && p.x <= r.origin.x + r.size.width && p.y >= r.origin.y && p.y <= r.origin.y + r.size.height
}

pub fn screen_at(mtm: MainThreadMarker, point: NSPoint) -> Option<Retained<NSScreen>> {
    NSScreen::screens(mtm).iter().find(|s| inside(s.frame(), point)).or_else(|| NSScreen::mainScreen(mtm))
}

/// A view that shows only our own layer, so AppKit leaves its sublayers alone.
pub fn host(mtm: MainThreadMarker, frame: NSRect) -> (Retained<NSView>, Retained<CALayer>) {
    let layer = CALayer::new();
    let view = NSView::initWithFrame(NSView::alloc(mtm), frame);
    view.setLayer(Some(&layer));
    view.setWantsLayer(true);
    (view, layer)
}

pub fn white(alpha: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, alpha)
}

pub fn hex(byte: u8) -> f64 {
    f64::from(byte) / 255.0
}

pub fn rgb([r, g, b]: [u8; 3], alpha: f64) -> CFRetained<CGColor> {
    CGColor::new_srgb(hex(r), hex(g), hex(b), alpha)
}

pub fn font(size: f64, weight: NSFontWeight) -> Retained<NSFont> {
    NSFont::systemFontOfSize_weight(size, weight)
}

pub fn object(cf: &CFType) -> &AnyObject {
    cf.as_ref()
}

pub fn attributed(text: &NSString, font: &NSFont, color: &NSColor, kern: f64) -> Retained<NSAttributedString> {
    let style = NSMutableParagraphStyle::new();
    style.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    let kern = NSNumber::new_f64(kern);
    let keys = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName, NSKernAttributeName, NSParagraphStyleAttributeName] };
    let values: [&AnyObject; 4] = [font, color, &kern, &style];
    unsafe { NSAttributedString::new_with_attributes(text, &NSDictionary::from_slices(&keys, &values)) }
}

pub fn label(mtm: MainThreadMarker, font: &NSFont, alpha: f64) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(ns_string!(""), mtm);
    field.setFont(Some(font));
    field.setTextColor(Some(&white(alpha)));
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    field
}

/// Labels inset text by 2 pt.
pub fn place(field: &NSTextField, x: f64, top: f64, width: f64, line: f64) {
    let height = field.font().map_or(line, |f| f.ascender() - f.descender() + f.leading());
    field.setFrame(rect(x - 2.0, top + (line - height) / 2.0, width + 4.0, height.ceil()));
}

pub fn css_ease() -> Retained<CAMediaTimingFunction> {
    CAMediaTimingFunction::functionWithName(unsafe { kCAMediaTimingFunctionDefault })
}

pub fn animate(seconds: f64, curve: &CAMediaTimingFunction, change: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(seconds <= 0.0);
    CATransaction::setAnimationDuration(seconds);
    CATransaction::setAnimationTimingFunction(Some(curve));
    change();
    CATransaction::commit();
}

/// For a layer AppKit owns, which has no implicit animations.
fn fade(layer: &CALayer, seconds: f64) {
    if seconds > 0.0 {
        let fade = CATransition::animation();
        fade.setType(unsafe { kCATransitionFade });
        fade.setDuration(seconds);
        fade.setTimingFunction(Some(&css_ease()));
        layer.addAnimation_forKey(&fade, None);
    }
}

/// `blur` is the CSS blur. A CALayer's shadow radius is half of it.
pub fn shadow(layer: &CALayer, opacity: f32, blur: f64, drop: f64) {
    layer.setShadowColor(Some(&rgb([0, 0, 0], 1.0)));
    layer.setShadowOpacity(opacity);
    layer.setShadowRadius(blur / 2.0);
    layer.setShadowOffset(NSSize::new(0.0, drop * DOWN));
}

pub fn rounded(r: NSRect, radius: f64) -> CFRetained<CGPath> {
    unsafe { CGPath::with_rounded_rect(r, radius, radius, std::ptr::null()) }
}

/// The unit square starts at the bottom here, so the first colour is the bottom one.
pub fn gradient(bottom: [u8; 3], top: [u8; 3]) -> Retained<CALayer> {
    let layer = CAGradientLayer::new();
    let (bottom, top) = (rgb(bottom, 1.0), rgb(top, 1.0));
    let colors: [&AnyObject; 2] = [object(&bottom), object(&top)];
    unsafe { layer.setColors(Some(&NSArray::from_slice(&colors))) };
    Retained::into_super(layer)
}

/// A click should not leave a focus ring behind, so only the keyboard moves focus.
pub fn clicking(mtm: MainThreadMarker) -> bool {
    NSApplication::sharedApplication(mtm).currentEvent().is_some_and(|e| e.r#type() == NSEventType::LeftMouseDown)
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    pub struct Flipped;

    impl Flipped {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl Flipped {
    pub fn view(mtm: MainThreadMarker, frame: NSRect) -> Retained<NSView> {
        let this = Self::alloc(mtm).set_ivars(());
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        Retained::into_super(this)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Glyph {
    Previous,
    PlayPause,
    Next,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Round(Glyph),
    Tile { centred: bool },
    Switch,
    Link,
}

pub struct Bits {
    look: Look,
    press: Box<dyn Fn(&Control)>,
    text: RefCell<Retained<NSString>>,
    icon: RefCell<Option<Retained<NSImage>>>,
    pub on: Cell<bool>,
    hover: Cell<bool>,
    switch: OnceCell<[Retained<CALayer>; 2]>,
}

define_class!(
    #[unsafe(super(NSButton, NSControl, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Bits]
    pub struct Control;

    impl Control {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            self.draw();
        }

        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            false
        }

        #[unsafe(method(wantsUpdateLayer))]
        fn wants_update_layer(&self) -> bool {
            false
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            !clicking(self.mtm())
        }

        #[unsafe(method(canBecomeKeyView))]
        fn can_become_key_view(&self) -> bool {
            !self.isHiddenOrHasHiddenAncestor()
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.set_hover(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.set_hover(false);
        }

        #[unsafe(method(drawFocusRingMask))]
        fn draw_focus_ring_mask(&self) {
            self.outline().fill();
        }

        #[unsafe(method(focusRingMaskBounds))]
        fn focus_ring_mask_bounds(&self) -> NSRect {
            self.bounds()
        }

        #[unsafe(method(pressed:))]
        fn pressed(&self, _sender: Option<&AnyObject>) {
            (self.ivars().press)(self);
        }
    }
);

impl Control {
    pub fn new(mtm: MainThreadMarker, look: Look, text: &str, press: impl Fn(&Control) + 'static) -> Retained<Control> {
        let this = Self::alloc(mtm).set_ivars(Bits {
            look,
            press: Box::new(press),
            text: RefCell::new(NSString::from_str(text)),
            icon: RefCell::new(None),
            on: Cell::new(false),
            hover: Cell::new(false),
            switch: OnceCell::new(),
        });
        let this: Retained<Control> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.setBordered(false);
        this.setTitle(ns_string!(""));
        this.setWantsLayer(true);
        let me: &AnyObject = &this;
        unsafe {
            this.setTarget(Some(me));
            this.setAction(Some(sel!(pressed:)));
        }
        let hover =
            NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveAlways | NSTrackingAreaOptions::InVisibleRect;
        let area =
            unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), NSRect::ZERO, hover, Some(me), None) };
        this.addTrackingArea(&area);
        this.setAccessibilityLabel(Some(&NSString::from_str(text)));
        match look {
            Look::Tile { .. } => {
                this.setAccessibilityRole(Some(unsafe { NSAccessibilityRadioButtonRole }));
                if let Some(layer) = this.layer() {
                    layer.setCornerRadius(13.0);
                }
            }
            Look::Switch => {
                this.setAccessibilityRole(Some(unsafe { NSAccessibilityCheckBoxRole }));
                this.setAccessibilitySubrole(Some(unsafe { NSAccessibilitySwitchSubrole }));
                let track = CALayer::new();
                track.setFrame(rect(258.0, 9.0, 44.0, 26.0));
                track.setCornerRadius(13.0);
                let knob = CALayer::new();
                knob.setFrame(rect(3.0, 3.0, 20.0, 20.0));
                knob.setCornerRadius(10.0);
                knob.setBackgroundColor(Some(&rgb([255, 255, 255], 1.0)));
                shadow(&knob, 0.4, 4.0, 1.0);
                track.addSublayer(&knob);
                if let Some(layer) = this.layer() {
                    layer.addSublayer(&track);
                }
                let _ = this.ivars().switch.set([track, knob]);
            }
            Look::Round(_) | Look::Link => {}
        }
        this.set_on(false, 0.0);
        this
    }

    pub fn set_on(&self, on: bool, seconds: f64) {
        let bits = self.ivars();
        bits.on.set(on);
        match bits.look {
            Look::Tile { .. } => self.paint_tile(seconds),
            Look::Switch => {
                if let Some([track, knob]) = bits.switch.get() {
                    animate(seconds, &css_ease(), || {
                        knob.setPosition(NSPoint::new(if on { 31.0 } else { 13.0 }, 13.0));
                        let colour = if on { rgb([0x34, 0xc7, 0x59], 1.0) } else { rgb([255, 255, 255], 0.28) };
                        track.setBackgroundColor(Some(&colour));
                    });
                }
            }
            Look::Round(_) | Look::Link => NSView::setNeedsDisplay(self, true),
        }
        if matches!(bits.look, Look::Tile { .. } | Look::Switch) {
            let value = NSNumber::new_bool(on);
            let value: &AnyObject = &value;
            unsafe { self.setAccessibilityValue(Some(value)) };
        }
    }

    fn set_hover(&self, hover: bool) {
        self.ivars().hover.set(hover);
        match self.ivars().look {
            Look::Tile { .. } => self.paint_tile(ease(0.15)),
            Look::Round(_) => NSView::setNeedsDisplay(self, true),
            Look::Switch | Look::Link => {}
        }
    }

    pub fn set_text(&self, text: &str) {
        let text = NSString::from_str(text);
        self.setAccessibilityLabel(Some(&text));
        *self.ivars().text.borrow_mut() = text;
        NSView::setNeedsDisplay(self, true);
    }

    pub fn set_icon(&self, icon: &Retained<NSImage>) {
        *self.ivars().icon.borrow_mut() = Some(icon.clone());
        NSView::setNeedsDisplay(self, true);
    }

    fn paint_tile(&self, seconds: f64) {
        let Some(layer) = self.layer() else { return };
        let (on, hover) = (self.ivars().on.get(), self.ivars().hover.get());
        fade(&layer, seconds);
        layer.setBackgroundColor(Some(&rgb(
            [255, 255, 255],
            hex(if on {
                0x30
            } else if hover {
                0x24
            } else {
                0x14
            }),
        )));
        layer.setBorderWidth(if on { 1.5 } else { 1.0 });
        layer.setBorderColor(Some(&rgb([255, 255, 255], hex(if on { 0xe0 } else { 0x14 }))));
    }

    fn outline(&self) -> Retained<NSBezierPath> {
        let b = self.bounds();
        match self.ivars().look {
            Look::Round(_) => NSBezierPath::bezierPathWithOvalInRect(b),
            Look::Tile { .. } => NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(b, 13.0, 13.0),
            Look::Switch => NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect(258.0, 9.0, 44.0, 26.0), 13.0, 13.0),
            Look::Link => NSBezierPath::bezierPathWithRect(b),
        }
    }

    fn draw(&self) {
        let bits = self.ivars();
        let b = self.bounds();
        if let Some(context) = NSGraphicsContext::currentContext() {
            context.setImageInterpolation(NSImageInterpolation::High);
        }
        let text = bits.text.borrow();
        let middle = b.size.height / 2.0;
        match bits.look {
            Look::Round(glyph) => {
                if bits.hover.get() {
                    white(0.12).setFill();
                    NSBezierPath::bezierPathWithOvalInRect(b).fill();
                }
                NSColor::whiteColor().setFill();
                glyph_path(glyph, bits.on.get(), b.size.width).fill();
            }
            Look::Tile { centred } => {
                let label = attributed(&text, &font(14.0, unsafe { NSFontWeightSemibold }), &NSColor::whiteColor(), 0.0);
                let size = label.size();
                let x = if centred { (b.size.width - 31.0 - size.width) / 2.0 } else { 12.0 };
                if let Some(icon) = &*bits.icon.borrow() {
                    icon.drawInRect(rect(x, middle - 11.0, 22.0, 22.0));
                }
                label.drawAtPoint(NSPoint::new(x + 31.0, middle - size.height / 2.0));
            }
            Look::Switch => {
                let label = attributed(&text, &font(14.0, unsafe { NSFontWeightSemibold }), &NSColor::whiteColor(), 0.0);
                label.drawAtPoint(NSPoint::new(2.0, middle - label.size().height / 2.0));
            }
            Look::Link => {
                let label = attributed(&text, &font(12.0, unsafe { NSFontWeightRegular }), &white(0.76), 0.0);
                let size = label.size();
                label.drawAtPoint(NSPoint::new((b.size.width - size.width) / 2.0, middle - size.height / 2.0));
            }
        }
    }
}

fn glyph_path(glyph: Glyph, playing: bool, side: f64) -> Retained<NSBezierPath> {
    let path = NSBezierPath::bezierPath();
    let p = NSPoint::new;
    match (glyph, playing) {
        (Glyph::PlayPause, true) => {
            for x in [5.2, 13.9] {
                path.appendBezierPath(&NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect(x, 3.6, 4.9, 16.8), 1.4, 1.4));
            }
        }
        (Glyph::PlayPause, false) => {
            path.moveToPoint(p(6.0, 4.6));
            path.lineToPoint(p(6.0, 19.4));
            path.curveToPoint_controlPoint1_controlPoint2(p(8.2, 20.6), p(6.0, 20.5), p(7.2, 21.2));
            path.lineToPoint(p(20.2, 13.2));
            path.curveToPoint_controlPoint1_controlPoint2(p(20.2, 10.8), p(21.1, 12.6), p(21.1, 11.4));
            path.lineToPoint(p(8.2, 3.4));
            path.curveToPoint_controlPoint1_controlPoint2(p(6.0, 4.6), p(7.2, 2.8), p(6.0, 3.5));
            path.closePath();
        }
        _ => {
            for dx in [0.0, 11.0] {
                path.moveToPoint(p(11.4 + dx, 6.3));
                path.lineToPoint(p(11.4 + dx, 17.7));
                path.curveToPoint_controlPoint1_controlPoint2(p(9.8 + dx, 18.5), p(11.4 + dx, 18.5), p(10.5 + dx, 19.0));
                path.lineToPoint(p(2.0 + dx, 12.8));
                path.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(p(2.6 + dx, 12.0), 1.0, 126.87, 233.13, false);
                path.lineToPoint(p(9.8 + dx, 5.5));
                path.curveToPoint_controlPoint1_controlPoint2(p(11.4 + dx, 6.3), p(10.5 + dx, 5.0), p(11.4 + dx, 5.5));
                path.closePath();
            }
        }
    }
    let scale = if glyph == Glyph::PlayPause { 1.5 } else { 1.25 };
    let inset = (side - 24.0 * scale) / 2.0;
    let t = NSAffineTransform::transform();
    if glyph == Glyph::Next {
        t.translateXBy_yBy(side - inset, side - inset);
        t.scaleXBy_yBy(-scale, -scale);
    } else {
        t.translateXBy_yBy(inset, side - inset);
        t.scaleXBy_yBy(scale, -scale);
    }
    path.transformUsingAffineTransform(&t);
    path
}

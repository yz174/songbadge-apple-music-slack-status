use std::{
    cell::{Cell, OnceCell, RefCell},
    ptr::NonNull,
    sync::Arc,
};

use block2::RcBlock;
use logic::{
    model::*,
    source::{SOURCES, SourceId},
    status::{STYLES, StyleId},
};
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, runtime::AnyObject, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSActionCell, NSBackingStoreType, NSBezierPath, NSCell, NSColor, NSControl, NSEvent, NSEventMask, NSEventType, NSFont,
    NSFontWeightBold, NSFontWeightRegular, NSGraphicsContext, NSImage, NSImageScaling, NSImageView, NSPanel, NSPopUpMenuWindowLevel,
    NSResponder, NSShadow, NSSlider, NSSliderCell, NSTextAlignment, NSTextField, NSView, NSWindow, NSWindowCollectionBehavior,
    NSWindowStyleMask, NSWorkspace,
};
use objc2_core_foundation::{CFData, CFRetained, CGFloat};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSData, NSObject, NSPoint, NSRect, NSSize, NSString, NSURL, ns_string};
use objc2_quartz_core::{
    CALayer, CAMediaTimingFunction, CATransaction, CATransform3D, kCAGravityResize, kCAGravityResizeAspect, kCAGravityResizeAspectFill,
};

use crate::{
    App,
    art::{APPLE_MUSIC_ICON, SPOTIFY_ICON},
    player, post,
    ui::{
        Control, DOWN, Flipped, Glyph, Look, animate, attributed, clicking, css_ease, ease, font, gradient, hex, host, label, object,
        place, rect, reduce_motion, rgb, rounded, screen_at, shadow, white,
    },
};

const W: f64 = 344.0;
const FULL: f64 = 812.0;
const BASE: f64 = 681.5;
const ESCAPE: u16 = 53;
const PRIVACY: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Automation";

fn gap(room: f64) -> f64 {
    ((room - BASE) / 6.0).clamp(10.0, 21.75)
}

fn picture(p: &Pixels) -> Option<CFRetained<CGImage>> {
    if p.rgba.len() < p.width * p.height * 4 {
        return None;
    }
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
    let data = CFData::from_bytes(&p.rgba);
    let provider = CGDataProvider::with_cf_data(Some(&data))?;
    let alpha = CGBitmapInfo(CGImageAlphaInfo::PremultipliedLast.0);
    unsafe {
        CGImage::new(
            p.width,
            p.height,
            8,
            32,
            p.width * 4,
            Some(&space),
            alpha,
            Some(&provider),
            std::ptr::null(),
            true,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
}

fn set_picture(layer: &CALayer, picture: Option<&CGImage>) {
    unsafe { layer.setContents(picture.map(|p| object(p))) }
}

fn same(a: &Option<Arc<Art>>, b: &Option<Arc<Art>>) -> bool {
    a.as_ref().map(Arc::as_ptr) == b.as_ref().map(Arc::as_ptr)
}

struct Icons {
    music: Retained<NSImage>,
    spotify: Retained<NSImage>,
    progress_music: Retained<NSImage>,
    progress_spotify: Retained<NSImage>,
    record: Retained<NSImage>,
}

impl Icons {
    fn new() -> Icons {
        let png = |bytes: &[u8]| NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes)).unwrap_or_default();
        Icons {
            music: png(APPLE_MUSIC_ICON),
            spotify: png(SPOTIFY_ICON),
            progress_music: png(include_bytes!("../assets/progress-applemusic.png")),
            progress_spotify: png(include_bytes!("../assets/progress-spotify.png")),
            record: png(include_bytes!("../assets/record.png")),
        }
    }

    fn source(&self, source: SourceId) -> &Retained<NSImage> {
        match source {
            SourceId::AppleMusic => &self.music,
            SourceId::Spotify => &self.spotify,
        }
    }

    fn style(&self, style: StyleId, source: SourceId) -> &Retained<NSImage> {
        match (style, source) {
            (StyleId::Progress, SourceId::AppleMusic) => &self.progress_music,
            (StyleId::Progress, SourceId::Spotify) => &self.progress_spotify,
            (StyleId::Record, _) => &self.record,
            _ => self.source(source),
        }
    }
}

define_class!(
    #[unsafe(super(NSSliderCell, NSActionCell, NSCell, NSObject))]
    #[thread_kind = MainThreadOnly]
    struct ScrubCell;

    impl ScrubCell {
        #[unsafe(method(knobThickness))]
        fn knob_thickness(&self) -> CGFloat {
            13.0
        }

        #[unsafe(method(barRectFlipped:))]
        fn bar_rect(&self, _flipped: bool) -> NSRect {
            self.area()
        }

        #[unsafe(method(knobRectFlipped:))]
        fn knob_rect(&self, _flipped: bool) -> NSRect {
            let b = self.area();
            let x = 6.5 + self.progress() * (b.size.width - 13.0);
            rect(x - 6.5, b.size.height / 2.0 - 6.5, 13.0, 13.0)
        }

        #[unsafe(method(drawBarInside:flipped:))]
        fn draw_bar(&self, _bar: NSRect, _flipped: bool) {
            let b = self.area();
            let y = b.size.height / 2.0 - 2.5;
            white(hex(0x40)).setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect(0.0, y, b.size.width, 5.0), 2.5, 2.5).fill();
            if self.isEnabled() {
                NSColor::whiteColor().setFill();
                let filled = rect(0.0, y, 6.5 + self.progress() * (b.size.width - 13.0), 5.0);
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(filled, 2.5, 2.5).fill();
            }
        }

        #[unsafe(method(drawKnob:))]
        fn draw_knob(&self, knob: NSRect) {
            let Some(context) = NSGraphicsContext::currentContext() else { return };
            if !self.isEnabled() {
                return;
            }
            context.saveGraphicsState();
            let shadow = NSShadow::new();
            shadow.setShadowOffset(NSSize::new(0.0, DOWN));
            shadow.setShadowBlurRadius(4.0);
            shadow.setShadowColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, hex(0x88))));
            shadow.set();
            NSColor::whiteColor().setFill();
            NSBezierPath::bezierPathWithOvalInRect(knob).fill();
            context.restoreGraphicsState();
        }
    }
);

impl ScrubCell {
    fn area(&self) -> NSRect {
        unsafe { self.controlView() }.map_or(NSRect::ZERO, |v| v.bounds())
    }

    fn progress(&self) -> f64 {
        let max = self.maxValue();
        if max > 0.0 { (self.doubleValue() / max).clamp(0.0, 1.0) } else { 0.0 }
    }
}

define_class!(
    #[unsafe(super(NSSlider, NSControl, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<bool>]
    struct Scrubber;

    impl Scrubber {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            self.isEnabled() && !clicking(self.mtm())
        }

        #[unsafe(method(canBecomeKeyView))]
        fn can_become_key_view(&self) -> bool {
            self.isEnabled() && !self.isHiddenOrHasHiddenAncestor()
        }

        // The slider tracks the mouse inside this call, until the button comes up.
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.ivars().set(true);
            let _: () = unsafe { msg_send![super(self), mouseDown: event] };
            self.ivars().set(false);
            post(Event::ScrubDone);
        }

        #[unsafe(method(moved:))]
        fn moved(&self, _sender: Option<&AnyObject>) {
            post(Event::ScrubTo(self.doubleValue()));
            if !self.ivars().get() {
                post(Event::ScrubDone);
            }
        }
    }
);

impl Scrubber {
    fn new(mtm: MainThreadMarker) -> Retained<Scrubber> {
        let this = Self::alloc(mtm).set_ivars(Cell::new(false));
        let this: Retained<Scrubber> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        let cell = ScrubCell::alloc(mtm).set_ivars(());
        let cell: Retained<ScrubCell> = unsafe { msg_send![super(cell), init] };
        this.setCell(Some(&cell));
        this.setMinValue(0.0);
        this.setMaxValue(1.0);
        this.setContinuous(true);
        let me: &AnyObject = &this;
        unsafe {
            this.setTarget(Some(me));
            this.setAction(Some(sel!(moved:)));
        }
        this.setAccessibilityLabel(Some(ns_string!("Song position")));
        this
    }
}

define_class!(
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = fn(&App)]
    pub struct PanelWindow;

    impl PanelWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        // Here and not in keyDown:, so the web page never sees Escape.
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            if event.r#type() == NSEventType::KeyDown && event.keyCode() == ESCAPE {
                crate::on_main(*self.ivars());
            } else {
                let _: () = unsafe { msg_send![super(self), sendEvent: event] };
            }
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            crate::on_main(*self.ivars());
        }
    }
);

impl PanelWindow {
    pub fn new(mtm: MainThreadMarker, frame: NSRect, escape: fn(&App)) -> Retained<PanelWindow> {
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let this = PanelWindow::alloc(mtm).set_ivars(escape);
        let window: Retained<PanelWindow> = unsafe {
            msg_send![super(this), initWithContentRect: frame, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false]
        };
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary);
        window.setHidesOnDeactivate(false);
        unsafe { window.setReleasedWhenClosed(false) };
        window
    }
}

struct Ui {
    root: Retained<NSView>,
    glow: Retained<NSView>,
    glow_plain: Retained<CALayer>,
    glow_art: Retained<CALayer>,
    holder: Retained<CALayer>,
    cover_art: Retained<CALayer>,
    title: Retained<NSTextField>,
    artist: Retained<NSTextField>,
    source: Retained<NSImageView>,
    scrub: Retained<Scrubber>,
    elapsed: Retained<NSTextField>,
    left: Retained<NSTextField>,
    notice: Retained<Control>,
    buttons: [Retained<Control>; 3],
    sources: [Retained<Control>; 2],
    styles: [Retained<Control>; 4],
    switch: Retained<Control>,
    icons: Icons,
    shown: RefCell<Option<PanelView>>,
}

impl Ui {
    fn new(mtm: MainThreadMarker) -> Ui {
        let icons = Icons::new();
        let root = Flipped::view(mtm, rect(0.0, 0.0, W, FULL));
        root.setWantsLayer(true);
        if let Some(layer) = root.layer() {
            layer.setCornerRadius(26.0);
            layer.setMasksToBounds(true);
            layer.setBorderWidth(1.0);
            layer.setBorderColor(Some(&rgb([255, 255, 255], 0.14)));
        }

        let (glow, layer) = host(mtm, rect(0.0, 0.0, W, FULL));
        let glow_plain = gradient([20, 18, 25], [46, 44, 52]);
        let glow_art = CALayer::new();
        glow_art.setContentsGravity(unsafe { kCAGravityResize });
        layer.addSublayer(&glow_plain);
        layer.addSublayer(&glow_art);

        let (cover, layer) = host(mtm, rect(20.0, 20.0, 304.0, 304.0));
        let square = rect(0.0, 0.0, 304.0, 304.0);
        let holder = CALayer::new();
        holder.setFrame(square);
        holder.setShadowPath(Some(&rounded(square, 14.0)));
        shadow(&holder, 0.45, 40.0, 16.0);
        let cover_plain = gradient([58, 56, 64], [92, 90, 98]);
        let record = CALayer::new();
        record.setFrame(rect(96.0, 96.0, 112.0, 112.0));
        record.setContentsGravity(unsafe { kCAGravityResizeAspect });
        let disc: &AnyObject = &icons.record;
        unsafe { record.setContents(Some(disc)) };
        cover_plain.addSublayer(&record);
        let cover_art = CALayer::new();
        cover_art.setContentsGravity(unsafe { kCAGravityResizeAspectFill });
        for part in [&cover_plain, &cover_art] {
            part.setFrame(square);
            part.setCornerRadius(14.0);
            part.setMasksToBounds(true);
            holder.addSublayer(part);
        }
        layer.addSublayer(&holder);

        let title = label(mtm, &font(21.0, unsafe { NSFontWeightBold }), 1.0);
        let artist = label(mtm, &font(16.0, unsafe { NSFontWeightRegular }), 0.76);
        let digits = NSFont::monospacedDigitSystemFontOfSize_weight(12.0, unsafe { NSFontWeightRegular });
        let elapsed = label(mtm, &digits, 0.76);
        let left = label(mtm, &digits, 0.76);
        left.setAlignment(NSTextAlignment::Right);
        let source = NSImageView::imageViewWithImage(&icons.music, mtm);
        source.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        let scrub = Scrubber::new(mtm);
        let notice = Control::new(mtm, Look::Link, "", |_| crate::on_main(|app| app.panel.open_notice()));
        let buttons = [
            Control::new(mtm, Look::Round(Glyph::Previous), "Previous song", |_| post(Event::Previous)),
            Control::new(mtm, Look::Round(Glyph::PlayPause), "Play", |_| post(Event::PlayPause)),
            Control::new(mtm, Look::Round(Glyph::Next), "Next song", |_| post(Event::Next)),
        ];
        let sources = [0, 1]
            .map(|i| Control::new(mtm, Look::Tile { centred: true }, SOURCES[i].name, move |_| post(Event::PickSource(SOURCES[i].id))));
        for (tile, s) in sources.iter().zip(&SOURCES) {
            tile.set_icon(icons.source(s.id));
        }
        let styles = [0, 1, 2, 3]
            .map(|i| Control::new(mtm, Look::Tile { centred: false }, STYLES[i].name, move |_| post(Event::PickStyle(STYLES[i].id))));
        let switch = Control::new(mtm, Look::Switch, "Album art on my photo", |c| post(Event::ArtOnPhoto(!c.ivars().on.get())));

        let views: [&NSView; 9] = [&glow, &cover, &title, &artist, &source, &scrub, &elapsed, &left, &notice];
        for view in views {
            root.addSubview(view);
        }
        for control in buttons.iter().chain(&sources).chain(&styles).chain([&switch]) {
            root.addSubview(control);
        }
        Ui {
            root,
            glow,
            glow_plain,
            glow_art,
            holder,
            cover_art,
            title,
            artist,
            source,
            scrub,
            elapsed,
            left,
            notice,
            buttons,
            sources,
            styles,
            switch,
            icons,
            shown: RefCell::new(None),
        }
    }

    fn layout(&self, g: f64) {
        let h = BASE + 6.0 * g;
        self.root.setFrameSize(NSSize::new(W, h));
        self.glow.setFrame(rect(0.0, 0.0, W, h));
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        for layer in [&self.glow_plain, &self.glow_art] {
            layer.setFrame(rect(0.0, 0.0, W, h));
        }
        CATransaction::commit();
        let row = 324.0 + g;
        place(&self.title, 20.0, row, 258.0, 26.25);
        place(&self.artist, 20.0, row + 26.25, 258.0, 22.4);
        self.source.setFrame(rect(290.0, row + 7.325, 34.0, 34.0));
        let scrub = 372.65 + 2.0 * g;
        self.scrub.setFrame(rect(20.0, scrub, 304.0, 24.0));
        place(&self.elapsed, 20.0, scrub + 26.0, 152.0, 16.8);
        place(&self.left, 172.0, scrub + 26.0, 152.0, 16.8);
        self.notice.setFrame(rect(20.0, scrub + 26.0, 304.0, 16.8));
        let buttons = 415.45 + 3.0 * g;
        for (button, (x, side)) in self.buttons.iter().zip([(74.0, 48.0), (144.0, 56.0), (222.0, 48.0)]) {
            button.setFrame(rect(x, buttons + (56.0 - side) / 2.0, side, side));
        }
        let sources = 471.45 + 4.0 * g;
        for (i, tile) in self.sources.iter().enumerate() {
            tile.setFrame(rect(20.0 + 156.0 * i as f64, sources, 148.0, 46.0));
        }
        let styles = 517.45 + 5.0 * g;
        for (i, tile) in self.styles.iter().enumerate() {
            tile.setFrame(rect(20.0 + 156.0 * (i % 2) as f64, styles + 54.0 * (i / 2) as f64, 148.0, 46.0));
        }
        self.switch.setFrame(rect(20.0, 617.45 + 6.0 * g, 304.0, 44.0));
    }

    fn apply(&self, v: &PanelView, smooth: bool) {
        let old = self.shown.replace(Some(v.clone()));
        let old = old.as_ref();
        let time = |seconds: f64| if smooth { ease(seconds) } else { 0.0 };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        if old.is_none_or(|o| o.title != v.title) {
            let text = attributed(&NSString::from_str(&v.title), &font(21.0, unsafe { NSFontWeightBold }), &white(1.0), -0.42);
            self.title.setAttributedStringValue(&text);
        }
        if old.is_none_or(|o| o.artist != v.artist) {
            self.artist.setStringValue(&NSString::from_str(&v.artist));
        }
        if old.is_none_or(|o| !same(&o.art, &v.art)) {
            let glow = v.art.as_ref().and_then(|a| picture(&a.glow));
            let cover = v.art.as_ref().and_then(|a| picture(&a.cover));
            let curve = css_ease();
            animate(time(0.9), &curve, || set_picture(&self.glow_art, glow.as_deref()));
            animate(time(0.5), &curve, || set_picture(&self.cover_art, cover.as_deref()));
        }
        if old.is_none_or(|o| o.source != v.source) {
            self.source.setImage(Some(self.icons.source(v.source)));
            self.source.setAccessibilityLabel(Some(&NSString::from_str(v.source.row().name)));
            for (tile, s) in self.sources.iter().zip(&SOURCES) {
                tile.set_on(s.id == v.source, time(0.15));
            }
            for (tile, s) in self.styles.iter().zip(&STYLES) {
                tile.set_icon(self.icons.style(s.id, v.source));
            }
        }
        if old.is_none_or(|o| o.style != v.style) {
            for (tile, s) in self.styles.iter().zip(&STYLES) {
                tile.set_on(s.id == v.style, time(0.15));
            }
        }
        if old.is_none_or(|o| o.playing != v.playing) {
            let play = &self.buttons[1];
            play.set_text(if v.playing { "Pause" } else { "Play" });
            play.set_on(v.playing, 0.0);
            let scale = if v.playing || reduce_motion() { 1.0 } else { 0.86 };
            let bounce = CAMediaTimingFunction::functionWithControlPoints(0.3, 1.4, 0.5, 1.0);
            animate(time(0.45), &bounce, || self.holder.setTransform(CATransform3D::new_scale(scale, scale, 1.0)));
        }
        if old.is_none_or(|o| o.time != v.time) {
            match &v.time {
                Some(t) => {
                    self.scrub.setEnabled(true);
                    self.scrub.setMaxValue(t.length);
                    if !self.scrub.ivars().get() {
                        self.scrub.setDoubleValue(t.position);
                    }
                    self.elapsed.setStringValue(&NSString::from_str(&t.elapsed));
                    self.left.setStringValue(&NSString::from_str(&t.left));
                    let spoken = format!("{} of {}", t.elapsed, clock(t.length));
                    self.scrub.setAccessibilityValueDescription(Some(&NSString::from_str(&spoken)));
                }
                None => {
                    self.scrub.setEnabled(false);
                    self.scrub.setDoubleValue(0.0);
                    self.elapsed.setStringValue(ns_string!(""));
                    self.left.setStringValue(ns_string!(""));
                    self.scrub.setAccessibilityValueDescription(None);
                }
            }
        }
        if old.is_none_or(|o| o.buttons != v.buttons || o.source != v.source) {
            let app = match v.source {
                SourceId::AppleMusic => "Music",
                SourceId::Spotify => "Spotify",
            };
            let notice = match v.buttons {
                Buttons::Work => None,
                Buttons::NeedPermission => Some(format!("Allow control of {app} in System Settings")),
                Buttons::NeedPlayer => Some(format!("Open {}", v.source.row().name)),
            };
            self.elapsed.setHidden(notice.is_some());
            self.left.setHidden(notice.is_some());
            self.notice.setHidden(notice.is_none());
            if let Some(notice) = notice {
                self.notice.set_text(&notice);
            }
        }
        if old.is_none_or(|o| o.art_on_photo != v.art_on_photo) {
            self.switch.set_on(v.art_on_photo, time(0.2));
        }
        CATransaction::commit();
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Closed,
    Opening,
    Open,
}

pub struct Panel {
    window: Retained<PanelWindow>,
    ui: Ui,
    state: Cell<State>,
    clicks: RefCell<Option<Retained<AnyObject>>>,
    card: OnceCell<Retained<PanelWindow>>,
}

impl Panel {
    pub fn new(mtm: MainThreadMarker) -> Panel {
        let ui = Ui::new(mtm);
        ui.layout(gap(FULL));
        let window = PanelWindow::new(mtm, rect(0.0, 0.0, W, FULL), |app| app.panel.close());
        window.setHasShadow(true);
        window.setLevel(NSPopUpMenuWindowLevel);
        window.setAutorecalculatesKeyViewLoop(true);
        window.setContentView(Some(&ui.root));
        Panel { window, ui, state: Cell::new(State::Closed), clicks: RefCell::new(None), card: OnceCell::new() }
    }

    pub fn toggle(&self, under: NSRect) {
        if self.is_open() {
            return self.close();
        }
        let mtm = self.window.mtm();
        let item = NSPoint::new(under.origin.x + under.size.width / 2.0, under.origin.y);
        let screen = screen_at(mtm, item);
        let room = screen.map_or(rect(0.0, 0.0, W, FULL + 16.0), |s| s.visibleFrame());
        let g = gap(room.size.height - 16.0);
        let h = BASE + 6.0 * g;
        self.ui.layout(g);
        let x = (item.x - W / 2.0).min(room.origin.x + room.size.width - W).max(room.origin.x);
        let y = (under.origin.y - 8.0 - h).max(room.origin.y);
        self.window.setFrame_display(rect(x, y, W, h), false);
        self.state.set(State::Opening);
        post(Event::Panel { open: true });
    }

    pub fn is_open(&self) -> bool {
        self.state.get() != State::Closed
    }

    pub fn frame(&self) -> NSRect {
        self.window.frame()
    }

    /// The welcome's card, which closes with the panel.
    pub fn set_card(&self, card: Retained<PanelWindow>) {
        let _ = self.card.set(card);
    }

    pub fn show(&self, view: &PanelView) {
        match self.state.get() {
            State::Closed => {}
            State::Open => self.ui.apply(view, true),
            State::Opening => {
                self.ui.apply(view, false);
                self.window.orderFrontRegardless();
                self.window.makeKeyWindow();
                let outside = RcBlock::new(|_: NonNull<NSEvent>| crate::on_main(|app| app.panel.close()));
                let mask = NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown;
                *self.clicks.borrow_mut() = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &outside);
                self.state.set(State::Open);
            }
        }
    }

    pub fn close(&self) {
        if self.state.replace(State::Closed) == State::Closed {
            return;
        }
        self.window.orderOut(None);
        if let Some(card) = self.card.get() {
            card.orderOut(None);
        }
        if let Some(monitor) = self.clicks.take() {
            unsafe { NSEvent::removeMonitor(&monitor) };
        }
        post(Event::Panel { open: false });
    }

    fn open_notice(&self) {
        let Some((buttons, source)) = self.ui.shown.borrow().as_ref().map(|v| (v.buttons, v.source)) else { return };
        let workspace = NSWorkspace::sharedWorkspace();
        match buttons {
            Buttons::Work => {}
            Buttons::NeedPermission => {
                if let Some(url) = NSURL::URLWithString(&NSString::from_str(PRIVACY)) {
                    workspace.openURL(&url);
                }
            }
            Buttons::NeedPlayer => {
                player::open(source, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gaps_fill_a_full_panel_and_never_drop_below_ten() {
        assert_eq!(BASE + 6.0 * gap(FULL), FULL);
        assert_eq!(gap(500.0), 10.0);
        assert_eq!(gap(2000.0), 21.75);
    }
}

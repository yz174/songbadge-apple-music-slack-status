use std::{
    cell::{Cell, RefCell},
    time::Duration,
};

use logic::{
    model::Event,
    source::SourceId,
    welcome::{Area, Do, Input, Stage, landing},
};
use objc2::{
    MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
    sel,
};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSApplication, NSButton, NSColor, NSFloatingWindowLevel, NSFont,
    NSFontWeightRegular, NSFontWeightSemibold, NSFontWidthExpanded, NSPopUpMenuWindowLevel, NSScreen, NSStatusWindowLevel, NSTextField,
    NSWindowCollectionBehavior, NSWorkspace,
};
use objc2_foundation::{
    NSBundle, NSData, NSDataBase64EncodingOptions, NSNumber, NSObject, NSObjectNSKeyValueCoding, NSObjectProtocol, NSRect, NSString,
    NSUserDefaults, ns_string,
};
use objc2_web_kit::{
    WKNavigationDelegate, WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKWebView, WKWebViewConfiguration,
};
use serde_json::json;

use crate::{
    App, later,
    panel::PanelWindow,
    player, post, slack, touch, tour,
    ui::{Control, Flipped, Look, css_ease, ease, font, label, place, rect, reduce_motion, rgb, screen_at, white},
    unix_now,
};

const CARD_W: f64 = 300.0;

#[derive(Default)]
pub struct Welcome {
    stage: Cell<Stage>,
    scene: RefCell<Option<Scene>>,
}

struct Scene {
    window: Retained<PanelWindow>,
    web: Retained<WKWebView>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and Host does not implement Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct Host;

    unsafe impl NSObjectProtocol for Host {}

    unsafe impl WKScriptMessageHandler for Host {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn said(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let body = unsafe { message.body() };
            let Some(word) = body.downcast_ref::<NSString>() else { return };
            let heard = match word.to_string().as_str() {
                "ready" => Input::Ready,
                "start" => Input::Start,
                "music" => Input::Pick(SourceId::AppleMusic),
                "spotify" => Input::Pick(SourceId::Spotify),
                "skip" => Input::Skip,
                "lost" => Input::Broken,
                _ => return,
            };
            crate::on_main(move |app| input(app, heard));
        }
    }

    unsafe impl WKNavigationDelegate for Host {
        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn died(&self, _web: &WKWebView) {
            crate::on_main(|app| input(app, Input::Broken));
        }
    }
);

impl Host {
    fn new(mtm: MainThreadMarker) -> Retained<Host> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's init has this signature.
        unsafe { msg_send![super(this), init] }
    }
}

/// The name is from 0.1.1, which saved it after the gesture tour. Its users need no welcome.
fn seen() -> &'static NSString {
    ns_string!("tourSeen")
}

/// Without a trackpad 0.1.1 had no tour, but it saved the source with every changed setting.
pub fn first_launch() -> bool {
    let saved = NSUserDefaults::standardUserDefaults();
    match saved.objectForKey(seen()) {
        Some(_) => !saved.boolForKey(seen()),
        None => saved.objectForKey(ns_string!("source")).is_none() && !slack::folder().exists(),
    }
}

/// macOS needs a moment to place the note. `tries` ends the wait for a note that stays hidden.
pub fn open_once_placed(app: &App, tries: u32) {
    if tries == 0 || note_screen(app).is_some() {
        open(app);
    } else {
        later(Duration::from_millis(100), move |app| open_once_placed(app, tries - 1));
    }
}

fn open(app: &App) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // Before WebKit, so that a crash in it can't repeat on every start.
    NSUserDefaults::standardUserDefaults().setBool_forKey(true, seen());
    touch::teach(None);
    app.welcome.stage.set(Stage::Loading);
    let bundle = NSBundle::mainBundle();
    let index =
        bundle.URLForResource_withExtension_subdirectory(Some(ns_string!("index")), Some(ns_string!("html")), Some(ns_string!("welcome")));
    let screen = note_screen(app).or_else(|| NSScreen::mainScreen(mtm));
    let (Some(index), Some(folder), Some(screen)) = (index, bundle.resourceURL(), screen) else { return input(app, Input::Broken) };

    let frame = screen.frame();
    let window = PanelWindow::new(mtm, frame, |app| input(app, Input::Skip));
    window.setHasShadow(false);
    window.setLevel(NSStatusWindowLevel + 1);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    window.setIgnoresMouseEvents(true);
    let host = Host::new(mtm);
    let clear = NSNumber::new_bool(false);
    let clear: &AnyObject = &clear;
    let bounds = rect(0.0, 0.0, frame.size.width, frame.size.height);
    // SAFETY: drawsBackground takes a number, the web view's controller keeps the delegate alive, and the page may read only Resources.
    let web = unsafe {
        let config = WKWebViewConfiguration::new(mtm);
        config.userContentController().addScriptMessageHandler_name(ProtocolObject::from_ref(&*host), ns_string!("welcome"));
        let web = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), bounds, &config);
        web.setValue_forKey(Some(clear), ns_string!("drawsBackground"));
        web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*host)));
        web.loadFileURL_allowingReadAccessToURL(&index, &folder);
        web
    };
    window.setContentView(Some(&web));
    window.makeFirstResponder(Some(&web));
    // Clear until the page has drawn its first frame.
    window.setAlphaValue(0.0);
    window.orderFrontRegardless();
    *app.welcome.scene.borrow_mut() = Some(Scene { window, web });
    wait(Stage::Loading);
}

impl Welcome {
    pub fn is_open(&self) -> bool {
        self.scene.borrow().is_some()
    }
}

pub fn input(app: &App, heard: Input) {
    let Some((stage, todo)) = app.welcome.stage.get().next(heard) else { return };
    app.welcome.stage.set(stage);
    for d in todo {
        match d {
            Do::ShowPage => show_page(app, stage),
            Do::AskPermission(s) => {
                std::thread::spawn(move || {
                    player::ask_permission(s);
                    crate::on_main(|app| input(app, Input::Answered));
                });
            }
            Do::AllowGestures => touch::stop_teaching(),
            Do::Follow(s) => {
                player::listen();
                if let Some(s) = s {
                    post(Event::PickSource(s));
                }
            }
            Do::OpenPanel => open_panel(app),
            Do::CloseScene => {
                if let Some(scene) = app.welcome.scene.take() {
                    scene.window.orderOut(None);
                }
            }
        }
    }
    wait(stage);
}

fn wait(stage: Stage) {
    if let Some(limit) = stage.limit(reduce_motion()) {
        later(limit, move |app| {
            if app.welcome.stage.get() == stage {
                input(app, Input::Late);
            }
        });
    }
}

fn show_page(app: &App, stage: Stage) {
    let scene = app.welcome.scene.borrow();
    let Some(Scene { window, web }) = scene.as_ref() else { return };
    // The prompt sits at the modal level, and macOS can ignore clicks on a prompt that something covers.
    window.setLevel(if matches!(stage, Stage::Asking(_)) { NSFloatingWindowLevel } else { NSStatusWindowLevel + 1 });
    window.setIgnoresMouseEvents(!stage.takes_clicks());
    window.setAlphaValue(1.0);
    window.orderFrontRegardless();
    if stage.takes_clicks() {
        window.makeKeyWindow();
    }
    let voice_over = NSWorkspace::sharedWorkspace().isVoiceOverEnabled();
    let say = |text: &str| {
        if voice_over {
            tour::announce(window.mtm(), text);
        }
    };
    let (name, data) = match stage {
        Stage::Hello => {
            if voice_over {
                // It reads only the active app.
                NSApplication::sharedApplication(window.mtm()).activate();
            }
            ("hello", json!({}))
        }
        Stage::Choose => ("choose", json!({})),
        Stage::Asking(_) => {
            say("macOS asks for permission. Choose Allow.");
            ("asking", json!({}))
        }
        Stage::Finding => {
            say("Looking for your song");
            ("finding", json!({}))
        }
        Stage::Song => {
            let view = app.model.borrow().panel(unix_now());
            say(&format!("{}, {}", view.title, view.artist));
            let cover = view.art.map(|art| {
                let base64 = NSData::with_bytes(&art.encoded).base64EncodedStringWithOptions(NSDataBase64EncodingOptions::empty());
                format!("data:image/jpeg;base64,{base64}")
            });
            ("song", json!({ "title": view.title, "artist": view.artist, "cover": cover }))
        }
        Stage::Landing => ("land", json!({ "to": window.screen().and_then(|s| landing_spot(app.menu.note_frame(), &s)) })),
        _ => return,
    };
    let script = NSString::from_str(&format!("welcome.go({}, {data})", json!(name)));
    // SAFETY: welcome.go is the page's own, and nothing waits for its answer.
    unsafe { web.evaluateJavaScript_completionHandler(&script, None) };
}

fn landing_spot(note: NSRect, screen: &NSScreen) -> Option<(f64, f64)> {
    let frame = screen.frame();
    let (left, right) = (screen.auxiliaryTopLeftArea().size.width, screen.auxiliaryTopRightArea().size.width);
    let notch = (left > 0.0 && right > 0.0).then_some((frame.origin.x + left, frame.origin.x + frame.size.width - right));
    let area = |r: NSRect| Area { x: r.origin.x, y: r.origin.y, w: r.size.width, h: r.size.height };
    landing(area(note), area(frame), notch)
}

/// None while the note is hidden.
fn note_screen(app: &App) -> Option<Retained<NSScreen>> {
    let note = app.menu.note_frame();
    NSScreen::screens(MainThreadMarker::new()?).iter().find(|s| landing_spot(note, s).is_some())
}

fn open_panel(app: &App) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let hidden = note_screen(app).is_none();
    if !app.panel.is_open() {
        let under = match NSScreen::mainScreen(mtm) {
            Some(screen) if hidden => {
                let room = screen.visibleFrame();
                rect(room.origin.x + room.size.width - 8.0, room.origin.y + room.size.height, 0.0, 0.0)
            }
            _ => app.menu.note_frame(),
        };
        app.panel.toggle(under);
    }
    let (title, text) = if hidden {
        ("SongBadge is running", "Your menu bar is full, so the note is hidden. Quit another menu bar app to make room.")
    } else {
        ("SongBadge is up here", "Click the note for your player. Right\u{2011}click it for settings.")
    };
    app.panel.set_card(card(app, mtm, title, text));
}

fn card(app: &App, mtm: MainThreadMarker, title: &str, text: &str) -> Retained<PanelWindow> {
    // SAFETY: these are AppKit's constants.
    let (semibold, regular, expanded) = unsafe { (NSFontWeightSemibold, NSFontWeightRegular, NSFontWidthExpanded) };
    let heading = label(mtm, &NSFont::systemFontOfSize_weight_width(18.0, semibold, expanded), 1.0);
    heading.setStringValue(&NSString::from_str(title));
    place(&heading, 20.0, 20.0, CARD_W - 40.0, 24.0);
    let body = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
    body.setFont(Some(&font(14.0, regular)));
    body.setTextColor(Some(&white(0.76)));
    body.setSelectable(false);
    body.setPreferredMaxLayoutWidth(CARD_W - 36.0);
    let tall = body.fittingSize().height;
    body.setFrame(rect(18.0, 52.0, CARD_W - 36.0, tall));

    let y = 52.0 + tall + 16.0;
    // The menu's own action, because the Slack dialog is modal and would hold up the main queue inside `on_main`.
    // SAFETY: the menu target lives as long as the app, and it has this action.
    let connect =
        unsafe { NSButton::buttonWithTitle_target_action(ns_string!("Connect Slack"), Some(app.menu.target()), Some(sel!(connect:)), mtm) };
    connect.setBordered(false);
    connect.setFont(Some(&font(14.0, semibold)));
    connect.setContentTintColor(Some(&NSColor::blackColor()));
    connect.setFrame(rect(20.0, y, CARD_W - 40.0, 36.0));
    connect.setWantsLayer(true);
    if let Some(layer) = connect.layer() {
        layer.setBackgroundColor(Some(&rgb([255, 255, 255], 1.0)));
        layer.setCornerRadius(18.0);
    }

    let h = y + 36.0 + if touch::working() { 52.0 } else { 20.0 };
    let root = Flipped::view(mtm, rect(0.0, 0.0, CARD_W, h));
    root.setWantsLayer(true);
    if let Some(layer) = root.layer() {
        layer.setBackgroundColor(Some(&rgb([12, 13, 20], 0.9)));
        layer.setCornerRadius(22.0);
        layer.setMasksToBounds(true);
        layer.setBorderWidth(1.0);
        layer.setBorderColor(Some(&rgb([255, 255, 255], 0.14)));
    }
    root.addSubview(&heading);
    root.addSubview(&body);
    root.addSubview(&connect);
    if touch::working() {
        let gestures = Control::new(mtm, Look::Link, "Learn the gestures", |_| crate::on_main(|app| app.tour.open()));
        gestures.setFrame(rect(20.0, y + 44.0, CARD_W - 40.0, 28.0));
        root.addSubview(&gestures);
    }

    let panel = app.panel.frame();
    let left = panel.origin.x - 12.0 - CARD_W;
    let fits = screen_at(mtm, panel.origin).is_none_or(|s| left >= s.frame().origin.x);
    // Menu bar items sit on the left in Arabic and Hebrew.
    let (x, slide) = if fits { (left, 14.0) } else { (panel.origin.x + panel.size.width + 12.0, -14.0) };
    let to = rect(x, panel.origin.y + panel.size.height - h, CARD_W, h);
    let window = PanelWindow::new(mtm, rect(x + slide, to.origin.y, CARD_W, h), |app| app.panel.close());
    window.setHasShadow(true);
    window.setLevel(NSPopUpMenuWindowLevel);
    // So a click on a button presses it, and the player stays the key window.
    window.setBecomesKeyOnlyIfNeeded(true);
    window.setContentView(Some(&root));
    window.setAlphaValue(0.0);
    window.orderFrontRegardless();
    NSAnimationContext::beginGrouping();
    let context = NSAnimationContext::currentContext();
    context.setDuration(ease(0.4));
    context.setTimingFunction(Some(&css_ease()));
    window.animator().setFrame_display(to, true);
    window.animator().setAlphaValue(1.0);
    NSAnimationContext::endGrouping();
    window
}

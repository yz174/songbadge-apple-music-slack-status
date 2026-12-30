mod art;
mod controls;
mod hud;
mod menu;
mod panel;
mod player;
mod shield;
mod slack;
mod touch;
mod tour;
mod ui;
mod welcome;

use std::{
    cell::{OnceCell, RefCell},
    ptr::NonNull,
    sync::mpsc::{Sender, channel},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime};
use logic::{
    Unix,
    model::*,
    source::{SOURCES, SourceId},
    status::{STYLES, StyleId},
};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, runtime::ProtocolObject, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSApplicationTerminateReply, NSMenu, NSMenuItem,
    NSRunningApplication, NSWorkspace, NSWorkspaceDidWakeNotification, NSWorkspaceWillSleepNotification,
};
use objc2_foundation::{
    NSActivityOptions, NSNotification, NSNotificationName, NSObject, NSObjectProtocol, NSProcessInfo, NSRunLoop, NSRunLoopCommonModes,
    NSString, NSTimer, NSUserDefaults, ns_string,
};

use crate::{hud::HudWindow, menu::Menu, panel::Panel, shield::Shield, slack::SlackMsg, tour::TourWindow, welcome::Welcome};

const BUNDLE_ID: &str = "app.songbadge";

pub struct App {
    pub model: RefCell<Model>,
    pub panel: Panel,
    pub hud: HudWindow,
    pub menu: Menu,
    pub shield: Shield,
    pub tour: TourWindow,
    pub welcome: Welcome,
    pub slack: Sender<SlackMsg>,
    player: Sender<(SourceId, SongNo, PlayerCommand)>,
    art: Sender<(SourceId, SongNo, Track)>,
    timer: Timer,
    /// Held while a song plays, so App Nap does not delay the timer.
    activity: RefCell<Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>>,
}

thread_local! {
    static APP: OnceCell<App> = const { OnceCell::new() };
}

/// For AppKit's own calls, which need an answer at once.
pub fn welcome_is_open() -> bool {
    APP.with(|app| app.get().is_some_and(|app| app.welcome.is_open()))
}

pub fn on_main(f: impl FnOnce(&App) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        APP.with(|app| {
            if let Some(app) = app.get() {
                f(app)
            }
        })
    });
}

pub fn later(after: Duration, f: impl FnOnce(&App) + Send + 'static) {
    if let Ok(when) = DispatchTime::try_from(after) {
        DispatchQueue::main().after(when, || on_main(f)).ok();
    }
}

pub fn post(event: Event) {
    on_main(move |app| app.handle(event))
}

impl App {
    fn handle(&self, event: Event) {
        let now = unix_now();
        if let Some(heard) = logic::welcome::heard(&event) {
            on_main(move |app| welcome::input(app, heard));
        }
        if let Event::Slack(report) = &event {
            self.menu.slack_changed(report.clone());
        }
        let before = self.model.borrow().settings();
        let effects = self.model.borrow_mut().update(event, now);
        for e in effects {
            match e {
                Effect::Player(s, n, c) => {
                    self.player.send((s, n, c)).ok();
                }
                Effect::FindCover(s, n, t) => {
                    self.art.send((s, n, t)).ok();
                }
                Effect::Hud(h) => self.hud.show(&h),
            }
        }
        let model = self.model.borrow();
        let settings = model.settings();
        if settings != before {
            save(settings);
        }
        let view = model.panel(now);
        self.hold_activity(view.playing);
        self.panel.show(&view);
        self.slack.send(SlackMsg::Goal(model.slack_goal(now))).ok();
        self.timer.set(model.next_wake(now));
    }

    fn hold_activity(&self, playing: bool) {
        let mut held = self.activity.borrow_mut();
        let info = NSProcessInfo::processInfo();
        if playing && held.is_none() {
            *held = Some(
                info.beginActivityWithOptions_reason(NSActivityOptions::UserInitiatedAllowingIdleSystemSleep, ns_string!("Playing a song")),
            );
        } else if !playing && let Some(token) = held.take() {
            // SAFETY: the token came from beginActivityWithOptions:reason:.
            unsafe { info.endActivity(&token) };
        }
    }
}

#[derive(Default)]
struct Timer(RefCell<Option<Retained<NSTimer>>>);

impl Timer {
    fn set(&self, at: Option<Unix>) {
        let mut current = self.0.borrow_mut();
        if let Some(old) = current.take() {
            old.invalidate();
        }
        let Some(at) = at else { return };
        let interval = (at - unix_now()).max(0.0);
        let tick = RcBlock::new(|_: NonNull<NSTimer>| post(Event::Tick));
        // SAFETY: the block captures nothing, so it is sendable.
        let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(interval, false, &tick) };
        timer.setTolerance(interval * 0.1);
        // Common modes, so the timer also fires while the slider or a menu is tracking the mouse.
        // SAFETY: NSRunLoopCommonModes is a constant Foundation defines.
        unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
        *current = Some(timer);
    }
}

fn unix_now() -> Unix {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn load() -> Settings {
    let d = NSUserDefaults::standardUserDefaults();
    let source = SOURCES.get(d.integerForKey(ns_string!("source")) as usize).map_or(SourceId::AppleMusic, |s| s.id);
    let style = STYLES.get(d.integerForKey(ns_string!("style")) as usize).map_or(StyleId::Progress, |s| s.id);
    // A missing key reads as false, so the cover stays off the photo until asked.
    Settings { source, style, art_on_photo: d.boolForKey(ns_string!("artOnPhoto")) }
}

fn save(s: Settings) {
    let d = NSUserDefaults::standardUserDefaults();
    d.setInteger_forKey(s.source as isize, ns_string!("source"));
    d.setInteger_forKey(s.style as isize, ns_string!("style"));
    d.setBool_forKey(s.art_on_photo, ns_string!("artOnPhoto"));
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and Delegate does not implement Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _sender: &NSApplication) -> NSApplicationTerminateReply {
            let done: Box<dyn FnOnce() + Send> = Box::new(|| DispatchQueue::main().exec_async(reply_terminate));
            let sent = APP.with(|app| app.get().is_some_and(|app| app.slack.send(SlackMsg::Quit(done)).is_ok()));
            if !sent {
                return NSApplicationTerminateReply::TerminateNow;
            }
            if let Ok(late) = DispatchTime::try_from(Duration::from_secs(7)) {
                DispatchQueue::main().after(late, reply_terminate).ok();
            }
            NSApplicationTerminateReply::TerminateLater
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's init has this signature.
        unsafe { msg_send![super(this), init] }
    }
}

fn reply_terminate() {
    if let Some(mtm) = MainThreadMarker::new() {
        NSApplication::sharedApplication(mtm).replyToApplicationShouldTerminate(true);
    }
}

/// Cmd-V in the token dialog needs an Edit menu. AppKit takes the first item as the app menu.
fn main_menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let edit = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Edit"));
    for (title, action, key) in
        [("Cut", sel!(cut:), "x"), ("Copy", sel!(copy:), "c"), ("Paste", sel!(paste:), "v"), ("Select all", sel!(selectAll:), "a")]
    {
        // SAFETY: these are the standard NSText and NSResponder actions.
        let _ = unsafe { edit.addItemWithTitle_action_keyEquivalent(&NSString::from_str(title), Some(action), &NSString::from_str(key)) };
    }
    let main = NSMenu::new(mtm);
    for submenu in [NSMenu::new(mtm), edit] {
        let item = NSMenuItem::new(mtm);
        item.setSubmenu(Some(&submenu));
        main.addItem(&item);
    }
    main
}

fn main() {
    let mtm = MainThreadMarker::new().expect("main runs on the main thread");
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["--touches"] => touch::print_touches(),
        _ => run(mtm),
    }
}

fn run(mtm: MainThreadMarker) {
    let me = NSProcessInfo::processInfo().processIdentifier();
    let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(BUNDLE_ID));
    if running.iter().any(|other| other.processIdentifier() != me) {
        return;
    }

    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let delegate = Delegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.setMainMenu(Some(&main_menu(mtm)));

    let settings = load();
    let controls = controls::start();
    touch::start(controls);
    let state = App {
        model: RefCell::new(Model::new(settings)),
        panel: Panel::new(mtm),
        hud: HudWindow::new(mtm),
        menu: Menu::new(mtm),
        shield: Shield::new(mtm),
        tour: TourWindow::new(mtm),
        welcome: Welcome::default(),
        slack: slack::start(),
        player: player::start(),
        art: art::start(),
        timer: Timer::default(),
        activity: RefCell::new(None),
    };
    APP.with(|cell| {
        let _ = cell.set(state);
    });
    if welcome::first_launch() {
        on_main(|app| welcome::open_once_placed(app, 20));
    } else {
        player::listen();
        post(Event::PickSource(settings.source));
    }

    // SAFETY: both names are constants AppKit defines.
    let (sleep, wake) = unsafe { (NSWorkspaceWillSleepNotification, NSWorkspaceDidWakeNotification) };
    // macOS holds the sleep back while this runs, for up to 30 s.
    observe(sleep, || {
        let (cleaned, wait) = channel();
        let done = Box::new(move || {
            let _ = cleaned.send(());
        });
        APP.with(|app| app.get().map(|app| app.slack.send(SlackMsg::Sleep(done))));
        wait.recv_timeout(Duration::from_secs(7)).ok();
    });
    // The trackpads stop reporting during sleep, and the song may have stopped while the clock ran on.
    observe(wake, || {
        touch::restart();
        APP.with(|app| app.get().map(|app| app.slack.send(SlackMsg::Wake)));
        post(Event::Woke);
    });

    app.run();
}

fn observe(name: &NSNotificationName, run: impl Fn() + 'static) {
    let block = RcBlock::new(move |_: NonNull<NSNotification>| run());
    // SAFETY: without a queue the block runs where NSWorkspace posts, which is the main thread.
    let _ = unsafe {
        NSWorkspace::sharedWorkspace().notificationCenter().addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
    };
}

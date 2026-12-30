use std::cell::{OnceCell, RefCell};

use logic::{
    gesture::{Action, GESTURES},
    slack::SlackReport,
    welcome::Input,
};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Sel},
    sel,
};
use objc2_app_kit::{
    NSAccessibility, NSAlert, NSAlertFirstButtonReturn, NSApplication, NSControlStateValueOff, NSControlStateValueOn, NSEventMask,
    NSEventModifierFlags, NSEventType, NSImage, NSMenu, NSMenuItem, NSSecureTextField, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength, NSView, NSWorkspace,
};
use objc2_foundation::{NSObject, NSRect, NSString, NSURL, ns_string};
use objc2_service_management::{SMAppService, SMAppServiceStatus};

use crate::{
    on_main,
    slack::{SlackMsg, Token},
    touch,
    ui::rect,
    welcome,
};

const STEPS: &str = "1. Click Create the Slack app, pick your workspace, click Create and Install, then Allow.\n\
2. In the app's settings on Slack, open OAuth & Permissions.\n\
3. Copy the User OAuth Token and paste it below.";
const WRONG: &str = "That does not look like a user token. It starts with xoxp-.";
/// A user token only: no bot user and no redirect, so pasting the token is the whole setup.
const MANIFEST: &str = r#"{"display_information":{"name":"SongBadge"},"oauth_config":{"scopes":{"user":["users.profile:read","users.profile:write","emoji:read"]}}}"#;

pub struct Menu {
    target: Retained<MenuTarget>,
}

struct State {
    item: OnceCell<Retained<NSStatusItem>>,
    slack: RefCell<SlackReport>,
    dialog: RefCell<Option<(Retained<NSAlert>, Retained<NSSecureTextField>)>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = State]
    struct MenuTarget;

    impl MenuTarget {
        #[unsafe(method(clicked:))]
        fn clicked(&self, sender: Option<&NSView>) {
            // The scene would cover the player and the menu's windows.
            if crate::welcome_is_open() {
                return on_main(|app| welcome::input(app, Input::Skip));
            }
            let menu = NSApplication::sharedApplication(self.mtm()).currentEvent().is_some_and(|e| {
                e.r#type() == NSEventType::RightMouseUp || e.modifierFlags().contains(NSEventModifierFlags::Control)
            });
            if menu {
                return self.pop();
            }
            let under = sender.and_then(|s| s.window()).map_or(NSRect::ZERO, |w| w.frame());
            on_main(move |app| app.panel.toggle(under));
        }

        #[unsafe(method(connect:))]
        fn connect(&self, _sender: Option<&AnyObject>) {
            self.ask_for_token();
        }

        #[unsafe(method(disconnect:))]
        fn disconnect(&self, _sender: Option<&AnyObject>) {
            on_main(|app| drop(app.slack.send(SlackMsg::Disconnect)));
        }

        #[unsafe(method(checkToken:))]
        fn check_token(&self, _sender: Option<&AnyObject>) {
            let Some((alert, field)) = self.ivars().dialog.borrow().clone() else { return };
            if Token::parse(&field.stringValue().to_string()).is_some() {
                NSApplication::sharedApplication(self.mtm()).stopModalWithCode(NSAlertFirstButtonReturn);
            } else {
                alert.setInformativeText(&NSString::from_str(&format!("{STEPS}\n\n{WRONG}")));
                alert.layout();
            }
        }

        #[unsafe(method(createApp:))]
        fn create_app(&self, _sender: Option<&AnyObject>) {
            let link = format!("https://api.slack.com/apps?new_app=1&manifest_json={}", encode(MANIFEST));
            if let Some(url) = NSURL::URLWithString(&NSString::from_str(&link)) {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        }

        #[unsafe(method(login:))]
        fn login(&self, _sender: Option<&AnyObject>) {
            flip_login(self.mtm());
        }

        #[unsafe(method(allowGestures:))]
        fn allow_gestures(&self, _sender: Option<&AnyObject>) {
            touch::ask_permission();
        }

        #[unsafe(method(gesture:))]
        fn gesture(&self, sender: Option<&NSMenuItem>) {
            let Some(i) = sender.and_then(|s| usize::try_from(s.tag()).ok()) else { return };
            let rows = touch::rows();
            touch::set_rows(rows.with(i, !rows.has(i)));
        }

        #[unsafe(method(tour:))]
        fn tour(&self, _sender: Option<&AnyObject>) {
            on_main(|app| app.tour.open());
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }
    }
);

impl Menu {
    pub fn new(mtm: MainThreadMarker) -> Menu {
        let target = MenuTarget::alloc(mtm).set_ivars(State {
            item: OnceCell::new(),
            slack: RefCell::new(SlackReport::NotConnected),
            dialog: RefCell::new(None),
        });
        let target: Retained<MenuTarget> = unsafe { msg_send![super(target), init] };
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(mtm) {
            let image =
                NSImage::imageWithSystemSymbolName_accessibilityDescription(ns_string!("music.note"), Some(ns_string!("SongBadge")));
            if let Some(image) = &image {
                image.setTemplate(true);
            }
            button.setImage(image.as_deref());
            button.setAccessibilityLabel(Some(ns_string!("SongBadge")));
            let me: &AnyObject = &target;
            unsafe {
                button.setTarget(Some(me));
                button.setAction(Some(sel!(clicked:)));
            }
            button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
        }
        let _ = target.ivars().item.set(item);
        Menu { target }
    }

    pub fn slack_changed(&self, report: SlackReport) {
        *self.target.ivars().slack.borrow_mut() = report;
    }

    pub fn note_frame(&self) -> NSRect {
        let button = self.target.ivars().item.get().and_then(|item| item.button(self.target.mtm()));
        button.and_then(|b| b.window()).map_or(NSRect::ZERO, |w| w.frame())
    }

    pub fn target(&self) -> &AnyObject {
        &self.target
    }
}

impl MenuTarget {
    fn pop(&self) {
        let Some(item) = self.ivars().item.get() else { return };
        item.setMenu(Some(&self.build()));
        if let Some(button) = item.button(self.mtm()) {
            unsafe { button.performClick(None) };
        }
        item.setMenu(None);
    }

    fn build(&self) -> Retained<NSMenu> {
        let mtm = self.mtm();
        let me: &AnyObject = self;
        let add = |menu: &NSMenu, title: &str, action: Option<Sel>| {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), action, ns_string!(""))
            };
            if action.is_some() {
                unsafe { item.setTarget(Some(me)) };
            }
            menu.addItem(&item);
            item
        };
        let check = |on: bool| if on { NSControlStateValueOn } else { NSControlStateValueOff };

        let menu = NSMenu::new(mtm);
        let slack = self.ivars().slack.borrow().clone();
        add(&menu, &slack_line(&slack), None);
        add(&menu, "Connect Slack…", Some(sel!(connect:)));
        if slack != SlackReport::NotConnected {
            add(&menu, "Disconnect Slack", Some(sel!(disconnect:)));
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let login = add(&menu, "Start at login", Some(sel!(login:)));
        login.setState(check(unsafe { SMAppService::mainAppService().status() } == SMAppServiceStatus::Enabled));
        let gestures = NSMenu::new(mtm);
        if !touch::working() {
            add(&gestures, "Not working on this trackpad", None);
        }
        let (rows, trusted) = (touch::rows(), touch::trusted());
        for (i, gesture) in GESTURES.iter().enumerate() {
            let songs = gesture.action == Action::Tab && !trusted;
            let label = if songs { "Bottom edge: next or previous song" } else { gesture.label };
            let row = add(&gestures, label, Some(sel!(gesture:)));
            row.setTag(i as isize);
            row.setState(check(rows.has(i)));
        }
        if !trusted {
            gestures.addItem(&NSMenuItem::separatorItem(mtm));
            add(&gestures, "Switch tabs from the bottom edge (needs permission)…", Some(sel!(allowGestures:)));
        }
        let parent = add(&menu, "Trackpad gestures", None);
        menu.setSubmenu_forItem(Some(&gestures), &parent);
        add(&menu, "Gesture tour…", touch::working().then_some(sel!(tour:)));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        add(&menu, "Quit", Some(sel!(quit:)));
        menu
    }

    fn ask_for_token(&self) {
        let mtm = self.mtm();
        let alert = NSAlert::new(mtm);
        alert.setMessageText(ns_string!("Connect Slack"));
        alert.setInformativeText(&NSString::from_str(STEPS));
        let field = NSSecureTextField::initWithFrame(NSSecureTextField::alloc(mtm), rect(0.0, 0.0, 300.0, 24.0));
        field.setPlaceholderString(Some(&NSString::from_str("xoxp-…")));
        alert.setAccessoryView(Some(&field));
        // Our own targets, because the alert's would close it before the text is checked.
        let me: &AnyObject = self;
        for (title, action) in [("Connect", sel!(checkToken:)), ("Create the Slack app…", sel!(createApp:))] {
            let button = alert.addButtonWithTitle(&NSString::from_str(title));
            unsafe {
                button.setTarget(Some(me));
                button.setAction(Some(action));
            }
        }
        alert.addButtonWithTitle(ns_string!("Cancel"));
        alert.window().setInitialFirstResponder(Some(&field));
        *self.ivars().dialog.borrow_mut() = Some((alert.clone(), field.clone()));
        // The tour floats, and a dialog blocks its close button.
        on_main(|app| {
            app.tour.close();
            app.panel.close();
        });
        NSApplication::sharedApplication(mtm).activate();
        let answer = alert.runModal();
        *self.ivars().dialog.borrow_mut() = None;
        if answer == NSAlertFirstButtonReturn
            && let Some(token) = Token::parse(&field.stringValue().to_string())
        {
            on_main(move |app| drop(app.slack.send(SlackMsg::Connect(token))));
        }
    }
}

fn slack_line(report: &SlackReport) -> String {
    match report {
        SlackReport::NotConnected => "Slack: not connected".into(),
        SlackReport::Connected { name, .. } => format!("Slack: connected as {name}"),
        SlackReport::TheirStatus => "Slack: your own status is showing".into(),
        SlackReport::TheirPhoto => "Slack: you changed your photo, so album art is off".into(),
        SlackReport::BadToken => "Slack: the token was refused, connect again".into(),
        SlackReport::OldLogin => "Slack: the new token did not work, so the old one stays".into(),
        SlackReport::LostPhoto => "Slack: your saved photo is gone, please set it again".into(),
        SlackReport::StillConnected => "Slack: your photo is not back yet, try again when online".into(),
        SlackReport::Retrying => "Slack: something went wrong, trying again".into(),
    }
}

fn flip_login(mtm: MainThreadMarker) {
    let service = unsafe { SMAppService::mainAppService() };
    let on = unsafe { service.status() } == SMAppServiceStatus::Enabled;
    let done = unsafe { if on { service.unregisterAndReturnError() } else { service.registerAndReturnError() } };
    match done {
        Err(error) => tell(mtm, "Start at login did not change", &error.localizedDescription().to_string()),
        Ok(()) if unsafe { service.status() } == SMAppServiceStatus::RequiresApproval => {
            tell(mtm, "Allow SongBadge to start at login", "Turn it on in System Settings, under Login Items.");
            unsafe { SMAppService::openSystemSettingsLoginItems() };
        }
        Ok(()) => {}
    }
}

fn tell(mtm: MainThreadMarker, title: &str, text: &str) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(text));
    NSApplication::sharedApplication(mtm).activate();
    alert.runModal();
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_survives_a_url() {
        assert_eq!(encode(r#"{"a":["b c"]}"#), "%7B%22a%22%3A%5B%22b%20c%22%5D%7D");
        assert_eq!(encode("users.profile:read"), "users.profile%3Aread");
    }
}

use crate::{art, post, unix_now};
use logic::model::{Art, Event, SongNo};
use logic::slack::{
    Budget, Held, Kept, LINGER, Ledger, PhotoGoal, PhotoLedger, PhotoStep, Remote, SlackGoal, SlackReport, StatusLedger, StatusStep,
    plan_photo, plan_status,
};
use logic::source::{SOURCES, Source, SourceId};
use logic::status::{END, Emoji, Line, REST, STYLES, Style};
use objc2::rc::autoreleasepool;
use security_framework::passwords::{delete_generic_password, get_generic_password, set_generic_password};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use ureq::RequestBuilder;
use ureq::unversioned::multipart::{Form, Part};

const SERVICE: &str = "SongBadge";
const ACCOUNT: &str = "slack";
/// `errSecItemNotFound`.
const NOT_IN_KEYCHAIN: i32 = -25300;
/// Skips and duplicate events cost no write.
const SETTLE: Duration = Duration::from_millis(1500);
/// A pause shorter than this leaves the status and the cover up.
const PAUSE: Duration = Duration::from_secs(60);
/// While their own status is up, so that ours comes back after it.
const LOOK_AGAIN: Duration = Duration::from_secs(60);
const RETRIES: [u64; 3] = [5, 15, 60];
const _: () = assert!((PAUSE.as_secs() as i64) < LINGER);
const DAY: f64 = 86_400.0;

type Done = Box<dyn FnOnce() + Send>;

pub enum SlackMsg {
    Goal(SlackGoal),
    Connect(Token),
    Disconnect,
    Sleep(Done),
    Wake,
    Quit(Done),
}

pub struct Token(String);

impl Token {
    pub fn parse(pasted: &str) -> Option<Token> {
        let token = pasted.trim();
        (token.starts_with("xoxp-") && token.bytes().all(|b| b.is_ascii_graphic())).then(|| Token(token.to_string()))
    }
}

pub fn folder() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library/Application Support/SongBadge")
}

pub fn start() -> Sender<SlackMsg> {
    let (tx, rx) = channel();
    std::thread::spawn(move || slack_worker(rx));
    tx
}

fn slack_worker(rx: Receiver<SlackMsg>) {
    let saved = get_generic_password(SERVICE, ACCOUNT).ok().and_then(|t| String::from_utf8(t).ok());
    let mut worker = Worker::new(saved.as_deref().and_then(Token::parse));
    loop {
        let message = match worker.wake() {
            Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match rx.recv() {
                Ok(message) => Some(message),
                Err(_) => return,
            },
        };
        match message {
            Some(SlackMsg::Goal(goal)) => worker.set_goal(goal),
            Some(SlackMsg::Connect(token)) => worker.connect(token),
            Some(SlackMsg::Disconnect) => worker.disconnect(),
            Some(SlackMsg::Sleep(done)) => {
                worker.sleep();
                done();
            }
            Some(SlackMsg::Wake) => worker.wake_up(),
            Some(SlackMsg::Quit(done)) => {
                worker.sleep();
                return done();
            }
            None => {}
        }
        if worker.wake().is_some_and(|at| at <= Instant::now()) {
            autoreleasepool(|_| worker.step());
        }
    }
}

enum Fail {
    Retry,
    BadToken,
    Wait(Instant),
}

struct Me {
    team: String,
    user: String,
    name: String,
    emoji: Emoji,
    emoji_at: f64,
}

struct Worker {
    api: String,
    dir: PathBuf,
    token: Option<Token>,
    me: Option<Me>,
    unsaved: bool,
    ledger: Ledger,
    goal: SlackGoal,
    since: Instant,
    done: Option<SlackGoal>,
    not_before: Option<Instant>,
    look_again: Option<Instant>,
    failures: usize,
    budget: Budget,
    reported: SlackReport,
    /// Set before sleep and at quit. No request runs past it, and no pass starts until we wake up.
    deadline: Option<Instant>,
}

impl Worker {
    fn new(token: Option<Token>) -> Worker {
        Worker {
            api: "https://slack.com/api".into(),
            dir: folder(),
            token,
            me: None,
            unsaved: false,
            ledger: Ledger::default(),
            goal: SlackGoal::NOTHING,
            since: Instant::now(),
            done: None,
            not_before: None,
            look_again: None,
            failures: 0,
            budget: Budget::default(),
            reported: SlackReport::NotConnected,
            deadline: None,
        }
    }

    fn wake(&self) -> Option<Instant> {
        let finished = self.done.as_ref().is_some_and(|done| done.same(&self.goal));
        if self.token.is_none() || self.deadline.is_some() {
            return None;
        }
        if finished {
            return self.look_again;
        }
        let ours = &self.ledger.status;
        let up = ours.sending.is_some() || ours.confirmed.is_some() || matches!(self.ledger.photo, PhotoLedger::Ours(_));
        let settled = self.since + if up && self.goal.status.is_none() { PAUSE } else { SETTLE };
        Some(self.not_before.map_or(settled, |at| at.max(settled)))
    }

    fn set_goal(&mut self, goal: SlackGoal) {
        if !goal.same(&self.goal) {
            self.since = Instant::now();
            self.failures = 0;
        }
        self.goal = goal;
    }

    fn step(&mut self) {
        let goal = self.goal.clone();
        (self.done, self.not_before, self.look_again) = (None, None, None);
        let result = self.pass(&goal, Budget::NORMAL);
        match result {
            Ok(report) => {
                self.failures = 0;
                let waits = goal.status.is_some() && report == SlackReport::TheirStatus;
                self.look_again = waits.then(|| Instant::now() + LOOK_AGAIN);
                self.done = Some(goal);
                self.report(report);
            }
            Err(Fail::Retry) => {
                let seconds = RETRIES[self.failures.min(RETRIES.len() - 1)];
                self.failures += 1;
                self.not_before = Some(Instant::now() + Duration::from_secs(seconds));
                // These ask something of the user, so they stay on screen until a pass works.
                if !matches!(self.reported, SlackReport::TheirPhoto | SlackReport::LostPhoto | SlackReport::StillConnected) {
                    self.report(SlackReport::Retrying);
                }
            }
            Err(Fail::BadToken) => {
                self.token = None;
                self.me = None;
                self.report(SlackReport::BadToken);
            }
            Err(Fail::Wait(at)) => self.not_before = Some(at),
        }
    }

    fn fresh(&self, token: Option<Token>) -> Worker {
        let (api, dir) = (self.api.clone(), self.dir.clone());
        let (goal, reported) = (self.goal.clone(), self.reported.clone());
        Worker { api, dir, goal, reported, budget: self.budget.clone(), ..Worker::new(token) }
    }

    fn connect(&mut self, token: Token) {
        let mut new = self.fresh(Some(token));
        if self.token.is_some() {
            if new.sign_in().is_err() {
                return self.report(SlackReport::OldLogin);
            }
            if !self.may_leave() {
                return self.report(SlackReport::StillConnected);
            }
            // It may be the same account, and the clean-up changed its record.
            new.me = None;
        }
        new.unsaved = true;
        *self = new;
        self.step();
    }

    fn disconnect(&mut self) {
        if !self.may_leave() {
            return self.report(SlackReport::StillConnected);
        }
        // macOS can refuse, for example while the Keychain is locked, and then the token is still saved.
        if delete_generic_password(SERVICE, ACCOUNT).is_err_and(|e| e.code() != NOT_IN_KEYCHAIN) {
            return;
        }
        *self = self.fresh(None);
        self.report(SlackReport::NotConnected);
    }

    /// False while our cover is or may be on their photo: only this token can take it down.
    fn may_leave(&mut self) -> bool {
        let failed = matches!(self.clean_up(), Err(Fail::Retry | Fail::Wait(_)));
        !failed || self.me.is_some() && !matches!(self.ledger.photo, PhotoLedger::Ours(_))
    }

    fn sleep(&mut self) {
        self.deadline = Some(Instant::now() + Duration::from_secs(5));
        self.clean_up().ok();
    }

    fn wake_up(&mut self) {
        self.deadline = None;
        self.since = Instant::now();
    }

    fn clean_up(&mut self) -> Result<(), Fail> {
        if self.token.is_none() {
            return Ok(());
        }
        self.done = None;
        self.pass(&SlackGoal::NOTHING, Budget::AT_QUIT).map(drop)
    }

    fn pass(&mut self, goal: &SlackGoal, limit: usize) -> Result<SlackReport, Fail> {
        if self.me.is_none() {
            self.sign_in()?;
        }
        if self.me.as_ref().is_some_and(|me| unix_now() - me.emoji_at > DAY) {
            self.refresh_emoji()?;
        }
        let profile = self.read("users.profile.get")?["profile"].clone();
        if let (Some(me), Some(name)) = (&mut self.me, display_name(&profile)) {
            me.name = name;
        }
        let remote = remote(&profile);
        // Both always run: a status that fails must not keep our cover on their photo.
        let status = self.sync_status(goal, &remote, limit);
        let photo = self.sync_photo(goal, &profile, &remote, limit);
        if let (Err(_), Ok(Some(left))) = (&status, &photo) {
            self.report(left.clone());
        }
        let status = status?;
        Ok(photo?.or(status).unwrap_or_else(|| self.connected()))
    }

    fn sync_status(&mut self, goal: &SlackGoal, remote: &Remote, limit: usize) -> Result<Option<SlackReport>, Fail> {
        match (plan_status(goal.status.as_ref(), remote, &self.ledger.status), &goal.status) {
            (StatusStep::Write, Some(status)) => {
                self.take(limit)?;
                // An earlier send whose reply got lost is what Slack shows now, so it is still ours.
                if let Some(line) = self.ledger.status.sending.take_if(|line| remote.line.same(line)) {
                    self.ledger.status.confirmed = Some(line);
                }
                self.ledger.status.sending = Some(status.line.clone());
                self.save()?;
                self.set_status(&status.line, status.expires)?;
                self.ledger.status.confirmed = self.ledger.status.sending.take();
                self.save()?;
            }
            (StatusStep::Clear, _) => {
                self.take(limit)?;
                self.set_status(&Line { text: String::new(), emoji: String::new() }, 0)?;
                self.ledger.status = StatusLedger::default();
                self.save()?;
            }
            (StatusStep::TheirsNow, _) => return Ok(Some(SlackReport::TheirStatus)),
            _ => {}
        }
        Ok(None)
    }

    fn sync_photo(&mut self, goal: &SlackGoal, profile: &Value, remote: &Remote, limit: usize) -> Result<Option<SlackReport>, Fail> {
        if let PhotoLedger::Ours(held) = &mut self.ledger.photo
            && held.ours.is_none()
            && held.before != remote.avatar
        {
            if held.restoring {
                self.ledger.photo = PhotoLedger::default();
            } else {
                held.ours = Some(remote.avatar.clone());
            }
            self.save()?;
        }
        let step = plan_photo(&goal.photo, remote, &self.ledger.photo);
        let left = match (&step, &goal.photo) {
            (PhotoStep::Show, PhotoGoal::Cover(song, source, art)) => {
                self.take(limit)?;
                self.show(*song, *source, art, profile, remote)?
            }
            (PhotoStep::Restore, _) => {
                self.take(limit)?;
                self.restore(remote)?
            }
            (PhotoStep::TheirsNow, _) => Some(SlackReport::TheirPhoto),
            _ => None,
        };
        if left.is_some() {
            self.ledger.photo = PhotoLedger::default();
            self.save()?;
        }
        Ok(left)
    }

    fn connected(&self) -> SlackReport {
        match &self.me {
            Some(me) => SlackReport::Connected { name: me.name.clone(), emoji: me.emoji.clone() },
            None => SlackReport::NotConnected,
        }
    }

    fn show(&mut self, song: SongNo, source: SourceId, art: &Art, profile: &Value, remote: &Remote) -> Result<Option<SlackReport>, Fail> {
        if let PhotoLedger::Theirs { kept } = &self.ledger.photo {
            let same = kept.as_ref().is_some_and(|k| k.hash == remote.avatar) && self.original()?.is_some();
            if !same && !self.save_original(profile)? {
                return Ok(None);
            }
        }
        let Some(face) = self.original()? else { return Ok(Some(SlackReport::LostPhoto)) };
        let Ok(photo) = art::profile_photo(&art.encoded, &face, source) else { return Ok(None) };
        self.swap(&photo, remote, false)?;
        if let PhotoLedger::Ours(held) = &mut self.ledger.photo {
            held.up = Some(song);
        }
        let hash = self.avatar()?;
        if let PhotoLedger::Ours(held) = &mut self.ledger.photo {
            if held.before == hash {
                // Slack still names the photo from before the upload. The next pass learns the name of ours.
                return Err(Fail::Retry);
            }
            held.ours = Some(hash);
            self.save()?;
        }
        Ok(None)
    }

    fn restore(&mut self, remote: &Remote) -> Result<Option<SlackReport>, Fail> {
        let Some(original) = self.original()? else { return Ok(Some(SlackReport::LostPhoto)) };
        self.swap(&original, remote, true)?;
        let hash = self.avatar()?;
        self.ledger.photo = PhotoLedger::Theirs { kept: Some(Kept { hash }) };
        self.save()?;
        Ok(None)
    }

    /// The record is on disk before the upload, so no crash or lost reply can hide who the photo belongs to.
    fn swap(&mut self, photo: &[u8], remote: &Remote, restoring: bool) -> Result<(), Fail> {
        self.ledger.photo = PhotoLedger::Ours(Held { before: remote.avatar.clone(), restoring, ours: None, up: None });
        self.save()?;
        self.set_photo(photo)
    }

    fn original(&self) -> Result<Option<Vec<u8>>, Fail> {
        read_file(&self.file("-photo")?)
    }

    /// False if Slack has no photo we could put back.
    fn save_original(&self, profile: &Value) -> Result<bool, Fail> {
        // The square people see comes first. The original may be uncropped.
        let urls = ["image_1024", "image_original", "image_512"].map(|key| profile[key].as_str());
        let Some(url) = urls.into_iter().flatten().find(|url| allowed(url) || url.starts_with(&self.api)) else { return Ok(false) };
        let photo = art::fetch(url, 20 << 20).map_err(|_| Fail::Retry)?;
        let Ok(photo) = art::fit_for_slack(photo) else { return Ok(false) };
        write_private(&self.file("-photo")?, &photo).map_err(|_| Fail::Retry)?;
        Ok(true)
    }

    fn sign_in(&mut self) -> Result<(), Fail> {
        let auth = self.read("auth.test")?;
        let id = |key: &str| auth[key].as_str().unwrap_or_default().chars().filter(char::is_ascii_alphanumeric).collect::<String>();
        let (team, user) = (id("team_id"), id("user_id"));
        if team.is_empty() || user.is_empty() {
            return Err(Fail::Retry);
        }
        let name = auth["user"].as_str().unwrap_or_default().to_string();
        let me = Me { team, user, name, emoji: Emoji::new(), emoji_at: 0.0 };
        self.me = Some(me);
        let result = self.load().and_then(|()| self.refresh_emoji());
        if result.is_err() {
            self.me = None;
        } else if let Some(token) = self.token.as_ref().filter(|_| self.unsaved && !cfg!(test)) {
            set_generic_password(SERVICE, ACCOUNT, token.0.as_bytes()).ok();
            self.unsaved = false;
        }
        result
    }

    /// An unreadable record is an error, because without it our own cover would pass for their photo.
    fn load(&mut self) -> Result<(), Fail> {
        self.ledger = match read_file(&self.file(".json")?)? {
            Some(bytes) => serde_json::from_slice(&bytes).map_err(|_| Fail::Retry)?,
            None => Ledger::default(),
        };
        Ok(())
    }

    fn refresh_emoji(&mut self) -> Result<(), Fail> {
        let list = self.read("emoji.list")?;
        let have = |name: &&str| list["emoji"].get(name.trim_matches(':')).is_some();
        let emoji: Emoji = wanted().filter(have).map(String::from).collect();
        if let Some(me) = &mut self.me {
            me.emoji = emoji;
            me.emoji_at = unix_now();
        }
        // Before any write, because Slack refuses a status with an emoji it no longer has.
        self.report(self.connected());
        Ok(())
    }

    fn take(&mut self, limit: usize) -> Result<(), Fail> {
        let now = unix_now();
        self.budget.take(limit, now).map_err(|when| Fail::Wait(Instant::now() + Duration::from_secs_f64((when - now).max(0.0))))
    }

    fn save(&self) -> Result<(), Fail> {
        let bytes = serde_json::to_vec(&self.ledger).map_err(|_| Fail::Retry)?;
        write_private(&self.file(".json")?, &bytes).map_err(|_| Fail::Retry)
    }

    fn report(&mut self, report: SlackReport) {
        if report != self.reported {
            self.reported = report.clone();
            post(Event::Slack(report));
        }
    }

    fn avatar(&self) -> Result<String, Fail> {
        Ok(self.read("users.profile.get")?["profile"]["avatar_hash"].as_str().unwrap_or_default().to_string())
    }

    fn set_status(&self, line: &Line, expires: i64) -> Result<(), Fail> {
        let profile = json!({ "profile": { "status_text": line.text, "status_emoji": line.emoji, "status_expiration": expires } });
        answer(self.authorize(art::agent().post(self.url("users.profile.set")))?.send_json(profile)).map(drop)
    }

    fn set_photo(&self, image: &[u8]) -> Result<(), Fail> {
        let (name, mime) = kind(image);
        let part = Part::bytes(image).file_name(name).mime_str(mime).map_err(|_| Fail::Retry)?;
        let form = Form::new().part("image", part);
        answer(self.authorize(art::agent().post(self.url("users.setPhoto")))?.send(form)).map(drop)
    }

    fn read(&self, method: &str) -> Result<Value, Fail> {
        answer(self.authorize(art::agent().get(self.url(method)))?.call())
    }

    fn url(&self, method: &str) -> String {
        format!("{}/{method}", self.api)
    }

    fn file(&self, suffix: &str) -> Result<PathBuf, Fail> {
        let me = self.me.as_ref().ok_or(Fail::Retry)?;
        Ok(self.dir.join(format!("slack-{}-{}{suffix}", me.team, me.user)))
    }

    fn authorize<B>(&self, request: RequestBuilder<B>) -> Result<RequestBuilder<B>, Fail> {
        let token = self.token.as_ref().ok_or(Fail::BadToken)?;
        let timeout = match self.deadline {
            Some(at) => at.checked_duration_since(Instant::now()).ok_or(Fail::Retry)?,
            None => Duration::from_secs(10),
        };
        Ok(request
            .header("Authorization", format!("Bearer {}", token.0))
            .config()
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            .build())
    }
}

fn answer(sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value, Fail> {
    let mut response = sent.map_err(|_| Fail::Retry)?;
    let wait = |seconds: u64| Fail::Wait(Instant::now() + Duration::from_secs(seconds.clamp(1, 3600)));
    if response.status() == 429 {
        let after = response.headers().get("retry-after").and_then(|v| v.to_str().ok()?.trim().parse().ok());
        return Err(wait(after.unwrap_or(60)));
    }
    let body: Value = response.body_mut().read_json().map_err(|_| Fail::Retry)?;
    if body["ok"].as_bool() == Some(true) {
        return Ok(body);
    }
    match body["error"].as_str().unwrap_or_default() {
        "invalid_auth" | "token_revoked" | "account_inactive" | "missing_scope" => Err(Fail::BadToken),
        "ratelimited" => Err(wait(60)),
        _ => Err(Fail::Retry),
    }
}

fn allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return false;
    }
    let host = authority.split(':').next().unwrap_or_default().to_ascii_lowercase();
    ["slack-edge.com", "slack.com", "gravatar.com"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

fn kind(image: &[u8]) -> (&'static str, &'static str) {
    if image.starts_with(b"\x89PNG") {
        ("photo.png", "image/png")
    } else if image.starts_with(b"GIF8") {
        ("photo.gif", "image/gif")
    } else {
        ("photo.jpg", "image/jpeg")
    }
}

fn remote(profile: &Value) -> Remote {
    let text = |key: &str| profile[key].as_str().unwrap_or_default().to_string();
    Remote {
        line: Line { text: text("status_text"), emoji: text("status_emoji") },
        expires: profile["status_expiration"].as_i64().unwrap_or(0),
        avatar: text("avatar_hash"),
    }
}

fn display_name(profile: &Value) -> Option<String> {
    ["display_name", "real_name"].iter().filter_map(|k| profile[*k].as_str()).find(|n| !n.is_empty()).map(String::from)
}

fn wanted() -> impl Iterator<Item = &'static str> {
    let (sources, styles): (&'static [Source], &'static [Style]) = (&SOURCES, &STYLES);
    let sources = sources.iter().flat_map(|s| std::iter::once(s.emoji).chain(s.bar));
    sources.chain(styles.iter().filter_map(|s| s.emoji)).chain([REST, END])
}

fn read_file(path: &Path) -> Result<Option<Vec<u8>>, Fail> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(Fail::Retry),
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension("tmp");
    let mut file = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod fake;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_trimmed_and_checked() {
        let token = Token::parse("  xoxp-123-abc\n").expect("a user token");
        assert_eq!(token.0, "xoxp-123-abc");
        assert!(Token::parse("xoxb-123").is_none());
        assert!(Token::parse("xoxp-12 3").is_none());
        assert!(Token::parse("").is_none());
    }

    #[test]
    fn slack_cannot_make_us_wait_forever() {
        let busy = ureq::http::Response::builder().status(429).header("retry-after", u64::MAX.to_string());
        let sent = busy.body(ureq::Body::builder().data("")).expect("a response");
        let Err(Fail::Wait(at)) = answer(Ok(sent)) else { panic!("it should wait") };
        assert!(at <= Instant::now() + Duration::from_secs(3600));
    }

    #[test]
    fn photos_come_only_from_slack_and_gravatar_over_https() {
        assert!(allowed("https://avatars.slack-edge.com/2024/abc_original.jpg"));
        assert!(allowed("https://secure.gravatar.com/avatar/abc?s=512"));
        assert!(allowed("https://files.slack.com/x.png"));
        assert!(!allowed("http://avatars.slack-edge.com/x.jpg"));
        assert!(!allowed("https://evil.com/avatars.slack-edge.com.jpg"));
        assert!(!allowed("https://notslack-edge.com/x.jpg"));
        assert!(!allowed("https://evil.com@avatars.slack-edge.com/x.jpg"));
        assert!(!allowed("https://slack.com.evil.com/x.jpg"));
    }

    #[test]
    fn the_emoji_list_names_every_custom_emoji() {
        let names: Vec<_> = wanted().collect();
        for name in [":applemusic-dark:", ":spotify:", ":am1:", ":sp3:", ":record:", ":b4:", ":b5:"] {
            assert!(names.contains(&name), "{name}");
        }
        assert!(names.iter().all(|n| n.starts_with(':') && n.ends_with(':')));
    }
}

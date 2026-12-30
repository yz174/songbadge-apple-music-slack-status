use super::*;
use logic::slack::Status;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};

enum Fault {
    Refuse,
    LoseReply,
}

#[derive(Default)]
struct Fake {
    base: String,
    text: String,
    emoji: String,
    expires: i64,
    photo: Vec<u8>,
    hash: u32,
    /// Slack names the old photo in the first read after an upload.
    slow: bool,
    old_hash: Option<u32>,
    limited: bool,
    down: bool,
    revoked: bool,
    /// Taken in order: the next call to this path goes wrong like this, or not at all.
    faults: VecDeque<(&'static str, Option<Fault>)>,
    log: Vec<&'static str>,
}

impl Fake {
    fn answer(&mut self, path: &str, body: &[u8]) -> (&'static str, Vec<u8>) {
        let fault = self.faults.pop_front_if(|(next, _)| *next == path).and_then(|(_, fault)| fault);
        let answer = if matches!(fault, Some(Fault::Refuse)) { None } else { Some(self.apply(path, body)) };
        answer.filter(|_| fault.is_none()).unwrap_or(("503 Service Unavailable", vec![]))
    }

    fn apply(&mut self, path: &str, body: &[u8]) -> (&'static str, Vec<u8>) {
        let ok = |v: Value| ("200 OK", v.to_string().into_bytes());
        if path == "/api/me.jpg" {
            return ("200 OK", self.photo.clone());
        }
        if self.down {
            return ("503 Service Unavailable", vec![]);
        }
        if self.revoked {
            return ok(json!({ "ok": false, "error": "token_revoked" }));
        }
        match path {
            "/api/auth.test" => ok(json!({ "ok": true, "team_id": "T1", "user_id": "U1", "user": "me" })),
            "/api/emoji.list" => ok(json!({ "ok": true, "emoji": { "am1": "url", "not-ours": "url" } })),
            "/api/users.profile.get" => ok(json!({ "ok": true, "profile": {
                "display_name": "Me",
                "status_text": self.text.replace('&', "&amp;"),
                "status_emoji": self.emoji,
                "status_expiration": self.expires,
                "avatar_hash": self.old_hash.take().unwrap_or(self.hash).to_string(),
                "image_original": format!("{}/me.jpg", self.base),
            } })),
            "/api/users.profile.set" if self.limited => ("429 Too Many Requests\r\nRetry-After: 7", vec![]),
            "/api/users.profile.set" => {
                let sent: Value = serde_json::from_slice(body).expect("json");
                self.text = sent["profile"]["status_text"].as_str().expect("text").into();
                self.emoji = sent["profile"]["status_emoji"].as_str().expect("emoji").into();
                self.expires = sent["profile"]["status_expiration"].as_i64().expect("an end");
                self.log.push(if self.text.is_empty() { "clear" } else { "status" });
                ok(json!({ "ok": true }))
            }
            "/api/users.setPhoto" => {
                let start = body.windows(4).position(|w| w == b"\r\n\r\n").expect("a part") + 4;
                let end = body.windows(4).rposition(|w| w == b"\r\n--").expect("an end");
                self.photo = body[start..end].to_vec();
                self.old_hash = self.slow.then_some(self.hash);
                self.hash += 1;
                self.log.push("photo");
                ok(json!({ "ok": true }))
            }
            other => panic!("not a call this app makes: {other}"),
        }
    }
}

fn exchange(mut stream: TcpStream, fake: &Mutex<Fake>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut lines = vec![];
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if line.trim().is_empty() {
            break;
        }
        lines.push(line);
    }
    let length = lines.iter().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse().ok());
    let mut body = vec![0; length.unwrap_or(0)];
    reader.read_exact(&mut body)?;
    let path = lines[0].split(' ').nth(1).unwrap_or_default();
    let (status, answer) = fake.lock().expect("no panic in the fake").answer(path, &body);
    write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", answer.len())?;
    stream.write_all(&answer)
}

struct Stage {
    fake: Arc<Mutex<Fake>>,
    dir: PathBuf,
    art: Arc<Art>,
}

impl Stage {
    fn new(name: &str) -> Stage {
        let fixture = |name: &str| fs::read(format!("{}/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).expect("a fixture");
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let base = format!("http://{}/api", listener.local_addr().expect("an address"));
        let fake = Arc::new(Mutex::new(Fake { base, photo: fixture("face.jpg"), ..Fake::default() }));
        let served = fake.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                exchange(stream, &served).ok();
            }
        });
        let dir = std::env::temp_dir().join(format!("songbadge-{name}-{}", std::process::id()));
        Stage { fake, dir, art: Arc::new(art::build(fixture("tide.jpg")).expect("a cover")) }
    }
    fn slack(&self) -> MutexGuard<'_, Fake> {
        self.fake.lock().expect("no panic in the fake")
    }
    fn log(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.slack().log)
    }
    fn sign_in(&self) -> Worker {
        let api = self.slack().base.clone();
        Worker { api, dir: self.dir.clone(), ..Worker::new(Token::parse("xoxp-not-a-real-token")) }
    }
    fn saved(&self) -> Vec<u8> {
        fs::read(self.dir.join("slack-T1-U1-photo")).expect("the saved original")
    }
    fn goal(&self, song: u32, title: &str) -> SlackGoal {
        let line = Line { text: format!("{title} by Salt & Pine"), emoji: ":musical_note:".into() };
        let status = Some(Status { line, expires: 2_000_000_000 });
        SlackGoal { status, photo: PhotoGoal::Cover(song, SourceId::AppleMusic, self.art.clone()) }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.dir).ok();
    }
}

#[test]
fn their_status_and_photo_survive() {
    let stage = Stage::new("survive");
    let (slack, log, sign_in) = (|| stage.slack(), || stage.log(), || stage.sign_in());
    let goal = |song, title| stage.goal(song, title);

    let mut worker = sign_in();
    assert!(matches!(worker.pass(&goal(1, "One"), 8), Ok(SlackReport::Connected { .. })));
    assert_eq!(log(), ["status", "photo"]);
    let original = stage.saved();

    worker.pass(&goal(1, "One"), 8).ok();
    assert!(log().is_empty(), "nothing changed, so nothing is written, even though Slack escapes the &");

    let mut again = goal(1, "One");
    again.status.as_mut().expect("a status").expires += 90;
    worker.pass(&again, 8).ok();
    assert_eq!(log(), ["status"], "a jump back moves the end, or Slack clears the status mid-song");
    assert_eq!(slack().expires, 2_000_000_090);

    worker.pass(&SlackGoal::NOTHING, 8).ok();
    assert_eq!(log(), ["clear", "photo"]);
    assert!(slack().photo == original, "a pause puts the original back");

    worker.pass(&goal(2, "Two"), 8).ok();
    assert!(slack().photo != original);
    drop(worker);
    log();
    let mut worker = sign_in();
    worker.pass(&SlackGoal::NOTHING, 8).ok();
    assert_eq!(log(), ["clear", "photo"]);
    assert!(slack().photo == original, "the next launch after a crash puts the original back");

    slack().text = "In a meeting".into();
    assert!(matches!(worker.pass(&goal(3, "Three"), 8), Ok(SlackReport::TheirStatus)));
    assert_eq!(slack().text, "In a meeting");
    log();

    slack().photo = b"a new photo".to_vec();
    slack().hash += 1;
    assert!(matches!(worker.pass(&SlackGoal::NOTHING, 10), Ok(SlackReport::TheirPhoto)));
    assert!(log().is_empty());
    assert_eq!(slack().photo, b"a new photo");

    slack().text.clear();
    slack().emoji.clear();
    slack().limited = true;
    worker.budget = Budget::default();
    let mut words = goal(4, "Four");
    words.photo = PhotoGoal::Theirs;
    assert!(matches!(worker.pass(&words, 8), Err(Fail::Wait(_))));
    slack().limited = false;
    worker.pass(&words, 8).ok();
    worker.sleep();
    assert_eq!(log(), ["status", "clear"]);

    slack().down = true;
    let mut worker = sign_in();
    worker.set_goal(words.clone());
    for _ in 0..6 {
        worker.step();
    }
    assert!(worker.wake().is_some(), "a long outage must not end the retries");
    slack().down = false;
    worker.step();
    assert_eq!(log(), ["status"]);

    worker.set_goal(SlackGoal::NOTHING);
    let left = worker.wake().expect("a clear is planned").saturating_duration_since(Instant::now());
    assert!(left > Duration::from_secs(50), "a short pause must not take the status down, {left:?}");
    let mut later = words.clone();
    later.status.as_mut().expect("a status").expires += 30;
    worker.set_goal(later);
    worker.step();
    assert_eq!(log(), ["status"], "playing again only moves the end");

    slack().revoked = true;
    assert!(matches!(sign_in().pass(&SlackGoal::NOTHING, 8), Err(Fail::BadToken)));
}

#[test]
fn a_restore_with_a_lost_reply_is_not_their_new_photo() {
    let stage = Stage::new("restore");
    let mut worker = stage.sign_in();
    worker.pass(&stage.goal(1, "One"), 8).ok();
    stage.slack().faults.push_back(("/api/users.setPhoto", Some(Fault::LoseReply)));
    assert!(worker.pass(&SlackGoal::NOTHING, 8).is_err());
    assert!(matches!(worker.pass(&SlackGoal::NOTHING, 8), Ok(SlackReport::Connected { .. })), "the app moved the photo itself");
    assert!(stage.slack().photo == stage.saved());
}

#[test]
fn a_status_with_a_lost_reply_is_still_ours() {
    let stage = Stage::new("lost-status");
    let mut worker = stage.sign_in();
    let words = |title| SlackGoal { photo: PhotoGoal::Theirs, ..stage.goal(1, title) };
    let set = "/api/users.profile.set";
    stage.slack().faults.extend([(set, Some(Fault::LoseReply)), (set, Some(Fault::Refuse))]);
    assert!(worker.pass(&words("One"), 8).is_err());
    assert!(worker.pass(&words("Two"), 8).is_err());
    assert_eq!(stage.slack().text, "One by Salt & Pine");
    assert!(matches!(worker.pass(&words("Three"), 8), Ok(SlackReport::Connected { .. })), "One is ours, not theirs");
    assert_eq!(stage.slack().text, "Three by Salt & Pine");
}

#[test]
fn a_failed_upload_is_tried_again() {
    let stage = Stage::new("upload");
    let mut worker = stage.sign_in();
    stage.slack().faults.push_back(("/api/users.setPhoto", Some(Fault::Refuse)));
    assert!(worker.pass(&stage.goal(1, "One"), 8).is_err());
    stage.log();
    worker.pass(&stage.goal(1, "One"), 8).ok();
    assert_eq!(stage.log(), ["photo"]);
}

#[test]
fn their_new_photo_is_seen_after_a_lost_hash() {
    let stage = Stage::new("lost-hash");
    let mut worker = stage.sign_in();
    stage.slack().faults.extend([("/api/users.setPhoto", None), ("/api/users.profile.get", Some(Fault::Refuse))]);
    assert!(worker.pass(&stage.goal(1, "One"), 8).is_err());
    worker.pass(&stage.goal(1, "One"), 8).ok();
    stage.slack().photo = b"a new photo".to_vec();
    stage.slack().hash += 1;
    assert!(matches!(worker.pass(&stage.goal(2, "Two"), 8), Ok(SlackReport::TheirPhoto)));
    assert_eq!(stage.slack().photo, b"a new photo");
}

#[test]
fn a_new_launch_does_not_trust_the_old_song_number() {
    let stage = Stage::new("song-number");
    stage.sign_in().pass(&stage.goal(2, "One"), 8).ok();
    stage.log();
    stage.sign_in().pass(&stage.goal(2, "Another"), 8).ok();
    assert_eq!(stage.log(), ["status", "photo"], "both launches call their first song 2");
}

#[test]
fn an_unreadable_record_never_costs_the_saved_photo() {
    let stage = Stage::new("record");
    stage.sign_in().pass(&stage.goal(1, "One"), 8).ok();
    let original = stage.saved();
    fs::write(stage.dir.join("slack-T1-U1.json"), "{").expect("a broken record");
    stage.sign_in().pass(&stage.goal(1, "One"), 8).ok();
    assert!(stage.saved() == original, "our own cover was saved over their photo");
}

#[test]
fn a_new_emoji_list_is_reported_before_a_write_that_fails() {
    let stage = Stage::new("emoji");
    let mut worker = stage.sign_in();
    stage.slack().faults.push_back(("/api/users.profile.set", Some(Fault::Refuse)));
    assert!(worker.pass(&stage.goal(1, "One"), 8).is_err());
    assert!(matches!(&worker.reported, SlackReport::Connected { emoji, .. } if emoji.contains(":am1:")));
}

#[test]
fn a_lost_original_is_said_and_nothing_is_uploaded() {
    let stage = Stage::new("gone");
    let mut worker = stage.sign_in();
    worker.pass(&stage.goal(1, "One"), 8).ok();
    stage.log();
    fs::remove_file(stage.dir.join("slack-T1-U1-photo")).expect("a saved original");
    assert!(matches!(worker.pass(&SlackGoal::NOTHING, 8), Ok(SlackReport::LostPhoto)));
    assert_eq!(stage.log(), ["clear"]);
}

#[test]
fn sleep_cleans_up_and_waits_for_the_wake() {
    let stage = Stage::new("sleep");
    let mut worker = stage.sign_in();
    worker.set_goal(stage.goal(1, "One"));
    worker.step();
    stage.log();
    worker.sleep();
    assert_eq!(stage.log(), ["clear", "photo"]);
    assert!(stage.slack().photo == stage.saved());
    worker.set_goal(stage.goal(2, "Two"));
    assert!(worker.wake().is_none(), "a late event must not put the cover back during sleep");
    worker.wake_up();
    assert!(worker.wake().is_some());
    worker.step();
    assert_eq!(stage.log(), ["status", "photo"]);
}

#[test]
fn no_leaving_while_our_cover_is_up() {
    let stage = Stage::new("leave");
    let mut worker = stage.sign_in();
    worker.pass(&stage.goal(1, "One"), 8).ok();
    stage.slack().down = true;
    assert!(!worker.may_leave());
    stage.slack().down = false;
    assert!(worker.may_leave());
    assert!(stage.slack().photo == stage.saved());
}

#[test]
fn a_short_pause_keeps_the_status_even_if_the_photo_failed() {
    let stage = Stage::new("pause");
    let mut worker = stage.sign_in();
    stage.slack().faults.push_back(("/api/users.setPhoto", Some(Fault::Refuse)));
    worker.set_goal(stage.goal(1, "One"));
    worker.step();
    assert_eq!(stage.log(), ["status"]);
    worker.set_goal(SlackGoal::NOTHING);
    let left = worker.wake().expect("a clear is planned").saturating_duration_since(Instant::now());
    assert!(left > Duration::from_secs(50), "{left:?}");
}

#[test]
fn ours_comes_back_when_their_status_ends() {
    let stage = Stage::new("theirs");
    let mut worker = stage.sign_in();
    stage.slack().text = "In a meeting".into();
    let radio = SlackGoal { photo: PhotoGoal::Theirs, ..stage.goal(1, "Radio") };
    worker.set_goal(radio.clone());
    worker.step();
    assert!(worker.wake().is_some(), "radio never changes its goal, so nothing else would look again");
    worker.set_goal(stage.goal(2, "Two"));
    let soon = worker.wake().expect("a new song").saturating_duration_since(Instant::now());
    assert!(soon < Duration::from_secs(5), "its cover does not wait for their status: {soon:?}");
    worker.set_goal(radio.clone());
    stage.slack().text.clear();
    worker.step();
    assert_eq!(stage.log(), ["status"]);
    assert!(worker.wake().is_none());

    stage.slack().text = "In a meeting".into();
    worker.set_goal(SlackGoal::NOTHING);
    worker.step();
    assert!(worker.wake().is_none(), "nothing plays, so there is nothing to wait for");
}

#[test]
fn a_failed_clear_does_not_keep_the_cover_up() {
    let stage = Stage::new("quit");
    let mut worker = stage.sign_in();
    worker.pass(&stage.goal(1, "One"), 8).ok();
    stage.slack().faults.push_back(("/api/users.profile.set", Some(Fault::Refuse)));
    worker.sleep();
    assert!(stage.slack().photo == stage.saved());
}

#[test]
fn a_pause_right_after_a_failure_still_clears() {
    let stage = Stage::new("failed-then-paused");
    let mut worker = stage.sign_in();
    worker.step();
    stage.slack().faults.push_back(("/api/users.profile.set", Some(Fault::LoseReply)));
    worker.set_goal(stage.goal(1, "One"));
    worker.step();
    worker.set_goal(SlackGoal::NOTHING);
    assert!(worker.wake().is_some(), "Slack shows our line, so a clear is due");
    worker.step();
    assert_eq!(stage.slack().text, "");
    assert!(stage.slack().photo == stage.saved());
}

#[test]
fn their_new_photo_is_seen_when_slack_names_ours_late() {
    let stage = Stage::new("slow");
    let mut worker = stage.sign_in();
    stage.slack().slow = true;
    worker.set_goal(stage.goal(1, "One"));
    worker.step();
    assert!(worker.wake().is_some(), "it still has to learn the name of our photo");
    worker.step();
    assert!(worker.wake().is_none());
    assert_eq!(stage.log(), ["status", "photo"]);
    stage.slack().photo = b"a new photo".to_vec();
    stage.slack().hash += 1;
    worker.set_goal(SlackGoal::NOTHING);
    worker.step();
    assert_eq!(stage.log(), ["clear"]);
}

#[test]
fn looking_again_does_not_spin_when_offline() {
    let stage = Stage::new("spin");
    let mut worker = stage.sign_in();
    stage.slack().text = "In a meeting".into();
    worker.set_goal(SlackGoal { photo: PhotoGoal::Theirs, ..stage.goal(1, "Radio") });
    worker.step();
    worker.look_again = Some(Instant::now()); // 60 s went by
    stage.slack().down = true;
    let mut passes = 0;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(500) && worker.wake().is_some_and(|at| at <= Instant::now()) {
        worker.step();
        passes += 1;
    }
    assert!(passes <= 1, "{passes} passes in 0.5 s, the 5 s retry pause is ignored");
}

#[test]
fn looking_again_respects_a_rate_limit() {
    let stage = Stage::new("limit");
    let mut worker = stage.sign_in();
    stage.slack().text = "In a meeting".into();
    worker.set_goal(SlackGoal { photo: PhotoGoal::Theirs, ..stage.goal(1, "Radio") });
    worker.step();
    worker.look_again = Some(Instant::now());
    stage.slack().text.clear();
    stage.slack().limited = true;
    worker.step();
    assert!(worker.not_before.is_some());
    assert!(worker.wake().is_some_and(|at| at > Instant::now()), "asks again at once although Slack said wait 7 s");
}

#[test]
fn a_short_pause_keeps_the_cover_while_their_status_is_up() {
    let stage = Stage::new("short");
    let mut worker = stage.sign_in();
    stage.slack().text = "In a meeting".into();
    worker.set_goal(stage.goal(1, "One"));
    worker.step();
    assert_eq!(stage.log(), ["photo"]);
    worker.set_goal(SlackGoal::NOTHING);
    let left = worker.wake().expect("planned").saturating_duration_since(Instant::now());
    assert!(left > Duration::from_secs(50), "{left:?}");
}

#[test]
fn a_photo_they_set_after_we_quit_survives() {
    let stage = Stage::new("after-quit");
    let mut worker = stage.sign_in();
    worker.pass(&stage.goal(1, "One"), 8).ok();
    // The restore goes through, the 5 s end before the hash is read.
    stage.slack().faults.extend([("/api/users.setPhoto", None), ("/api/users.profile.get", Some(Fault::Refuse))]);
    worker.sleep();
    drop(worker);
    assert!(stage.slack().photo == stage.saved(), "their photo is back");
    stage.slack().photo = b"a new photo".to_vec();
    stage.slack().hash += 1;
    stage.sign_in().pass(&SlackGoal::NOTHING, 8).ok();
    assert!(stage.slack().photo == b"a new photo", "the next launch put the old photo over the new one");
}

#[test]
fn the_answer_to_a_failed_disconnect_stays_on_screen() {
    let stage = Stage::new("still");
    let mut worker = stage.sign_in();
    worker.set_goal(stage.goal(1, "One"));
    worker.step();
    worker.since = Instant::now() - Duration::from_secs(30);
    stage.slack().down = true;
    // The body of `disconnect`, without the keychain.
    assert!(!worker.may_leave());
    worker.report(SlackReport::StillConnected);
    // The end of the loop in `slack_worker`.
    if worker.wake().is_some_and(|at| at <= Instant::now()) {
        worker.step();
    }
    assert_eq!(worker.reported, SlackReport::StillConnected);
}

#[test]
fn no_new_login_while_our_cover_is_up() {
    let stage = Stage::new("switch");
    let mut worker = stage.sign_in();
    worker.set_goal(stage.goal(1, "One"));
    worker.step();
    let token = || Token::parse("xoxp-another-fake-token").expect("the right shape");
    stage.slack().faults.push_back(("/api/users.setPhoto", Some(Fault::Refuse)));
    worker.connect(token());
    assert_eq!(worker.reported, SlackReport::StillConnected);
    assert!(worker.token.as_ref().is_some_and(|t| t.0 != token().0), "only the old login can take our cover down");
    worker.connect(token());
    assert!(matches!(worker.reported, SlackReport::Connected { .. }));
    assert!(worker.token.as_ref().is_some_and(|t| t.0 == token().0));
}

#[test]
fn no_leaving_after_an_offline_launch_with_our_cover_up() {
    let stage = Stage::new("offline");
    stage.sign_in().pass(&stage.goal(1, "One"), 8).ok();
    stage.slack().down = true;
    let mut worker = stage.sign_in();
    worker.step();
    assert!(!worker.may_leave(), "the record on disk says our cover is up");
}

#[test]
fn going_back_a_song_after_a_failure_still_writes() {
    let stage = Stage::new("back");
    let mut worker = stage.sign_in();
    worker.set_goal(stage.goal(1, "One"));
    worker.step();
    stage.slack().faults.push_back(("/api/users.setPhoto", Some(Fault::Refuse)));
    worker.set_goal(stage.goal(2, "Two"));
    worker.step();
    worker.set_goal(stage.goal(1, "One"));
    assert!(worker.wake().is_some(), "Slack still says {:?}", stage.slack().text);
}

#[test]
fn the_photo_report_survives_a_failed_status() {
    let stage = Stage::new("report");
    let mut worker = stage.sign_in();
    worker.set_goal(stage.goal(1, "One"));
    worker.step();
    stage.slack().photo = b"a new photo".to_vec();
    stage.slack().hash += 1;
    stage.slack().faults.push_back(("/api/users.profile.set", Some(Fault::Refuse)));
    worker.set_goal(stage.goal(2, "Two"));
    worker.step();
    assert_eq!(worker.reported, SlackReport::TheirPhoto);
}

#[test]
fn our_cover_never_becomes_the_saved_original() {
    let stage = Stage::new("never-ours");
    let mut worker = stage.sign_in();
    worker.set_goal(stage.goal(1, "One"));
    worker.step();
    let cover = stage.slack().photo.clone();
    fs::remove_file(stage.dir.join("slack-T1-U1-photo")).expect("a saved original");
    stage.slack().faults.push_back(("/api/users.profile.set", Some(Fault::Refuse)));
    worker.set_goal(stage.goal(2, "Two"));
    worker.step();
    if worker.reported != SlackReport::LostPhoto {
        worker.step(); // the retry, with the switch still on
    }
    assert!(fs::read(stage.dir.join("slack-T1-U1-photo")).ok() != Some(cover), "our cover is now saved as their photo");
}

#[test]
fn a_clear_that_fails_while_they_change_their_photo_is_tried_again() {
    let stage = Stage::new("clear-again");
    let mut worker = stage.sign_in();
    worker.set_goal(stage.goal(1, "One"));
    worker.step();
    stage.slack().photo = b"a new photo".to_vec();
    stage.slack().hash += 1;
    stage.slack().faults.push_back(("/api/users.profile.set", Some(Fault::Refuse)));
    worker.set_goal(SlackGoal::NOTHING);
    worker.step();
    assert_eq!(worker.reported, SlackReport::TheirPhoto);
    assert!(worker.wake().is_some());
    worker.step();
    assert_eq!(stage.slack().text, "");
}

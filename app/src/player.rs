use crate::post;
use logic::model::{Event, PlayerCommand, PlayerError, Playing, Report, SongNo, Track};
use logic::source::{SOURCES, Source, SourceId};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::NSObject;
use objc2::{AnyThread, ClassType, Encoding, RefEncode, define_class, msg_send, sel};
use objc2_app_kit::{NSRunningApplication, NSWorkspace, NSWorkspaceOpenConfiguration};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventSendOptions, NSDictionary, NSDistributedNotificationCenter, NSNotification,
    NSNotificationSuspensionBehavior, NSNumber, NSString,
};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

type Desc = Retained<NSAppleEventDescriptor>;
type Job = (SourceId, SongNo, PlayerCommand);

define_class!(
    #[unsafe(super(NSObject))]
    struct Observer;

    impl Observer {
        #[unsafe(method(playerInfo:))]
        fn player_info(&self, note: &NSNotification) {
            let name = note.name().to_string();
            let Some(source) = SOURCES.iter().find(|s| s.notification == name) else { return };
            let Some(info) = note.userInfo() else { return };
            if let Some(report) = parse(source, &info) {
                post(Event::Player(source.id, report));
            }
        }
    }
);

/// DeliverImmediately, because AppKit suspends distributed notifications while the app is inactive.
pub fn listen() {
    let observer: Retained<Observer> = unsafe { msg_send![super(Observer::alloc().set_ivars(())), init] };
    let center = NSDistributedNotificationCenter::defaultCenter();
    for source in &SOURCES {
        let name = NSString::from_str(source.notification);
        unsafe {
            center.addObserver_selector_name_object_suspensionBehavior(
                &observer,
                sel!(playerInfo:),
                Some(&*name),
                None,
                NSNotificationSuspensionBehavior::DeliverImmediately,
            );
        }
    }
    // The center does not retain its observers.
    std::mem::forget(observer);
}

fn parse(source: &Source, info: &NSDictionary) -> Option<Report> {
    let get = |key: &str| info.objectForKey(&NSString::from_str(key));
    let text = |key: &str| get(key)?.downcast_ref::<NSString>().map(|s| s.to_string());
    let number = |key: &str| get(key)?.downcast_ref::<NSNumber>().map(|n| n.doubleValue());
    read(source, text, number)
}

fn read(source: &Source, text: impl Fn(&str) -> Option<String>, number: impl Fn(&str) -> Option<f64>) -> Option<Report> {
    let playing = match text("Player State")?.as_str() {
        "Playing" => Playing::Yes,
        "Paused" => Playing::Paused,
        "Stopped" => Playing::Stopped,
        _ => return None,
    };
    // Any program can send this notification, and an endless song would hang the app.
    let number = |key: &str| number(key).filter(|n| n.abs() < 1e9);
    let track = text("Name").filter(|t| !t.is_empty()).map(|title| Track {
        title,
        artist: text("Artist").unwrap_or_default(),
        album: text("Album").unwrap_or_default(),
        length: number(source.length_key).filter(|ms| *ms > 0.0).map(|ms| ms / 1000.0),
    });
    if track.is_none() && playing != Playing::Stopped {
        return None;
    }
    Some(Report { playing, track, position: number("Playback Position") })
}

pub fn start() -> Sender<Job> {
    let (tx, rx) = channel();
    std::thread::spawn(move || player_worker(rx));
    tx
}

fn player_worker(rx: Receiver<Job>) {
    let mut waiting = VecDeque::new();
    while let Some(job) = waiting.pop_front().or_else(|| rx.recv().ok()) {
        waiting.extend(rx.try_iter());
        if outdated(&job, &waiting) {
            continue;
        }
        let answer = autoreleasepool(|_| run(job));
        let plays = matches!(&answer, Some(Event::Everything(_, report)) if report.playing == Playing::Yes);
        waiting.extend(rx.try_iter());
        if let Some(answer) = answer.filter(|_| !outdated(&job, &waiting)) {
            post(answer);
        }
        // Players only announce changes, so one that was already playing has to be asked.
        let other = job.0.other();
        if job.2 == PlayerCommand::ReadAll
            && !plays
            && let Ok(report) = autoreleasepool(|_| permission(other, false).and_then(|()| read_all(other.row())))
        {
            post(Event::Player(other, report));
        }
    }
}

#[repr(C)]
struct AEDesc {
    _opaque: [u8; 0],
}

// SAFETY: this is the type code the runtime gives for aeDesc.
unsafe impl RefEncode for AEDesc {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct(
        "AEDesc",
        &[Encoding::UInt, Encoding::Pointer(&Encoding::Pointer(&Encoding::Struct("OpaqueAEDataStorageType", &[])))],
    ));
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn AEDeterminePermissionToAutomateTarget(target: *const AEDesc, class: u32, id: u32, ask: u8) -> i32;
}

/// With `ask` it can block until the user answers the macOS prompt.
fn permission(source: SourceId, ask: bool) -> Result<(), PlayerError> {
    let target = NSAppleEventDescriptor::descriptorWithBundleIdentifier(&NSString::from_str(source.row().bundle_id));
    let any = fcc(b"****");
    // SAFETY: the target keeps its AEDesc alive, and the call may run on any thread but the main one.
    let code = unsafe {
        let desc: *const AEDesc = msg_send![&*target, aeDesc];
        AEDeterminePermissionToAutomateTarget(desc, any, any, u8::from(ask))
    };
    if code == 0 { Ok(()) } else { Err(failure(code as isize)) }
}

/// Blocks until the user answers. macOS only asks about a player that runs, so a closed one opens behind the other windows first.
pub fn ask_permission(source: SourceId) {
    autoreleasepool(|_| {
        if permission(source, true) != Err(PlayerError::NotRunning) || !open(source, false) {
            return;
        }
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(250));
            if permission(source, true) != Err(PlayerError::NotRunning) {
                return;
            }
        }
    });
}

/// False when the player isn't installed.
pub fn open(source: SourceId, in_front: bool) -> bool {
    let workspace = NSWorkspace::sharedWorkspace();
    let Some(app) = workspace.URLForApplicationWithBundleIdentifier(&NSString::from_str(source.row().bundle_id)) else { return false };
    let how = NSWorkspaceOpenConfiguration::configuration();
    how.setActivates(in_front);
    workspace.openApplicationAtURL_configuration_completionHandler(&app, &how, None);
    true
}

fn outdated(job: &Job, waiting: &VecDeque<Job>) -> bool {
    matches!(job.2, PlayerCommand::ReadPosition | PlayerCommand::Seek(_))
        && waiting.iter().any(|later| later == job || matches!(later.2, PlayerCommand::Seek(_)))
}

fn run((source, song, command): Job) -> Option<Event> {
    let row = source.row();
    let answer = match command {
        PlayerCommand::PlayPause => press(row, &row.play_pause).err().map(Err),
        PlayerCommand::Next => press(row, &row.next).err().map(Err),
        // Restarting the same song sends no notification.
        PlayerCommand::Previous => Some(press(row, &row.previous).and_then(|()| arrive(row, 0.0))),
        PlayerCommand::Seek(to) => Some(seek(row, to)),
        PlayerCommand::ReadPosition => Some(pid(row).and_then(position)),
        PlayerCommand::ReadAll => match read_all(row) {
            Ok(report) => return Some(Event::Everything(song, report)),
            Err(e) => Some(Err(e)),
        },
    };
    answer.map(|answer| Event::Position(song, answer))
}

/// The player's pid, so asking never launches it.
fn pid(row: &Source) -> Result<i32, PlayerError> {
    let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(row.bundle_id));
    apps.firstObject().map(|app| app.processIdentifier()).ok_or(PlayerError::NotRunning)
}

fn press(row: &Source, code: &[u8; 8]) -> Result<(), PlayerError> {
    send(pid(row)?, code, None, None).map(drop)
}

fn seek(row: &Source, to: f64) -> Result<f64, PlayerError> {
    let pid = pid(row)?;
    let data = NSAppleEventDescriptor::descriptorWithDouble(to);
    send(pid, b"coresetd", Some(&*property(b"pPos", None)?), Some(&*data))?;
    arrive(row, to)
}

fn arrive(row: &Source, to: f64) -> Result<f64, PlayerError> {
    let pid = pid(row)?;
    settle(to, || {
        std::thread::sleep(Duration::from_millis(100));
        position(pid)
    })
}

/// Music gives the old position for up to 50 ms after a jump, and longer while a stream loads.
/// Near means 3 s, because a playing song runs on meanwhile.
fn settle(to: f64, mut read: impl FnMut() -> Result<f64, PlayerError>) -> Result<f64, PlayerError> {
    let mut p = read()?;
    for _ in 1..10 {
        if (p - to).abs() < 3.0 {
            break;
        }
        p = read()?;
    }
    Ok(p)
}

fn position(pid: i32) -> Result<f64, PlayerError> {
    Ok(get(pid, &*property(b"pPos", None)?)?.doubleValue())
}

const PLAYING: u32 = fcc(b"kPSP");
const PAUSED: u32 = fcc(b"kPSp");
const FORWARD: u32 = fcc(b"kPSF");
const REWIND: u32 = fcc(b"kPSR");

fn read_all(row: &Source) -> Result<Report, PlayerError> {
    let pid = pid(row)?;
    let playing = match get(pid, &*property(b"pPlS", None)?)?.enumCodeValue() {
        PLAYING | FORWARD | REWIND => Playing::Yes,
        PAUSED => Playing::Paused,
        _ => Playing::Stopped,
    };
    let position = position(pid)?;
    Ok(Report { playing, track: current_track(row, pid), position: Some(position) })
}

/// Fails (-1728) for streamed songs outside the library.
fn current_track(row: &Source, pid: i32) -> Option<Track> {
    let track = property(b"pTrk", None).ok()?;
    let read = |code: &[u8; 4]| get(pid, &*property(code, Some(&*track)).ok()?).ok();
    let text = |code: &[u8; 4]| read(code)?.stringValue().map(|s| s.to_string());
    // Spotify's dictionary says seconds, but the answer is in milliseconds.
    let unit = if row.id == SourceId::Spotify { 1000.0 } else { 1.0 };
    Some(Track {
        title: text(b"pnam").filter(|t| !t.is_empty())?,
        artist: text(b"pArt").unwrap_or_default(),
        album: text(b"pAlb").unwrap_or_default(),
        length: read(b"pDur").map(|d| d.doubleValue() / unit).filter(|s| *s > 0.0),
    })
}

pub fn current_artwork(source: SourceId, title: &str) -> Option<Vec<u8>> {
    if source != SourceId::AppleMusic {
        return None;
    }
    let pid = pid(source.row()).ok()?;
    let track = property(b"pTrk", None).ok()?;
    let name = get(pid, &*property(b"pnam", Some(&*track)).ok()?).ok()?.stringValue()?.to_string();
    if name != title {
        return None;
    }
    let one = NSAppleEventDescriptor::descriptorWithInt32(1);
    let artwork = specifier(fcc(b"cArt"), b"indx", &one, Some(&*track)).ok()?;
    [b"pRaw", b"pPCT"].into_iter().find_map(|code| {
        let bytes = get(pid, &*property(code, Some(&*artwork)).ok()?).ok()?.data().to_vec();
        (!bytes.is_empty()).then_some(bytes)
    })
}

pub fn spotify_cover(track: &Track) -> Option<String> {
    let row = SourceId::Spotify.row();
    let pid = pid(row).ok()?;
    let url = property(b"aUrl", Some(&*property(b"pTrk", None).ok()?)).ok()?;
    let url = get(pid, &url).ok()?.stringValue()?.to_string();
    let current = current_track(row, pid)?;
    // The title can differ from the one in Spotify's notification, so it is not compared.
    let same_length = current.length.zip(track.length).is_some_and(|(a, b)| (a - b).abs() < 1.0);
    (current.artist == track.artist && same_length && url.starts_with("https://")).then_some(url)
}

const fn fcc(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

fn get(pid: i32, what: &NSAppleEventDescriptor) -> Result<Desc, PlayerError> {
    send(pid, b"coregetd", Some(what), None)?.ok_or(PlayerError::Failed)
}

fn property(code: &[u8; 4], from: Option<&NSAppleEventDescriptor>) -> Result<Desc, PlayerError> {
    specifier(fcc(b"prop"), b"prop", &NSAppleEventDescriptor::descriptorWithTypeCode(fcc(code)), from)
}

fn specifier(want: u32, form: &[u8; 4], seld: &NSAppleEventDescriptor, from: Option<&NSAppleEventDescriptor>) -> Result<Desc, PlayerError> {
    let record = NSAppleEventDescriptor::recordDescriptor();
    let spec: Option<Desc> = unsafe { msg_send![&*record, coerceToDescriptorType: fcc(b"obj ")] };
    let spec = spec.ok_or(PlayerError::Failed)?;
    let null = NSAppleEventDescriptor::nullDescriptor();
    let want = NSAppleEventDescriptor::descriptorWithTypeCode(want);
    let form = NSAppleEventDescriptor::descriptorWithEnumCode(fcc(form));
    for (key, value) in [(b"want", &*want), (b"form", &*form), (b"seld", seld), (b"from", from.unwrap_or(&*null))] {
        let _: () = unsafe { msg_send![&*spec, setDescriptor: value, forKeyword: fcc(key)] };
    }
    Ok(spec)
}

fn send(
    pid: i32,
    code: &[u8; 8],
    direct: Option<&NSAppleEventDescriptor>,
    data: Option<&NSAppleEventDescriptor>,
) -> Result<Option<Desc>, PlayerError> {
    let target = NSAppleEventDescriptor::descriptorWithProcessIdentifier(pid);
    let (class, id) = (u32::from_be_bytes([code[0], code[1], code[2], code[3]]), u32::from_be_bytes([code[4], code[5], code[6], code[7]]));
    let event: Option<Desc> = unsafe {
        msg_send![
            NSAppleEventDescriptor::class(),
            appleEventWithEventClass: class,
            eventID: id,
            targetDescriptor: &*target,
            returnID: -1i16,
            transactionID: 0i32
        ]
    };
    let event = event.ok_or(PlayerError::Failed)?;
    for (key, value) in [(b"----", direct), (b"data", data)] {
        if let Some(value) = value {
            let _: () = unsafe { msg_send![&*event, setParamDescriptor: value, forKeyword: fcc(key)] };
        }
    }
    let reply = event.sendEventWithOptions_timeout_error(NSAppleEventSendOptions::DefaultOptions, 2.0).map_err(|e| failure(e.code()))?;
    let param = |key: &[u8; 4]| -> Option<Desc> { unsafe { msg_send![&*reply, paramDescriptorForKeyword: fcc(key)] } };
    match param(b"errn").map(|e| e.int32Value()) {
        Some(0) | None => Ok(param(b"----")),
        Some(code) => Err(failure(code as isize)),
    }
}

fn failure(code: isize) -> PlayerError {
    match code {
        -1743 | -1744 => PlayerError::NotAllowed,
        -600 | -609 => PlayerError::NotRunning,
        _ => PlayerError::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn report(source: SourceId, text: &[(&str, &str)], number: &[(&str, f64)]) -> Option<Report> {
        let text: HashMap<_, _> = text.iter().map(|&(k, v)| (k, v.to_string())).collect();
        let number: HashMap<_, _> = number.iter().copied().collect();
        read(source.row(), |k| text.get(k).cloned(), |k| number.get(k).copied())
    }

    #[test]
    fn a_jump_waits_for_the_player_to_arrive() {
        let answers = |list: &'static [f64]| {
            let mut list = list.iter().copied();
            move || list.next().ok_or(PlayerError::Failed)
        };
        assert_eq!(settle(150.0, answers(&[78.9, 78.9, 150.1, 151.0])), Ok(150.1));
        assert_eq!(settle(150.0, answers(&[78.9; 20])), Ok(78.9), "a player that cannot jump");
        assert_eq!(settle(150.0, answers(&[78.9])), Err(PlayerError::Failed));
    }

    #[test]
    fn only_the_newest_jump_answers() {
        use PlayerCommand::*;
        let job = |command| (SourceId::AppleMusic, 1, command);
        let waiting = VecDeque::from([job(PlayPause), job(Seek(90.0))]);
        assert!(outdated(&job(Seek(30.0)), &waiting) && outdated(&job(ReadPosition), &waiting));
        assert!(!outdated(&job(Previous), &waiting), "a button is never skipped");
        assert!(!outdated(&job(Seek(30.0)), &VecDeque::from([job(ReadPosition)])));
    }

    #[test]
    fn music_playing() {
        let r = report(
            SourceId::AppleMusic,
            &[("Player State", "Playing"), ("Name", "Slow Tide"), ("Artist", "Coral Avenue"), ("Album", "Tides"), ("Genre", "Pop")],
            &[("Total Time", 228_000.0)],
        )
        .expect("a report");
        assert_eq!(r.playing, Playing::Yes);
        let track = Track { title: "Slow Tide".into(), artist: "Coral Avenue".into(), album: "Tides".into(), length: Some(228.0) };
        assert_eq!(r.track, Some(track));
        assert_eq!(r.position, None);
    }

    #[test]
    fn stopped_without_a_track_still_reports() {
        let r = report(SourceId::AppleMusic, &[("Player State", "Stopped")], &[]).expect("a report");
        assert_eq!((r.playing, r.track), (Playing::Stopped, None));
    }

    #[test]
    fn unknown_state_or_missing_title_posts_nothing() {
        assert!(report(SourceId::AppleMusic, &[("Player State", "Seeking"), ("Name", "Slow Tide")], &[]).is_none());
        assert!(report(SourceId::AppleMusic, &[("Player State", "Paused")], &[("Total Time", 1000.0)]).is_none());
        assert!(report(SourceId::AppleMusic, &[("Name", "Slow Tide")], &[]).is_none());
    }

    #[test]
    fn radio_has_no_length() {
        let r = report(SourceId::AppleMusic, &[("Player State", "Playing"), ("Name", "Live")], &[("Total Time", 0.0)]).expect("a report");
        assert_eq!(r.track.map(|t| t.length), Some(None));
    }

    #[test]
    fn spotify_sends_duration_and_position() {
        let r = report(
            SourceId::Spotify,
            &[("Player State", "Paused"), ("Name", "Bloom")],
            &[("Duration", 200_500.0), ("Playback Position", 12.5)],
        )
        .expect("a report");
        assert_eq!(r.playing, Playing::Paused);
        assert_eq!(r.track.and_then(|t| t.length), Some(200.5));
        assert_eq!(r.position, Some(12.5));
    }

    #[test]
    fn numbers_no_song_has_are_dropped() {
        for wild in [f64::INFINITY, f64::NAN, 1e300, -1e300] {
            let r = report(
                SourceId::Spotify,
                &[("Player State", "Playing"), ("Name", "Bloom")],
                &[("Duration", wild), ("Playback Position", wild)],
            )
            .expect("a report");
            assert_eq!((r.track.map(|t| t.length), r.position), (Some(None), None), "{wild}");
        }
    }
}

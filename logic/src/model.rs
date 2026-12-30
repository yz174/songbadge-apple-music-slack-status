use crate::{Unix, slack::*, source::SourceId, status::*};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Seconds. None for radio.
    pub length: Option<f64>,
}

impl Track {
    /// Music's notification rounds the length, its answer to ReadAll does not.
    fn same(&self, other: &Track) -> bool {
        let length = match (self.length, other.length) {
            (Some(a), Some(b)) => (a - b).abs() < 1.0,
            (a, b) => a == b,
        };
        length && (&self.title, &self.artist, &self.album) == (&other.title, &other.artist, &other.album)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playing {
    Yes,
    Paused,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub position: f64,
    pub at: Unix,
}

pub struct Pixels {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

pub struct Art {
    pub encoded: Vec<u8>,
    pub cover: Pixels,
    pub glow: Pixels,
}

pub enum CoverState {
    Looking { until: Unix, previous: Option<Arc<Art>> },
    Found(Arc<Art>),
    NoMatch,
}

/// A stopped event may have no track.
pub struct Report {
    pub playing: Playing,
    pub track: Option<Track>,
    /// Spotify's notification has it. Music's does not.
    pub position: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerError {
    NotRunning,
    /// macOS refused Automation.
    NotAllowed,
    Failed,
}

pub type SongNo = u32;

pub enum Event {
    Player(SourceId, Report),
    /// The answer to ReadAll.
    Everything(SongNo, Report),
    Position(SongNo, Result<f64, PlayerError>),
    Cover(SongNo, Option<Arc<Art>>),
    Slack(SlackReport),
    PlayPause,
    Next,
    Previous,
    ScrubTo(f64),
    ScrubBy(f64),
    ScrubDone,
    PickSource(SourceId),
    PickStyle(StyleId),
    ArtOnPhoto(bool),
    Panel {
        open: bool,
    },
    Tick,
    Woke,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Player(SourceId, SongNo, PlayerCommand),
    FindCover(SourceId, SongNo, Track),
    Hud(Hud),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlayerCommand {
    PlayPause,
    Next,
    Previous,
    Seek(f64),
    ReadPosition,
    ReadAll,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hud {
    /// SF Symbol name.
    pub icon: &'static str,
    pub level: Option<f32>,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub source: SourceId,
    pub style: StyleId,
    pub art_on_photo: bool,
}

pub struct Model {
    settings: Settings,
    song: SongNo,
    track: Option<Track>,
    playing: Playing,
    anchor: Anchor,
    cover: CoverState,
    scrub: Option<f64>,
    panel_open: bool,
    slack: SlackReport,
    emoji: Emoji,
    /// Reads done at the end of the song. More than one, because repeat one starts over a moment late.
    end_reads: u8,
    /// Buffering shifts a song's start, so its position is read again at this time.
    reread_at: Option<Unix>,
    buttons: Buttons,
    /// What we last heard from the player that is not shown. No position, because it would be old by the time we show it.
    other: Report,
}

impl Model {
    pub fn new(settings: Settings) -> Model {
        Model {
            settings,
            song: 0,
            track: None,
            playing: Playing::Stopped,
            anchor: Anchor { position: 0.0, at: 0.0 },
            cover: CoverState::NoMatch,
            scrub: None,
            panel_open: false,
            slack: SlackReport::NotConnected,
            emoji: Emoji::new(),
            end_reads: 0,
            reread_at: None,
            buttons: Buttons::Work,
            other: Report { playing: Playing::Stopped, track: None, position: None },
        }
    }

    /// Repeats are harmless: Music sends two Playing events for one skip.
    pub fn update(&mut self, event: Event, now: Unix) -> Vec<Effect> {
        match event {
            Event::Player(source, report) if source == self.settings.source => self.report(report, now),
            Event::Everything(n, report) if n == self.song => self.report(report, now),
            Event::Player(_, report) => self.report_other(report, now),
            Event::Everything(..) => vec![],
            Event::Position(n, answer) if n == self.song => {
                match answer {
                    Ok(p) => {
                        self.buttons = Buttons::Work;
                        let length = self.length();
                        if length.is_none_or(|l| p <= l + 2.0) {
                            self.anchor = Anchor { position: p, at: now };
                        }
                        if length.is_some_and(|l| l - p > 2.0) {
                            self.end_reads = 0;
                        }
                    }
                    Err(PlayerError::NotAllowed) => self.buttons = Buttons::NeedPermission,
                    Err(PlayerError::NotRunning) => {
                        let was_playing = self.playing == Playing::Yes;
                        self.playing_is(Playing::Stopped, now);
                        // Even to a paused one: a player that crashed unseen may have taken its place.
                        if was_playing && self.other.playing != Playing::Stopped {
                            let heard = self.show_other(now);
                            return self.report(heard, now);
                        }
                        self.buttons = Buttons::NeedPlayer;
                    }
                    Err(PlayerError::Failed) => {}
                }
                vec![]
            }
            Event::Position(..) => vec![],
            Event::Cover(n, art) => {
                if n == self.song {
                    self.cover = art.map_or(CoverState::NoMatch, CoverState::Found);
                }
                vec![]
            }
            Event::Slack(report) => {
                match &report {
                    SlackReport::Connected { emoji, .. } => self.emoji = emoji.clone(),
                    SlackReport::TheirPhoto | SlackReport::LostPhoto => self.settings.art_on_photo = false,
                    _ => {}
                }
                self.slack = report;
                vec![]
            }
            Event::PlayPause => vec![self.ask(PlayerCommand::PlayPause)],
            Event::Next => vec![self.ask(PlayerCommand::Next)],
            Event::Previous => vec![self.ask(PlayerCommand::Previous)],
            Event::ScrubTo(p) => {
                self.scrub = self.length().map(|l| p.clamp(0.0, l));
                vec![]
            }
            Event::ScrubBy(by) => {
                let Some(l) = self.length() else { return vec![] };
                let p = (self.scrub.unwrap_or(self.position(now)) + by).clamp(0.0, l);
                self.scrub = Some(p);
                vec![Effect::Hud(Hud { icon: "music.note", level: Some((p / l) as f32), text: clock(p) })]
            }
            Event::ScrubDone => match self.scrub.take() {
                Some(p) => {
                    self.anchor = Anchor { position: p, at: now };
                    self.reread_at = Some(now + 2.0);
                    vec![self.ask(PlayerCommand::Seek(p))]
                }
                None => vec![],
            },
            Event::PickSource(source) if source == self.settings.source && self.picked() => vec![],
            Event::PickSource(source) if source == self.settings.source => {
                self.start_over(now);
                vec![self.ask(PlayerCommand::ReadAll)]
            }
            Event::PickSource(_) => {
                let heard = self.show_other(now);
                let mut effects = if heard.track.is_some() { self.report(heard, now) } else { vec![] };
                effects.push(self.ask(PlayerCommand::ReadAll));
                effects
            }
            Event::PickStyle(style) => {
                self.settings.style = style;
                vec![]
            }
            Event::ArtOnPhoto(on) => {
                self.settings.art_on_photo = on;
                vec![]
            }
            Event::Panel { open } => {
                self.panel_open = open;
                match (open, &self.track) {
                    (false, _) => vec![],
                    // The question would raise the macOS prompt.
                    _ if !self.picked() => vec![],
                    (true, Some(_)) => vec![self.ask(PlayerCommand::ReadPosition)],
                    (true, None) => vec![self.ask(PlayerCommand::ReadAll)],
                }
            }
            Event::Tick => {
                let mut read = false;
                if self.reread_at.is_some_and(|t| t <= now) {
                    self.reread_at = None;
                    read = self.panel_open;
                }
                if self.end_read().is_some_and(|at| at <= now) {
                    self.end_reads += 1;
                    read = true;
                }
                if read { vec![self.ask(PlayerCommand::ReadPosition)] } else { vec![] }
            }
            Event::Woke if !self.picked() => vec![],
            Event::Woke => vec![self.ask(PlayerCommand::ReadAll)],
        }
    }

    /// The newest start wins, because people press play in one player before they pause the other.
    fn report_other(&mut self, report: Report, now: Unix) -> Vec<Effect> {
        if report.playing == Playing::Yes && self.other.playing != Playing::Yes {
            self.show_other(now);
            return self.report(report, now);
        }
        let track = report.track.or(self.other.track.take());
        self.other = Report { playing: report.playing, track, position: None };
        vec![]
    }

    fn show_other(&mut self, now: Unix) -> Report {
        let shown = Report { playing: self.playing, track: self.track.take(), position: None };
        self.settings.source = self.settings.source.other();
        self.start_over(now);
        std::mem::replace(&mut self.other, shown)
    }

    fn start_over(&mut self, now: Unix) {
        self.song += 1;
        self.track = None;
        self.playing = Playing::Stopped;
        self.anchor = Anchor { position: 0.0, at: now };
        self.cover = CoverState::NoMatch;
        self.scrub = None;
        self.end_reads = 0;
        self.reread_at = None;
        self.buttons = Buttons::Work;
    }

    fn report(&mut self, report: Report, now: Unix) -> Vec<Effect> {
        let went_silent = self.playing == Playing::Yes && report.playing != Playing::Yes;
        self.buttons = Buttons::Work;
        let mut find = None;
        match report.track {
            Some(track) if !self.track.as_ref().is_some_and(|old| old.same(&track)) => {
                self.song += 1;
                self.cover = CoverState::Looking { until: now + 1.0, previous: self.art(now) };
                self.anchor = Anchor { position: 0.0, at: now };
                self.scrub = None;
                self.end_reads = 0;
                self.reread_at = Some(now + 2.0);
                find = Some(Effect::FindCover(self.settings.source, self.song, track.clone()));
                self.track = Some(track);
            }
            _ => {
                self.playing_is(report.playing, now);
                // Repeat one, or play after the end. The player may not tell us its position.
                if self.playing == Playing::Yes && self.length().is_some_and(|l| self.position(now) >= l - 2.0) {
                    self.anchor = Anchor { position: 0.0, at: now };
                    self.end_reads = 0;
                }
            }
        }
        self.playing = report.playing;
        if went_silent && self.other.playing == Playing::Yes {
            let heard = self.show_other(now);
            return self.report(heard, now);
        }
        let mut effects = vec![];
        match report.position {
            Some(p) => self.anchor = Anchor { position: p, at: now },
            None => effects.push(self.ask(PlayerCommand::ReadPosition)),
        }
        effects.extend(find);
        effects
    }

    fn playing_is(&mut self, playing: Playing, now: Unix) {
        if playing != self.playing {
            self.anchor = Anchor { position: self.position(now), at: now };
            self.playing = playing;
        }
    }

    fn ask(&self, command: PlayerCommand) -> Effect {
        Effect::Player(self.settings.source, self.song, command)
    }

    fn length(&self) -> Option<f64> {
        self.track.as_ref().and_then(|t| t.length)
    }

    fn position(&self, now: Unix) -> f64 {
        let a = self.anchor;
        let p = if self.playing == Playing::Yes { a.position + (now - a.at).max(0.0) } else { a.position };
        self.length().map_or(p, |l| p.min(l))
    }

    fn end(&self) -> Option<Unix> {
        let l = self.length().filter(|_| self.playing == Playing::Yes)?;
        Some(self.anchor.at + l - self.anchor.position)
    }

    fn end_read(&self) -> Option<Unix> {
        self.end().filter(|_| self.end_reads < 3).map(|end| end + 5.0 * f64::from(self.end_reads))
    }

    fn art(&self, now: Unix) -> Option<Arc<Art>> {
        match &self.cover {
            CoverState::Found(art) => Some(art.clone()),
            CoverState::Looking { until, previous } if now < *until => previous.clone(),
            _ => None,
        }
    }

    /// False after a skipped welcome, until a player is picked or says something.
    fn picked(&self) -> bool {
        self.song > 0
    }

    pub fn panel(&self, now: Unix) -> PanelView {
        let (title, artist) = match &self.track {
            Some(t) => (t.title.clone(), t.artist.clone()),
            None if !self.picked() => ("Pick your player".into(), "Apple Music or Spotify, below".into()),
            None if self.playing == Playing::Stopped => ("Nothing playing".into(), "Play a song to see it here".into()),
            None => ("Unknown song".into(), "Skip or restart it to show it here".into()),
        };
        PanelView {
            title,
            artist,
            art: self.art(now),
            source: self.settings.source,
            style: self.settings.style,
            playing: self.playing == Playing::Yes,
            time: self.length().map(|l| Time::new(self.scrub.unwrap_or(self.position(now)), l)),
            buttons: self.buttons,
            art_on_photo: self.settings.art_on_photo,
        }
    }

    pub fn slack_goal(&self, now: Unix) -> SlackGoal {
        let Some(track) = self.track.as_ref().filter(|_| self.playing == Playing::Yes) else {
            return SlackGoal::NOTHING;
        };
        let source = self.settings.source;
        let line = compose(self.settings.style, source.row(), track, self.position(now), &self.emoji);
        let expires = self.end().map_or(0, |end| end.ceil() as i64 + LINGER);
        let photo = match &self.cover {
            _ if !self.settings.art_on_photo => PhotoGoal::Theirs,
            CoverState::Looking { .. } => PhotoGoal::NotYet,
            CoverState::Found(art) => PhotoGoal::Cover(self.song, source, art.clone()),
            CoverState::NoMatch => PhotoGoal::Theirs,
        };
        SlackGoal { status: Some(Status { line, expires }), photo }
    }

    /// When to send the next `Tick`. None while paused or stopped.
    pub fn next_wake(&self, now: Unix) -> Option<Unix> {
        if self.playing != Playing::Yes {
            return None;
        }
        let p = self.position(now);
        let mut wakes = vec![];
        if let Some(l) = self.length() {
            if self.panel_open {
                wakes.push(now + p.floor() + 1.0 - p);
            }
            let connected = !matches!(self.slack, SlackReport::NotConnected | SlackReport::BadToken);
            if connected && self.settings.style == StyleId::Progress {
                wakes.extend(next_step(p, l).map(|step| now + step - p));
            }
            wakes.extend(self.end_read());
        }
        if self.panel_open {
            wakes.extend(self.reread_at.filter(|&t| t > now));
        }
        if let CoverState::Looking { until, .. } = self.cover
            && until > now
        {
            wakes.push(until);
        }
        wakes.into_iter().reduce(f64::min)
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }
}

#[derive(Clone)]
pub struct PanelView {
    pub title: String,
    pub artist: String,
    pub art: Option<Arc<Art>>,
    pub source: SourceId,
    pub style: StyleId,
    pub playing: bool,
    pub time: Option<Time>,
    pub buttons: Buttons,
    pub art_on_photo: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Time {
    pub position: f64,
    pub length: f64,
    pub elapsed: String,
    pub left: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Buttons {
    Work,
    NeedPermission,
    NeedPlayer,
}

impl Time {
    pub fn new(position: f64, length: f64) -> Time {
        let position = position.clamp(0.0, length);
        let shown = position.floor();
        Time { position, length, elapsed: clock(shown), left: format!("-{}", clock((length.round() - shown).max(0.0))) }
    }
}

pub fn clock(seconds: f64) -> String {
    let s = seconds as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PlayerCommand::*;

    const AM: SourceId = SourceId::AppleMusic;
    const SP: SourceId = SourceId::Spotify;

    fn settings() -> Settings {
        Settings { source: AM, style: StyleId::Progress, art_on_photo: true }
    }
    fn tide() -> Track {
        Track { title: "Slow Tide".into(), artist: "Coral Avenue".into(), album: "Harbour Lights".into(), length: Some(228.0) }
    }
    fn bloom() -> Track {
        Track { title: "Night Bloom".into(), artist: "Violet Static".into(), album: "Petals".into(), length: Some(204.0) }
    }
    fn heard(track: Track, playing: Playing) -> Event {
        Event::Player(AM, Report { playing, track: Some(track), position: None })
    }
    fn spotify(track: Track, playing: Playing) -> Event {
        Event::Player(SP, Report { playing, track: Some(track), position: Some(9.0) })
    }
    fn shown(m: &Model) -> (SourceId, String) {
        let view = m.panel(5.0);
        (view.source, view.title)
    }
    fn art() -> Arc<Art> {
        let p = || Pixels { width: 1, height: 1, rgba: vec![0; 4] };
        Arc::new(Art { encoded: vec![], cover: p(), glow: p() })
    }
    fn playing() -> Model {
        let mut m = Model::new(settings());
        m.update(Event::PickSource(AM), 0.0);
        m.update(heard(tide(), Playing::Yes), 0.0);
        m
    }
    fn position(m: &Model, now: Unix) -> f64 {
        m.panel(now).time.map(|t| t.position).unwrap_or(f64::NAN)
    }

    #[test]
    fn launch_reads_everything_then_a_new_song_finds_its_cover() {
        let mut m = Model::new(settings());
        assert_eq!(m.update(Event::PickSource(AM), 0.0), [Effect::Player(AM, 1, ReadAll)]);
        assert_eq!(m.panel(0.0).title, "Nothing playing");
        assert_eq!(m.update(heard(tide(), Playing::Yes), 1.0), [Effect::Player(AM, 2, ReadPosition), Effect::FindCover(AM, 2, tide())]);
        assert_eq!(m.panel(1.0).title, "Slow Tide");
    }

    #[test]
    fn duplicate_playing_events_keep_the_position() {
        let mut m = playing();
        m.update(Event::Position(2, Ok(30.0)), 1.0);
        assert_eq!(m.update(heard(tide(), Playing::Yes), 10.0), [Effect::Player(AM, 2, ReadPosition)]);
        assert_eq!(position(&m, 10.0), 39.0);
        m.update(heard(tide(), Playing::Yes), 10.5);
        assert_eq!(position(&m, 11.0), 40.0);
    }

    #[test]
    fn a_stopped_event_without_a_track_is_not_a_new_song() {
        let mut m = playing();
        let effects = m.update(Event::Player(AM, Report { playing: Playing::Stopped, track: None, position: None }), 5.0);
        assert_eq!(effects, [Effect::Player(AM, 2, ReadPosition)]);
        assert_eq!(m.panel(9.0).title, "Slow Tide");
        assert_eq!(position(&m, 9.0), 5.0);
    }

    #[test]
    fn pause_and_resume() {
        let mut m = playing();
        m.update(heard(tide(), Playing::Paused), 10.0);
        assert_eq!(position(&m, 50.0), 10.0);
        assert!(!m.panel(50.0).playing);
        m.update(heard(tide(), Playing::Yes), 50.0);
        assert_eq!(position(&m, 55.0), 15.0);
        assert!(m.panel(55.0).playing);
    }

    #[test]
    fn spotify_gives_its_own_position() {
        let mut m = Model::new(Settings { source: SourceId::Spotify, ..settings() });
        m.update(Event::PickSource(SourceId::Spotify), 0.0);
        let effects =
            m.update(Event::Player(SourceId::Spotify, Report { playing: Playing::Yes, track: Some(tide()), position: Some(42.0) }), 1.0);
        assert_eq!(effects, [Effect::FindCover(SourceId::Spotify, 2, tide())]);
        assert_eq!(position(&m, 3.0), 44.0);
    }

    #[test]
    fn a_player_that_starts_takes_over() {
        let mut m = playing();
        assert_eq!(m.update(spotify(bloom(), Playing::Yes), 5.0), [Effect::FindCover(SP, 4, bloom())]);
        assert_eq!(shown(&m), (SP, "Night Bloom".into()));
        assert_eq!((position(&m, 6.0), m.settings().source), (10.0, SP));
        m.update(Event::Cover(4, Some(art())), 6.0);
        assert!(matches!(m.slack_goal(6.0).photo, PhotoGoal::Cover(4, SP, _)));
        assert_eq!(m.update(Event::Next, 6.0), [Effect::Player(SP, 4, Next)]);
    }

    #[test]
    fn a_player_that_did_not_start_does_not_take_over() {
        let mut m = playing();
        for silent in [Playing::Paused, Playing::Stopped] {
            assert!(m.update(spotify(bloom(), silent), 5.0).is_empty());
            assert_eq!(shown(&m), (AM, "Slow Tide".into()));
        }
        m.update(spotify(bloom(), Playing::Yes), 6.0);
        assert!(m.update(heard(bloom(), Playing::Yes), 7.0).is_empty(), "Music only went on to its next song");
        assert_eq!(shown(&m).0, SP);
    }

    #[test]
    fn a_player_that_goes_silent_gives_way_to_one_that_still_plays() {
        for silent in
            [spotify(tide(), Playing::Paused), spotify(tide(), Playing::Stopped), Event::Position(4, Err(PlayerError::NotRunning))]
        {
            let mut m = playing();
            m.update(spotify(tide(), Playing::Yes), 5.0);
            m.update(heard(bloom(), Playing::Yes), 6.0);
            let effects = m.update(silent, 7.0);
            assert_eq!(shown(&m), (AM, "Night Bloom".into()));
            assert_eq!(effects, [Effect::Player(AM, 6, ReadPosition), Effect::FindCover(AM, 6, bloom())]);
            assert_eq!((m.panel(7.0).playing, m.panel(7.0).buttons), (true, Buttons::Work));
        }
    }

    #[test]
    fn a_player_that_crashed_unseen_hands_back_to_the_paused_one() {
        let mut m = playing();
        m.update(spotify(bloom(), Playing::Yes), 5.0);
        m.update(heard(tide(), Playing::Paused), 6.0);
        m.update(heard(tide(), Playing::Yes), 7.0);
        m.update(heard(tide(), Playing::Paused), 8.0);
        assert_eq!(shown(&m).0, SP, "nobody told us that Spotify crashed");
        m.update(Event::Position(m.song, Err(PlayerError::NotRunning)), 8.1);
        assert_eq!(shown(&m), (AM, "Slow Tide".into()));
        assert_eq!((m.panel(8.1).playing, m.panel(8.1).buttons), (false, Buttons::Work));
    }

    #[test]
    fn a_pick_stays_until_a_player_starts() {
        let mut m = playing();
        m.update(Event::PickSource(SP), 5.0);
        m.update(heard(bloom(), Playing::Yes), 6.0);
        m.update(spotify(tide(), Playing::Paused), 6.0);
        assert_eq!(shown(&m).0, SP);
        m.update(heard(bloom(), Playing::Paused), 7.0);
        m.update(heard(bloom(), Playing::Yes), 8.0);
        assert_eq!(shown(&m), (AM, "Night Bloom".into()));
    }

    #[test]
    fn a_pick_shows_the_song_heard_from_that_player() {
        let mut m = playing();
        m.update(spotify(bloom(), Playing::Paused), 4.0);
        let effects = m.update(Event::PickSource(SP), 5.0);
        assert_eq!(effects, [Effect::Player(SP, 4, ReadPosition), Effect::FindCover(SP, 4, bloom()), Effect::Player(SP, 4, ReadAll)]);
        assert_eq!(shown(&m), (SP, "Night Bloom".into()));
        assert!(!m.panel(5.0).playing);
    }

    #[test]
    fn old_answers_change_nothing() {
        let mut m = playing();
        m.update(heard(bloom(), Playing::Yes), 10.0);
        m.update(Event::Position(2, Ok(150.0)), 11.0);
        assert_eq!(position(&m, 11.0), 1.0);
        m.update(Event::Cover(2, Some(art())), 12.0);
        assert!(m.panel(12.0).art.is_none(), "the late cover belongs to Slow Tide");
        assert!(matches!(m.slack_goal(12.0).photo, PhotoGoal::NotYet));
        m.update(Event::Cover(3, Some(art())), 12.0);
        assert!(m.panel(12.0).art.is_some());
    }

    #[test]
    fn the_previous_cover_stays_up_for_a_second() {
        let mut m = playing();
        m.update(Event::Cover(2, Some(art())), 1.0);
        m.update(heard(bloom(), Playing::Yes), 10.0);
        assert!(m.panel(10.5).art.is_some());
        assert!(m.panel(11.0).art.is_none());
        assert_eq!(m.next_wake(10.0), Some(11.0));
        m.update(Event::Cover(3, None), 10.2);
        assert!(m.panel(10.5).art.is_none());
    }

    #[test]
    fn a_position_past_the_end_is_ignored() {
        let mut m = playing();
        m.update(Event::Position(2, Ok(500.0)), 10.0);
        assert_eq!(position(&m, 10.0), 10.0);
        m.update(Event::Position(2, Ok(229.0)), 10.0);
        assert_eq!(position(&m, 10.0), 228.0);
    }

    #[test]
    fn scrubbing_holds_the_knob_until_done() {
        let mut m = playing();
        m.update(Event::ScrubTo(100.0), 5.0);
        assert_eq!(position(&m, 6.0), 100.0);
        assert_eq!(m.update(Event::ScrubDone, 7.0), [Effect::Player(AM, 2, Seek(100.0))]);
        assert_eq!(position(&m, 9.0), 102.0);
        assert!(m.update(Event::ScrubDone, 9.0).is_empty());
        m.update(Event::ScrubTo(-20.0), 9.0);
        assert_eq!(position(&m, 9.0), 0.0);
    }

    #[test]
    fn a_jump_is_checked_again_while_the_panel_is_open() {
        let mut m = playing();
        m.update(Event::Panel { open: true }, 5.0);
        m.update(Event::Tick, 5.0);
        m.update(Event::ScrubTo(100.0), 5.0);
        m.update(Event::ScrubDone, 5.5);
        assert!(m.update(Event::Tick, 6.0).is_empty());
        assert_eq!(m.update(Event::Tick, 7.5), [Effect::Player(AM, 2, ReadPosition)]);
    }

    #[test]
    fn the_gesture_scrubs_by_seconds() {
        let mut m = playing();
        let effects = m.update(Event::ScrubBy(90.0), 9.0);
        assert_eq!(effects, [Effect::Hud(Hud { icon: "music.note", level: Some((99.0 / 228.0) as f32), text: "1:39".into() })]);
        m.update(Event::ScrubBy(500.0), 9.5);
        assert_eq!(m.update(Event::ScrubDone, 10.0), [Effect::Player(AM, 2, Seek(228.0))]);
    }

    #[test]
    fn radio_has_no_time() {
        let mut m = playing();
        m.update(heard(Track { length: None, ..bloom() }, Playing::Yes), 1.0);
        assert!(m.panel(5.0).time.is_none());
        assert!(m.update(Event::ScrubBy(5.0), 5.0).is_empty());
        let goal = m.slack_goal(5.0);
        assert_eq!(goal.status.map(|s| (s.line.text, s.expires)), Some(("Night Bloom by Violet Static".to_string(), 0)));
    }

    #[test]
    fn panel_open_reads_the_position_or_everything() {
        let mut m = Model::new(settings());
        m.update(Event::PickSource(AM), 0.0);
        assert_eq!(m.update(Event::Panel { open: true }, 1.0), [Effect::Player(AM, 1, ReadAll)]);
        m.update(heard(tide(), Playing::Yes), 2.0);
        assert!(m.update(Event::Panel { open: false }, 3.0).is_empty());
        assert_eq!(m.update(Event::Panel { open: true }, 4.0), [Effect::Player(AM, 2, ReadPosition)]);
    }

    #[test]
    fn picking_the_other_source_starts_over() {
        let mut m = playing();
        assert_eq!(m.update(Event::PickSource(SourceId::Spotify), 5.0), [Effect::Player(SourceId::Spotify, 3, ReadAll)]);
        let view = m.panel(5.0);
        assert_eq!((view.title.as_str(), view.source), ("Nothing playing", SourceId::Spotify));
        assert_eq!(view.artist, "Play a song to see it here");
        assert!(view.time.is_none());
        assert_eq!(m.update(Event::PlayPause, 6.0), [Effect::Player(SourceId::Spotify, 3, PlayPause)]);
    }

    #[test]
    fn picking_the_same_source_changes_nothing() {
        let mut m = playing();
        assert!(m.update(Event::PickSource(AM), 5.0).is_empty());
        assert_eq!(m.panel(5.0).title, "Slow Tide", "a streamed song could not be read again");
    }

    #[test]
    fn an_unknown_song_says_what_to_do() {
        let mut m = Model::new(settings());
        m.update(Event::PickSource(AM), 0.0);
        m.update(Event::Player(AM, Report { playing: Playing::Yes, track: None, position: Some(12.0) }), 1.0);
        assert_eq!(m.panel(1.0).title, "Unknown song");
        assert_eq!(m.panel(1.0).artist, "Skip or restart it to show it here");
    }

    #[test]
    fn buttons_follow_the_last_answer() {
        let mut m = playing();
        m.update(Event::Position(2, Err(PlayerError::NotAllowed)), 1.0);
        assert_eq!(m.panel(1.0).buttons, Buttons::NeedPermission);
        m.update(Event::Position(2, Err(PlayerError::Failed)), 1.0);
        assert_eq!(m.panel(1.0).buttons, Buttons::NeedPermission);
        m.update(heard(tide(), Playing::Yes), 2.0);
        assert_eq!(m.panel(2.0).buttons, Buttons::Work);
        m.update(Event::Position(2, Err(PlayerError::NotRunning)), 3.0);
        assert_eq!(m.panel(3.0).buttons, Buttons::NeedPlayer);
        assert_eq!(position(&m, 4.0), 3.0);
        assert!(m.slack_goal(4.0).status.is_none(), "a player that crashed plays nothing");
        m.update(heard(tide(), Playing::Yes), 4.0);
        m.update(Event::Position(2, Ok(3.0)), 4.0);
        assert_eq!(m.panel(4.0).buttons, Buttons::Work);
        assert_eq!(position(&m, 5.0), 4.0);
    }

    #[test]
    fn next_wake_is_none_when_paused() {
        let mut m = playing();
        m.update(Event::Panel { open: true }, 0.2);
        m.update(Event::Slack(SlackReport::Connected { name: "Sam".into(), emoji: Emoji::new() }), 0.3);
        assert!(m.next_wake(0.5).is_some());
        m.update(heard(tide(), Playing::Paused), 1.0);
        assert_eq!(m.next_wake(1.5), None);
        m.update(Event::Player(AM, Report { playing: Playing::Stopped, track: None, position: None }), 2.0);
        assert_eq!(m.next_wake(2.5), None);
    }

    #[test]
    fn next_wake_picks_the_earliest_reason() {
        let mut m = playing();
        m.update(Event::Cover(2, Some(art())), 0.1);
        assert_eq!(m.next_wake(5.0), Some(228.0), "only the expected end");

        m.update(Event::Slack(SlackReport::Connected { name: "Sam".into(), emoji: Emoji::new() }), 5.0);
        assert_eq!(m.next_wake(5.0), Some(19.0), "the next knob place");
        m.update(Event::PickStyle(StyleId::Clean), 5.0);
        assert_eq!(m.next_wake(5.0), Some(228.0));

        m.update(Event::Panel { open: true }, 0.5);
        assert_eq!(m.next_wake(0.5), Some(1.0), "the next whole second");
        assert_eq!(m.next_wake(1.75), Some(2.0), "2 s after the song began");
        assert_eq!(m.update(Event::Tick, 2.0), [Effect::Player(AM, 2, ReadPosition)]);
        assert!(m.update(Event::Tick, 3.0).is_empty());
    }

    #[test]
    fn the_end_is_asked_three_times() {
        let mut m = playing();
        assert!(m.update(Event::Tick, 100.0).is_empty());
        assert_eq!(m.update(Event::Tick, 228.0), [Effect::Player(AM, 2, ReadPosition)]);
        assert!(m.update(Event::Tick, 229.0).is_empty());
        m.update(Event::Position(2, Ok(227.5)), 229.0);
        assert_eq!(m.next_wake(229.0), Some(234.5), "repeat one, still in the last moment of the song");
        assert_eq!(m.update(Event::Tick, 234.5), [Effect::Player(AM, 2, ReadPosition)]);
        m.update(Event::Position(2, Ok(228.0)), 235.0);
        assert_eq!(m.update(Event::Tick, 245.0), [Effect::Player(AM, 2, ReadPosition)]);
        m.update(Event::Position(2, Ok(228.0)), 245.0);
        assert_eq!(m.next_wake(246.0), None, "a silent player is not asked again");
        m.update(Event::Position(2, Ok(1.0)), 232.0);
        assert_eq!(m.next_wake(233.0), Some(459.0), "repeat one: the new end is asked again");
    }

    #[test]
    fn slack_goal_follows_the_song() {
        let mut m = playing();
        let goal = m.slack_goal(76.0);
        let status = goal.status.expect("a playing song has a status");
        assert_eq!(status.line.text, "Slow Tide by Coral Avenue");
        assert_eq!(status.expires, 228 + 120, "still up while the next song is on its way to Slack");
        assert!(matches!(goal.photo, PhotoGoal::NotYet));

        m.update(Event::Cover(2, Some(art())), 1.0);
        assert!(matches!(m.slack_goal(2.0).photo, PhotoGoal::Cover(2, AM, _)));
        m.update(Event::ArtOnPhoto(false), 3.0);
        assert!(matches!(m.slack_goal(3.0).photo, PhotoGoal::Theirs));
        m.update(Event::ArtOnPhoto(true), 3.0);

        m.update(heard(bloom(), Playing::Yes), 10.0);
        m.update(Event::Cover(3, None), 10.5);
        assert!(matches!(m.slack_goal(11.0).photo, PhotoGoal::Theirs));

        m.update(heard(bloom(), Playing::Paused), 20.0);
        let paused = m.slack_goal(21.0);
        assert!(paused.status.is_none() && matches!(paused.photo, PhotoGoal::Theirs));
    }

    #[test]
    fn their_photo_turns_the_switch_off() {
        let mut m = playing();
        m.update(Event::Slack(SlackReport::TheirPhoto), 1.0);
        assert!(!m.settings().art_on_photo);
        assert!(!m.panel(1.0).art_on_photo);
    }

    #[test]
    fn custom_emoji_reach_the_status() {
        let mut m = playing();
        let emoji: Emoji = [":am1:", ":am2:", ":am3:", ":b4:", ":b5:", ":applemusic-dark:"].iter().map(|s| s.to_string()).collect();
        m.update(Event::Slack(SlackReport::Connected { name: "Sam".into(), emoji }), 1.0);
        m.update(Event::Slack(SlackReport::TheirStatus), 1.0);
        let status = m.slack_goal(0.0).status.expect("playing");
        assert_eq!(status.line.emoji, ":applemusic-dark:");
        assert!(status.line.text.starts_with(":am1::am3::b4:"), "{}", status.line.text);
    }

    #[test]
    fn nothing_is_asked_before_a_player_is_picked() {
        let mut m = Model::new(settings());
        assert!(m.update(Event::Panel { open: true }, 1.0).is_empty());
        assert_eq!(m.panel(1.0).title, "Pick your player");
        assert!(m.update(Event::Woke, 2.0).is_empty());
        assert_eq!(m.update(Event::PickSource(AM), 3.0), [Effect::Player(AM, 1, ReadAll)]);
        assert_eq!(m.update(Event::Woke, 4.0), [Effect::Player(AM, 1, ReadAll)]);
    }

    #[test]
    fn woke_reads_everything() {
        let mut m = playing();
        assert_eq!(m.update(Event::Woke, 9.0), [Effect::Player(AM, 2, ReadAll)]);
    }

    #[test]
    fn everything_read_before_a_song_change_is_too_late() {
        let mut m = playing();
        m.update(heard(bloom(), Playing::Yes), 10.0);
        let old = Report { playing: Playing::Yes, track: Some(tide()), position: Some(9.9) };
        assert!(m.update(Event::Everything(2, old), 10.1).is_empty());
        assert_eq!(m.panel(10.2).title, "Night Bloom");
    }

    #[test]
    fn a_song_played_from_its_end_starts_over_even_if_we_may_not_read_it() {
        let refused = || Event::Position(2, Err(PlayerError::NotAllowed));
        for (heard_first, again) in [(Playing::Yes, 227.5), (Playing::Yes, 228.5), (Playing::Stopped, 4000.0)] {
            let mut m = playing();
            m.update(heard(tide(), heard_first), 200.0);
            m.update(Event::Position(2, Ok(200.0)), 200.0);
            if heard_first == Playing::Stopped {
                m.update(heard(tide(), Playing::Yes), 200.0);
                m.update(heard(tide(), Playing::Stopped), 228.0);
            }
            m.update(heard(tide(), Playing::Yes), again);
            m.update(refused(), again);
            assert_eq!(position(&m, again + 150.0), 150.0);
        }
    }

    #[test]
    fn an_unrounded_length_is_the_same_song() {
        let mut m = playing();
        let exact = Track { length: Some(228.413), ..tide() };
        let effects = m.update(Event::Everything(2, Report { playing: Playing::Paused, track: Some(exact), position: Some(5.0) }), 5.0);
        assert!(effects.is_empty(), "no new song number and no second cover search");
    }

    #[test]
    fn time_labels() {
        assert_eq!(clock(228.0), "3:48");
        let cases = [
            (97.0, 228.0, "1:37", "-2:11"),
            (99.9, 228.0, "1:39", "-2:09"),
            (0.0, 59.6, "0:00", "-1:00"),
            (3725.0, 4000.0, "1:02:05", "-4:35"),
            (-3.0, 10.0, "0:00", "-0:10"),
        ];
        for (p, l, elapsed, left) in cases {
            let t = Time::new(p, l);
            assert_eq!((t.elapsed.as_str(), t.left.as_str()), (elapsed, left), "{p} of {l}");
        }
    }
}

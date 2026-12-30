use std::collections::VecDeque;

/// Millimetres, origin at the bottom left of the trackpad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mm {
    pub x: f32,
    pub y: f32,
}
#[derive(Clone, Copy, Debug)]
pub struct Finger {
    pub id: i32,
    pub at: Mm,
    /// Long axis of the contact.
    pub size: f32,
}
/// Only fingers that touch the surface.
pub struct Frame<'a> {
    pub t: f64,
    pub pad: Mm,
    pub fingers: &'a [Finger],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Zone {
    Left,
    Right,
    Top,
    Bottom,
    TopCorners,
    Middle,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Motion {
    Slide,
    Tap,
    Hold,
    Circle,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Volume,
    Brightness,
    Scrub,
    PlayPause,
    Tab,
    MicMute,
}

pub struct Gesture {
    /// NSUserDefaults key, after "gesture.". A rename loses the user's choice.
    pub key: &'static str,
    pub label: &'static str,
    pub zone: Zone,
    pub motion: Motion,
    pub action: Action,
    /// Action units per mm for a slide, per degree for a circle.
    pub gain: f32,
    /// A haptic tick each time this many action units go by.
    pub tick: f32,
}

const SIXTEENTH: f32 = 1.0 / 16.0; // one press of a volume key

#[rustfmt::skip]
pub const GESTURES: [Gesture; 7] = [
    Gesture { key: "volume", label: "Left edge: volume", zone: Zone::Left, motion: Motion::Slide, action: Action::Volume, gain: 1.0 / 64.0, tick: SIXTEENTH },
    Gesture { key: "brightness", label: "Right edge: brightness", zone: Zone::Right, motion: Motion::Slide, action: Action::Brightness, gain: 1.0 / 64.0, tick: SIXTEENTH },
    Gesture { key: "scrub", label: "Top edge: scrub the song", zone: Zone::Top, motion: Motion::Slide, action: Action::Scrub, gain: 1.0, tick: 5.0 },
    Gesture { key: "play", label: "Tap a top corner: play or pause", zone: Zone::TopCorners, motion: Motion::Tap, action: Action::PlayPause, gain: 1.0, tick: 1.0 },
    Gesture { key: "knob", label: "Circle: volume knob", zone: Zone::Middle, motion: Motion::Circle, action: Action::Volume, gain: SIXTEENTH / 30.0, tick: SIXTEENTH },
    Gesture { key: "tabs", label: "Bottom edge: switch tab", zone: Zone::Bottom, motion: Motion::Slide, action: Action::Tab, gain: 1.0 / 15.0, tick: 1.0 },
    Gesture { key: "mic", label: "Hold a top corner: mute the microphone", zone: Zone::TopCorners, motion: Motion::Hold, action: Action::MicMute, gain: 1.0, tick: 1.0 },
];

/// The finger nearest the edge lands this close. A fingertip is about 8 mm wide, so its centre
/// is this near only if its side is on the rim.
const NEAR: f32 = 6.0;
/// The other finger lands within this of the same edge.
const FAR_SIDE: f32 = 36.0;
const FAR_TOP: f32 = 16.0;
const CORNER: Mm = Mm { x: 14.0, y: 18.0 };
const LAND: f64 = 0.12;
const SPREAD: f32 = 40.0;
const PALM: f32 = 14.0;
/// Fingers that rest shift up to 2.5 mm as they flatten.
const STILL: f32 = 3.0;
const ARM: f32 = 3.0;
const GIVE_UP: f32 = 6.0;
const TAP_MAX: f64 = 0.25;
const HOLD_MIN: f64 = 0.60;
const QUIET: f64 = 0.50;
/// How long after our tap macOS may still send the secondary click.
const CLICK: f64 = 0.50;
/// The trackpad loses a finger on its rim for a moment. A slide survives a gap this long.
const GAP: f64 = 0.15;
const FULL_TURN: f32 = 330.0;

const ALONG: f32 = 2.5;
const TOGETHER: f32 = 0.4;
const STEP: f32 = 1.5;
const SHARP: f32 = 45.0;
const WINDOW: f64 = 2.0;
const RADIUS: (f32, f32) = (5.0, 25.0);
const ROUND: f32 = 0.6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Began,
    /// Already in the action's units: a share of full volume, seconds, tabs.
    Moved(f32),
    Ended,
    Fired,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Signal {
    pub gesture: usize,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scroll {
    Wheel,
    MayBegin,
    Began,
    Changed,
    Ended,
    Cancelled,
    Momentum { last: bool },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Drop,
    /// Pass it with no movement and this phase.
    PassAsEnded,
    PassAsCancelled,
    PassAsBegan,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rows(pub u16);

impl Rows {
    pub const ALL: Rows = Rows((1u16 << GESTURES.len()) - 1);

    pub fn has(self, i: usize) -> bool {
        i < 16 && (self.0 >> i) & 1 == 1
    }
    pub fn with(self, i: usize, on: bool) -> Rows {
        let bit = 1u16.checked_shl(i as u32).unwrap_or(0);
        Rows(if on { self.0 | bit } else { self.0 & !bit })
    }
    fn find(self, motion: Motion) -> Option<usize> {
        (0..GESTURES.len()).find(|&i| self.has(i) && GESTURES[i].motion == motion)
    }
    fn without(self, motion: Motion) -> Rows {
        (0..GESTURES.len()).fold(self, |rows, i| if GESTURES[i].motion == motion { rows.with(i, false) } else { rows })
    }
}

impl Mm {
    fn minus(self, other: Mm) -> Mm {
        Mm { x: self.x - other.x, y: self.y - other.y }
    }
    fn len(self) -> f32 {
        self.x.hypot(self.y)
    }
}
fn mid([a, b]: [Mm; 2]) -> Mm {
    Mm { x: (a.x + b.x) / 2.0, y: (a.y + b.y) / 2.0 }
}

struct Pair {
    ids: [i32; 2],
    from: [Mm; 2],
    now: [Mm; 2],
    /// The last frame that had both.
    seen: f64,
}

impl Pair {
    fn find(&self, fingers: &[Finger]) -> Option<[Mm; 2]> {
        let at = |id: i32| fingers.iter().find(|f| f.id == id).map(|f| f.at);
        Some([at(self.ids[0])?, at(self.ids[1])?])
    }
    fn moved(&self) -> f32 {
        self.now[0].minus(self.from[0]).len().max(self.now[1].minus(self.from[1]).len())
    }
    fn slide(&self, rows: Rows) -> Option<usize> {
        (0..GESTURES.len()).find(|&i| {
            let zone = GESTURES[i].zone;
            let finger = |k: usize| zone.split(self.now[k].minus(self.from[k])).0;
            let (along, across) = zone.split(mid(self.now).minus(mid(self.from)));
            // A resting thumb drifts a little with the other finger. Both have to travel.
            let (slow, fast) = (finger(0).abs().min(finger(1).abs()), finger(0).abs().max(finger(1).abs()));
            let together = finger(0) * finger(1) > 0.0 && slow >= fast * TOGETHER;
            rows.has(i) && GESTURES[i].motion == Motion::Slide && along.abs() >= ALONG * across.abs() && together
        })
    }
}

struct Turn {
    recent: VecDeque<(f64, f32, Mm)>,
}

impl Turn {
    fn new() -> Turn {
        Turn { recent: VecDeque::new() }
    }
    /// Heading change in degrees, counterclockwise positive.
    fn step(&mut self, t: f64, at: Mm) -> Option<f32> {
        let n = self.recent.len();
        let Some(&(_, _, last)) = self.recent.back() else {
            self.recent.push_back((t, 0.0, at));
            return None;
        };
        let d = at.minus(last);
        if d.len() < STEP {
            return None;
        }
        let change = match self.recent.get(n.wrapping_sub(2)) {
            Some(&(_, _, before)) => wrap(heading(d) - heading(last.minus(before))),
            None => 0.0,
        };
        if change.abs() > SHARP {
            self.recent.clear();
            self.recent.extend([(t, 0.0, last), (t, 0.0, at)]);
            return Some(0.0);
        }
        self.recent.push_back((t, change, at));
        while self.recent.front().is_some_and(|e| t - e.0 > WINDOW) {
            self.recent.pop_front();
        }
        Some(change)
    }
    fn total(&self) -> f32 {
        self.recent.iter().map(|e| e.1).sum()
    }
    fn round(&self) -> bool {
        let n = self.recent.len() as f32;
        let centre = Mm { x: self.recent.iter().map(|e| e.2.x).sum::<f32>() / n, y: self.recent.iter().map(|e| e.2.y).sum::<f32>() / n };
        let radii = self.recent.iter().map(|e| e.2.minus(centre).len());
        let (near, far, sum) = radii.fold((f32::MAX, 0.0f32, 0.0), |(lo, hi, sum), r| (lo.min(r), hi.max(r), sum + r));
        (RADIUS.0..=RADIUS.1).contains(&(sum / n)) && near >= ROUND * far
    }
}

fn heading(d: Mm) -> f32 {
    d.y.atan2(d.x).to_degrees()
}
fn wrap(degrees: f32) -> f32 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

enum Session {
    Idle,
    One { finger: Finger, t: f64 },
    Open { pair: Pair, t: f64, rows: Rows, turn: Turn },
    Won { pair: Pair, row: usize, turn: Turn },
    Over,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Gate {
    Open,
    Shut { told: bool },
    Reopen,
    Glide,
}

pub struct Recogniser {
    on: Rows,
    session: Session,
    gate: Gate,
    click_until: f64,
    click_down: bool,
}

impl Recogniser {
    pub fn new(on: Rows) -> Recogniser {
        Recogniser { on, session: Session::Idle, gate: Gate::Open, click_until: f64::NEG_INFINITY, click_down: false }
    }

    /// `since_key`: seconds since the last key press.
    pub fn frame(&mut self, f: &Frame, since_key: impl Fn() -> f64) -> Option<Signal> {
        let (session, signal) = match std::mem::replace(&mut self.session, Session::Idle) {
            Session::Idle => match f.fingers {
                [] => (Session::Idle, None),
                [first] => (Session::One { finger: *first, t: f.t }, None),
                [first, _] => (self.land(*first, f.t, f, &since_key), None),
                _ => (Session::Over, None),
            },
            Session::One { finger, t } => match f.fingers.len() {
                0 => (Session::Idle, None),
                _ if !f.fingers.iter().any(|g| g.id == finger.id) => (Session::Over, None),
                1 if f.t - t <= LAND => (Session::One { finger, t }, None),
                2 => (self.land(finger, t, f, &since_key), None),
                _ => (Session::Over, None),
            },
            Session::Open { pair, t, rows, turn } => self.open(pair, t, rows, turn, f, &since_key),
            Session::Won { pair, row, turn } => self.won(pair, row, turn, f),
            Session::Over if f.fingers.is_empty() => {
                self.lift();
                (Session::Idle, None)
            }
            Session::Over => (Session::Over, None),
        };
        self.session = session;
        signal
    }

    fn land(&mut self, first: Finger, t: f64, f: &Frame, since_key: &impl Fn() -> f64) -> Session {
        let now = f.fingers.iter().find(|g| g.id == first.id);
        let second = f.fingers.iter().find(|g| g.id != first.id);
        let (Some(now), Some(second)) = (now, second) else {
            return Session::Over;
        };
        let good =
            f.t - t <= LAND && first.at.minus(second.at).len() <= SPREAD && now.size.max(second.size) <= PALM && since_key() >= QUIET;
        let rows =
            (0..GESTURES.len()).fold(Rows(0), |rows, i| rows.with(i, self.on.has(i) && GESTURES[i].zone.holds(f.pad, first.at, second.at)));
        if !good || rows.0 == 0 {
            return Session::Over;
        }
        if (0..GESTURES.len()).any(|i| rows.has(i) && GESTURES[i].zone != Zone::Middle) {
            self.gate = Gate::Shut { told: false };
        }
        let mut turn = Turn::new();
        turn.step(f.t, mid([now.at, second.at]));
        let pair = Pair { ids: [first.id, second.id], from: [first.at, second.at], now: [now.at, second.at], seen: f.t };
        Session::Open { pair, t: f.t, rows, turn }
    }

    fn open(
        &mut self,
        mut pair: Pair,
        t: f64,
        mut rows: Rows,
        mut turn: Turn,
        f: &Frame,
        since_key: &impl Fn() -> f64,
    ) -> (Session, Option<Signal>) {
        let fired = |row| Some(Signal { gesture: row, kind: Kind::Fired });
        let began = |row| Some(Signal { gesture: row, kind: Kind::Began });
        let Some(now) = pair.find(f.fingers) else {
            let tap = rows.find(Motion::Tap).filter(|_| pair.seen - t <= TAP_MAX && pair.moved() < STILL && since_key() >= QUIET);
            if tap.is_some() {
                self.click_until = f.t + CLICK;
            }
            // A finger lost for a moment looks like the first one of a tap to lift.
            if lost(f, pair.seen) {
                return (Session::Open { pair, t, rows, turn }, None);
            }
            self.lift();
            return (after_lift(f), tap.and_then(fired));
        };
        if f.fingers.len() > 2 {
            self.give_up();
            return (Session::Over, None);
        }
        self.click_until = f64::NEG_INFINITY;
        (pair.now, pair.seen) = (now, f.t);
        let moved = pair.moved();
        if rows.find(Motion::Circle).is_some() {
            turn.step(f.t, mid(now));
        }
        if moved >= STILL {
            rows = rows.without(Motion::Tap).without(Motion::Hold);
        }
        if let Some(row) = rows.find(Motion::Hold).filter(|_| f.t - t >= HOLD_MIN) {
            if since_key() >= QUIET {
                return (Session::Over, fired(row));
            }
            self.give_up();
            return (Session::Over, None);
        }
        if moved >= ARM {
            if let Some(row) = pair.slide(rows) {
                pair.now = pair.from;
                return (Session::Won { pair, row, turn }, began(row));
            }
            if moved >= GIVE_UP {
                rows = rows.without(Motion::Slide);
            }
        }
        if let Some(row) = rows.find(Motion::Circle).filter(|_| turn.total().abs() >= FULL_TURN && turn.round()) {
            self.gate = Gate::Shut { told: false };
            return (Session::Won { pair, row, turn }, began(row));
        }
        if rows.0 == 0 {
            self.give_up();
            return (Session::Over, None);
        }
        (Session::Open { pair, t, rows, turn }, None)
    }

    fn won(&mut self, mut pair: Pair, row: usize, mut turn: Turn, f: &Frame) -> (Session, Option<Signal>) {
        let Some(now) = pair.find(f.fingers) else {
            if lost(f, pair.seen) {
                return (Session::Won { pair, row, turn }, None);
            }
            self.lift();
            return (after_lift(f), Some(Signal { gesture: row, kind: Kind::Ended }));
        };
        let g = &GESTURES[row];
        let amount = match g.motion {
            Motion::Circle => turn.step(f.t, mid(now)).map_or(0.0, |change| -change * g.gain),
            _ => g.zone.split(mid(now).minus(mid(pair.now))).0 * g.gain,
        };
        (pair.now, pair.seen) = (now, f.t);
        let signal = (amount != 0.0).then_some(Signal { gesture: row, kind: Kind::Moved(amount) });
        (Session::Won { pair, row, turn }, signal)
    }

    fn lift(&mut self) {
        if let Gate::Shut { .. } = self.gate {
            self.gate = Gate::Glide;
        }
    }

    fn give_up(&mut self) {
        if let Gate::Shut { told } = self.gate {
            self.gate = if told { Gate::Reopen } else { Gate::Open };
        }
    }

    /// Began means the app saw nothing yet, so it is told Cancelled. Changed means it saw a Began,
    /// so it is told Ended.
    pub fn scroll(&mut self, e: Scroll) -> Verdict {
        use self::{Gate as G, Scroll as S, Verdict as V};
        if e == S::Wheel {
            return V::Pass;
        }
        let (verdict, gate) = match (self.gate, e) {
            (G::Open, _) => (V::Pass, G::Open),
            (G::Shut { told: false }, S::MayBegin) => (V::Pass, self.gate),
            (G::Shut { told: false }, S::Began) => (V::PassAsCancelled, G::Shut { told: true }),
            (G::Shut { told: false }, S::Changed) => (V::PassAsEnded, G::Shut { told: true }),
            (G::Shut { .. }, _) => (V::Drop, self.gate),
            (G::Reopen, S::MayBegin | S::Began) => (V::Pass, G::Open),
            (G::Reopen, S::Changed) => (V::PassAsBegan, G::Open),
            (G::Reopen, S::Ended | S::Cancelled) => (V::Drop, G::Open),
            (G::Reopen, _) => (V::Drop, G::Reopen),
            (G::Glide, S::MayBegin | S::Began) => (V::Pass, G::Open),
            (G::Glide, S::Momentum { last: true }) => (V::Drop, G::Open),
            (G::Glide, _) => (V::Drop, G::Glide),
        };
        self.gate = gate;
        verdict
    }

    /// macOS may send a tap's click before our lift frame. It passes then, and the tap does not fire.
    pub fn right_button(&mut self, down: bool, now: f64) -> Verdict {
        if down && now < self.click_until {
            self.click_until = f64::NEG_INFINITY;
            self.click_down = true;
            return Verdict::Drop;
        }
        if down && matches!(self.session, Session::Open { .. }) {
            self.session = Session::Over;
            self.give_up();
            return Verdict::Pass;
        }
        if !down && self.click_down {
            self.click_down = false;
            return Verdict::Drop;
        }
        Verdict::Pass
    }

    /// False during ordinary scrolling and clicking, so those never pass through this process.
    pub fn wants_events(&self, now: f64) -> bool {
        self.gate != Gate::Open || now < self.click_until || self.click_down
    }

    /// For the app without the event tap, which gets no events and so never calls `scroll`.
    pub fn holds_scroll(&self) -> bool {
        matches!(self.gate, Gate::Shut { .. })
    }

    /// The trackpad went away. A gesture that had begun ends, and a tap does not fire.
    pub fn end(mut self) -> Option<Signal> {
        self.switch(Rows(0))
    }

    pub fn set_on(&mut self, on: Rows) {
        self.on = on;
    }

    /// Unlike `set_on`, this also ends what is under way, so it cannot act under the new rows.
    pub fn switch(&mut self, on: Rows) -> Option<Signal> {
        self.on = on;
        if matches!(self.session, Session::Idle | Session::Over) {
            return None;
        }
        self.give_up();
        match std::mem::replace(&mut self.session, Session::Over) {
            Session::Won { row, .. } => Some(Signal { gesture: row, kind: Kind::Ended }),
            _ => None,
        }
    }
}

fn lost(f: &Frame, seen: f64) -> bool {
    !f.fingers.is_empty() && f.t - seen <= GAP
}

fn after_lift(f: &Frame) -> Session {
    if f.fingers.is_empty() { Session::Idle } else { Session::Over }
}

impl Zone {
    fn holds(self, pad: Mm, a: Mm, b: Mm) -> bool {
        let rim = |da: f32, db: f32, far: f32| da.min(db) <= NEAR && da.max(db) <= far;
        let side = |da: f32, db: f32| da.min(db) <= CORNER.x && da.max(db) <= FAR_SIDE;
        match self {
            Zone::Left => rim(a.x, b.x, FAR_SIDE),
            Zone::Right => rim(pad.x - a.x, pad.x - b.x, FAR_SIDE),
            Zone::Top => rim(pad.y - a.y, pad.y - b.y, FAR_TOP),
            Zone::Bottom => rim(a.y, b.y, FAR_TOP),
            Zone::TopCorners => (pad.y - a.y).max(pad.y - b.y) <= CORNER.y && (side(a.x, b.x) || side(pad.x - a.x, pad.x - b.x)),
            Zone::Middle => [Zone::Left, Zone::Right, Zone::Top, Zone::Bottom, Zone::TopCorners].iter().all(|z| !z.holds(pad, a, b)),
        }
    }
    fn split(self, d: Mm) -> (f32, f32) {
        match self {
            Zone::Left | Zone::Right => (d.y, d.x),
            _ => (d.x, d.y),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::{Gate as G, Scroll as S, Verdict as V};

    const PAD: Mm = Mm { x: 124.8, y: 76.8 };
    const DT: f64 = 0.008;

    fn mm(x: f32, y: f32) -> Mm {
        Mm { x, y }
    }
    fn plus(a: Mm, d: Mm) -> Mm {
        mm(a.x + d.x, a.y + d.y)
    }
    fn finger(id: i32, at: Mm) -> Finger {
        Finger { id, at, size: 9.0 }
    }
    fn row(key: &str) -> usize {
        GESTURES.iter().position(|g| g.key == key).expect("a row with this key")
    }
    fn signal(key: &str, kind: Kind) -> Signal {
        Signal { gesture: row(key), kind }
    }
    fn moved(signals: &[Signal]) -> f32 {
        signals.iter().map(|s| if let Kind::Moved(a) = s.kind { a } else { 0.0 }).sum()
    }

    struct Played {
        signals: Vec<Signal>,
        events: Vec<Scroll>,
        answers: Vec<Verdict>,
    }

    fn play(r: &mut Recogniser, a: Mm, b: Mm, secs: f64, path: impl Fn(f32) -> Mm, scrolls: bool) -> Played {
        fn send(r: &mut Recogniser, p: &mut Played, e: Scroll) {
            p.events.push(e);
            p.answers.push(r.scroll(e));
        }
        let mut p = Played { signals: vec![], events: vec![], answers: vec![] };
        p.signals.extend(r.frame(&Frame { t: 0.0, pad: PAD, fingers: &[finger(1, a)] }, || 10.0));
        let n = (secs / DT).round().max(1.0) as usize;
        for i in 0..=n {
            let d = path(i as f32 / n as f32);
            let fingers = [finger(1, plus(a, d)), finger(2, plus(b, d))];
            p.signals.extend(r.frame(&Frame { t: DT * (i + 1) as f64, pad: PAD, fingers: &fingers }, || 10.0));
            if scrolls && i >= 5 {
                send(r, &mut p, if i == 5 { S::Began } else { S::Changed });
            }
        }
        p.signals.extend(r.frame(&Frame { t: DT * (n + 2) as f64, pad: PAD, fingers: &[] }, || 10.0));
        if scrolls {
            for e in [S::Ended, S::Momentum { last: false }, S::Momentum { last: false }, S::Momentum { last: true }] {
                send(r, &mut p, e);
            }
        }
        p
    }
    fn touch(r: &mut Recogniser, a: Mm, b: Mm, secs: f64, path: impl Fn(f32) -> Mm) -> Played {
        play(r, a, b, secs, path, true)
    }
    fn still(r: &mut Recogniser, a: Mm, b: Mm, secs: f64) -> Vec<Signal> {
        play(r, a, b, secs, |_| mm(0.0, 0.0), false).signals
    }
    fn fresh() -> Recogniser {
        Recogniser::new(Rows::ALL)
    }
    fn all_pass(p: &Played) -> bool {
        p.answers.iter().all(|v| *v == V::Pass)
    }

    fn run(r: &mut Recogniser, key: f64, frames: &[(f64, Vec<Finger>)]) -> Vec<Signal> {
        frames.iter().filter_map(|(t, fingers)| r.frame(&Frame { t: *t, pad: PAD, fingers }, || key)).collect()
    }
    fn left_slide(late: f64, size: f32) -> Vec<(f64, Vec<Finger>)> {
        let mut frames = vec![(0.0, vec![finger(1, mm(3.0, 30.0))])];
        for i in 0..40 {
            let y = 30.0 + i as f32;
            frames.push((late + i as f64 * DT, vec![finger(1, mm(3.0, y)), Finger { id: 2, at: mm(22.0, y), size }]));
        }
        frames.push((late + 0.4, vec![]));
        frames
    }

    #[test]
    fn a_trackpad_that_goes_away_ends_the_slide_and_fires_no_tap() {
        let mut r = fresh();
        run(&mut r, 10.0, &left_slide(0.01, 9.0)[..30]);
        assert_eq!(r.end(), Some(signal("volume", Kind::Ended)));
        let mut r = fresh();
        let corner = [finger(1, TOP_LEFT.0), finger(2, TOP_LEFT.1)];
        r.frame(&Frame { t: 9.0, pad: PAD, fingers: &corner }, || 10.0);
        assert_eq!(r.end(), None);
    }

    #[test]
    fn a_change_of_rows_ends_what_is_under_way() {
        let corner = |i: usize| (i as f64 * DT, vec![finger(1, mm(4.0, 70.0)), finger(2, mm(24.0, 70.0))]);
        let hold: Vec<_> = (0..100).map(corner).collect();
        let mut r = Recogniser::new(Rows(0).with(row("mic"), true));
        assert!(run(&mut r, 10.0, &hold[..40]).is_empty());
        assert_eq!(r.switch(Rows::ALL), None);
        assert!(run(&mut r, 10.0, &hold[40..]).is_empty(), "a hold that began under the old rows must not fire");
        run(&mut r, 10.0, &[(1.0, vec![])]);
        assert_eq!(still(&mut r, mm(4.0, 70.0), mm(24.0, 70.0), 0.7), [signal("mic", Kind::Fired)]);

        let slide = left_slide(DT, 9.0);
        assert!(moved(&run(&mut r, 10.0, &slide[..30])) > 0.0);
        assert_eq!(r.switch(Rows::ALL), Some(signal("volume", Kind::Ended)));
        assert!(run(&mut r, 10.0, &slide[30..]).is_empty());
    }

    #[test]
    fn a_hold_with_a_lost_finger_mutes_and_does_not_play() {
        let (a, b) = (finger(1, TOP_LEFT.0), finger(2, TOP_LEFT.1));
        let mut frames: Vec<_> = (0..100).map(|i| (i as f64 * DT, vec![a, b])).collect();
        frames[12].1 = vec![b];
        assert_eq!(run(&mut fresh(), 10.0, &frames), [signal("mic", Kind::Fired)]);
    }

    #[test]
    fn a_tap_whose_fingers_lift_one_by_one_fires_once_and_eats_its_click() {
        let (a, b) = (finger(1, TOP_LEFT.0), finger(2, TOP_LEFT.1));
        for click_between in [false, true] {
            let mut r = fresh();
            let mut signals = run(&mut r, 10.0, &[(0.0, vec![a, b]), (0.1, vec![a, b]), (0.11, vec![b])]);
            if click_between {
                assert_eq!(r.right_button(true, 0.112), V::Drop);
            }
            signals.extend(run(&mut r, 10.0, &[(0.12, vec![])]));
            assert_eq!(signals, [signal("play", Kind::Fired)]);
            if !click_between {
                assert_eq!(r.right_button(true, 0.13), V::Drop);
            }
            assert_eq!(r.right_button(false, 0.14), V::Drop);
        }
    }

    #[test]
    fn a_slide_survives_a_lost_finger_before_it_is_recognised() {
        let mut frames = left_slide(0.01, 9.0);
        for (_, fingers) in &mut frames[2..4] {
            fingers.pop();
        }
        let signals = run(&mut fresh(), 10.0, &frames);
        assert_eq!(signals.first(), Some(&signal("volume", Kind::Began)));
        assert!(moved(&signals) > 0.4, "{}", moved(&signals));
    }

    const LEFT: (Mm, Mm) = (Mm { x: 3.0, y: 30.0 }, Mm { x: 22.0, y: 30.0 });
    const RIGHT: (Mm, Mm) = (Mm { x: 121.8, y: 30.0 }, Mm { x: 102.8, y: 30.0 });
    const TOP: (Mm, Mm) = (Mm { x: 40.0, y: 73.8 }, Mm { x: 60.0, y: 72.8 });
    const BOTTOM: (Mm, Mm) = (Mm { x: 40.0, y: 3.0 }, Mm { x: 60.0, y: 4.0 });
    const TOP_LEFT: (Mm, Mm) = (Mm { x: 7.0, y: 70.8 }, Mm { x: 27.0, y: 71.8 });
    const TOP_RIGHT: (Mm, Mm) = (Mm { x: 117.8, y: 70.8 }, Mm { x: 97.8, y: 71.8 });
    const MIDDLE: (Mm, Mm) = (Mm { x: 50.0, y: 20.0 }, Mm { x: 70.0, y: 20.0 });

    fn circle(degrees: f32, secs: f64, clockwise: bool) -> Played {
        let radius: f32 = 12.0;
        let sign: f32 = if clockwise { -1.0 } else { 1.0 };
        touch(&mut fresh(), mm(64.0, 38.0), mm(84.0, 38.0), secs, move |s| {
            let a = (sign * degrees * s).to_radians();
            mm(radius * a.cos() - radius, radius * a.sin())
        })
    }

    #[test]
    fn straight_slanted_and_up_down_scrolls_in_the_middle_pass() {
        type Path = fn(f32) -> Mm;
        let paths: [(f64, Path); 3] = [
            (0.5, |s| mm(0.0, 40.0 * s)),
            (0.5, |s| mm(20.0 * s, 40.0 * s)),
            (1.2, |s| mm(0.0, 10.0 * (1.0 - (3.0 * std::f32::consts::PI * s).cos()))),
        ];
        for (secs, path) in paths {
            let p = touch(&mut fresh(), MIDDLE.0, MIDDLE.1, secs, path);
            assert!(p.signals.is_empty(), "{:?}", p.signals);
            assert!(all_pass(&p), "{:?}", p.answers);
        }
    }

    #[test]
    fn the_same_landing_10mm_from_the_left_rim_is_a_scroll() {
        let p = touch(&mut fresh(), mm(10.0, 30.0), mm(29.0, 30.0), 0.4, |s| mm(0.0, 32.0 * s));
        assert!(p.signals.is_empty());
        assert!(all_pass(&p));
    }

    #[test]
    fn left_edge_up_32mm_is_half_the_volume_and_the_page_stays_still() {
        let p = touch(&mut fresh(), LEFT.0, LEFT.1, 0.4, |s| mm(0.0, 32.0 * s));
        assert_eq!(p.signals.first(), Some(&signal("volume", Kind::Began)));
        assert_eq!(p.signals.last(), Some(&signal("volume", Kind::Ended)));
        assert!(p.signals.iter().all(|s| s.gesture == row("volume")));
        assert!((moved(&p.signals) - 0.5).abs() < 1e-4, "{}", moved(&p.signals));
        assert_eq!(p.answers[0], V::PassAsCancelled);
        assert!(p.answers[1..].iter().all(|v| *v == V::Drop), "{:?}", p.answers);
    }

    #[test]
    fn sliding_down_lowers_the_volume() {
        let p = touch(&mut fresh(), LEFT.0, LEFT.1, 0.4, |s| mm(0.0, -16.0 * s));
        assert!((moved(&p.signals) + 0.25).abs() < 1e-4);
    }

    #[test]
    fn right_edge_inward_is_notification_center_and_reopens() {
        let p = touch(&mut fresh(), RIGHT.0, RIGHT.1, 0.3, |s| mm(-30.0 * s, 0.0));
        assert!(p.signals.is_empty());
        assert_eq!(p.answers[0], V::PassAsCancelled);
        let began = p.answers.iter().position(|v| *v == V::PassAsBegan).expect("the scroll starts late");
        assert_eq!(p.events[began], S::Changed);
        assert!(p.answers[1..began].iter().all(|v| *v == V::Drop));
        assert!(p.answers[began + 1..].iter().all(|v| *v == V::Pass));
    }

    #[test]
    fn a_corner_held_for_0_2_0_4_and_0_7_seconds() {
        for (a, b) in [TOP_LEFT, TOP_RIGHT] {
            let mut r = fresh();
            assert_eq!(still(&mut r, a, b, 0.2), vec![signal("play", Kind::Fired)]);
            assert!(still(&mut r, a, b, 0.4).is_empty());
            assert_eq!(still(&mut r, a, b, 0.7), vec![signal("mic", Kind::Fired)]);
        }
    }

    #[test]
    fn a_corner_tap_eats_one_right_click_and_the_next_passes() {
        let mut r = fresh();
        assert_eq!(still(&mut r, TOP_LEFT.0, TOP_LEFT.1, 0.2), vec![signal("play", Kind::Fired)]);
        assert!(r.wants_events(0.3));
        assert_eq!(r.right_button(true, 0.3), V::Drop);
        assert_eq!(r.right_button(false, 0.32), V::Drop);
        assert_eq!(r.right_button(true, 0.4), V::Pass);
        assert_eq!(r.right_button(false, 0.42), V::Pass);
    }

    #[test]
    fn a_real_press_with_both_fingers_down_passes_and_the_tap_does_not_fire() {
        let mut r = fresh();
        let (a, b) = TOP_LEFT;
        assert_eq!(r.frame(&Frame { t: 0.0, pad: PAD, fingers: &[finger(1, a)] }, || 10.0), None);
        assert_eq!(r.frame(&Frame { t: DT, pad: PAD, fingers: &[finger(1, a), finger(2, b)] }, || 10.0), None);
        assert_eq!(r.right_button(true, 0.05), V::Pass);
        assert_eq!(r.frame(&Frame { t: 0.1, pad: PAD, fingers: &[] }, || 10.0), None);
        assert_eq!(r.right_button(false, 0.11), V::Pass);
    }

    #[test]
    fn the_glide_after_a_slide_is_dropped_and_the_next_scroll_passes() {
        let mut r = fresh();
        let slide = touch(&mut r, LEFT.0, LEFT.1, 0.4, |s| mm(0.0, 32.0 * s));
        let glide = &slide.answers[slide.answers.len() - 4..];
        assert_eq!(glide, [V::Drop; 4]);
        assert!(!r.wants_events(10.0));
        let scroll = touch(&mut r, MIDDLE.0, MIDDLE.1, 0.4, |s| mm(0.0, 30.0 * s));
        assert!(all_pass(&scroll));
    }

    #[test]
    fn a_new_scroll_opens_the_gate_when_no_glide_came() {
        let mut r = fresh();
        r.gate = G::Glide;
        let scroll = touch(&mut r, MIDDLE.0, MIDDLE.1, 0.4, |s| mm(0.0, 30.0 * s));
        assert!(all_pass(&scroll));
    }

    #[test]
    fn each_of_the_seven_rows_fires_from_a_clean_example() {
        let slide = |(a, b): (Mm, Mm), d: Mm| touch(&mut fresh(), a, b, 0.3, move |s| mm(d.x * s, d.y * s)).signals;
        let first = |signals: Vec<Signal>| signals.first().copied();
        assert_eq!(first(slide(LEFT, mm(0.0, 20.0))), Some(signal("volume", Kind::Began)));
        assert_eq!(first(slide(RIGHT, mm(0.0, 20.0))), Some(signal("brightness", Kind::Began)));
        assert_eq!(first(slide(TOP, mm(20.0, 0.0))), Some(signal("scrub", Kind::Began)));
        assert_eq!(first(still(&mut fresh(), TOP_LEFT.0, TOP_LEFT.1, 0.1)), Some(signal("play", Kind::Fired)));
        assert_eq!(first(circle(400.0, 1.4, true).signals), Some(signal("knob", Kind::Began)));
        assert_eq!(first(slide(BOTTOM, mm(20.0, 0.0))), Some(signal("tabs", Kind::Began)));
        assert_eq!(first(still(&mut fresh(), TOP_LEFT.0, TOP_LEFT.1, 0.8)), Some(signal("mic", Kind::Fired)));
    }

    #[test]
    fn an_edge_slide_holds_the_scroll_until_the_lift_and_a_plain_scroll_never_does() {
        for (first, holds) in [(LEFT.0, true), (MIDDLE.0, false)] {
            let mut r = fresh();
            let at = |y: f32| [finger(1, plus(first, mm(0.0, y))), finger(2, plus(first, mm(19.0, y)))];
            run(&mut r, 10.0, &[(0.0, at(0.0)[..1].to_vec()), (0.01, at(0.0).to_vec())]);
            assert_eq!(r.holds_scroll(), holds);
            run(&mut r, 10.0, &[(0.02, at(5.0).to_vec()), (0.03, at(10.0).to_vec())]);
            assert_eq!(r.holds_scroll(), holds);
            run(&mut r, 10.0, &[(0.04, vec![])]);
            assert!(!r.holds_scroll());
        }
    }

    #[test]
    fn a_slide_survives_a_finger_lost_on_the_rim_but_not_a_lifted_one() {
        for (gap, ended) in [(5, 0), (30, 1)] {
            let mut frames = left_slide(0.0, 9.0);
            frames.pop();
            for (_, fingers) in &mut frames[8..8 + gap] {
                fingers.truncate(1);
            }
            let signals = run(&mut fresh(), 10.0, &frames);
            assert_eq!(signals.iter().filter(|s| s.kind == Kind::Ended).count(), ended, "gap of {gap} frames");
            if ended == 0 {
                assert!((moved(&signals) - 39.0 / 64.0).abs() < 0.01, "{}", moved(&signals));
            }
        }
    }

    #[test]
    fn a_resting_thumb_that_drifts_never_slides() {
        let mut frames = vec![(0.0, vec![finger(1, mm(121.0, 30.0))])];
        for i in 0..40 {
            let y = i as f32;
            frames.push((0.01 + f64::from(i) * DT, vec![finger(1, mm(121.0, 30.0 + 0.1 * y)), finger(2, mm(100.0, 30.0 + y))]));
        }
        assert!(run(&mut fresh(), 10.0, &frames).is_empty());
    }

    #[test]
    fn a_row_switched_off_never_fires() {
        let mut r = Recogniser::new(Rows::ALL.with(row("volume"), false));
        let p = touch(&mut r, LEFT.0, LEFT.1, 0.4, |s| mm(0.0, 32.0 * s));
        assert!(p.signals.is_empty());
        assert!(all_pass(&p));
    }

    #[test]
    fn no_two_rows_can_win_one_landing_with_one_motion() {
        let kind = |i: usize| (GESTURES[i].motion, GESTURES[i].zone.split(mm(1.0, 0.0)).0 == 0.0);
        let points: Vec<Mm> = (0..=31).flat_map(|i| (0..=19).map(move |j| mm(i as f32 * 4.0, j as f32 * 4.0))).collect();
        for &a in &points {
            for &b in &points {
                if a.minus(b).len() > SPREAD {
                    continue;
                }
                let holding: Vec<usize> = (0..GESTURES.len()).filter(|&i| GESTURES[i].zone.holds(PAD, a, b)).collect();
                for (k, &i) in holding.iter().enumerate() {
                    for &j in &holding[k + 1..] {
                        assert_ne!(kind(i), kind(j), "{} and {} both hold {a:?} {b:?}", GESTURES[i].key, GESTURES[j].key);
                    }
                }
            }
        }
        let (a, b) = (mm(3.0, 73.8), mm(22.0, 72.8));
        let down = touch(&mut fresh(), a, b, 0.3, |s| mm(0.0, -20.0 * s)).signals;
        assert_eq!(down.first(), Some(&signal("volume", Kind::Began)));
        assert!(down.iter().all(|s| s.gesture == row("volume")));
        let across = touch(&mut fresh(), a, b, 0.3, |s| mm(20.0 * s, 0.0)).signals;
        assert_eq!(across.first(), Some(&signal("scrub", Kind::Began)));
        assert!(across.iter().all(|s| s.gesture == row("scrub")));
    }

    #[test]
    fn the_left_slide_helper_wins_when_nothing_is_wrong() {
        let signals = run(&mut fresh(), 10.0, &left_slide(DT, 9.0));
        assert_eq!(signals.first(), Some(&signal("volume", Kind::Began)));
        assert!((moved(&signals) - 39.0 / 64.0).abs() < 1e-4);
    }

    #[test]
    fn a_third_finger_before_a_win_ends_the_session() {
        let mut frames = left_slide(DT, 9.0);
        for (_, fingers) in frames.iter_mut().skip(3).filter(|(_, f)| !f.is_empty()) {
            fingers.push(finger(3, mm(60.0, 20.0)));
        }
        assert!(run(&mut fresh(), 10.0, &frames).is_empty());
    }

    #[test]
    fn a_third_finger_after_a_win_is_ignored() {
        let mut frames = left_slide(DT, 9.0);
        for (_, fingers) in frames.iter_mut().skip(10).filter(|(_, f)| !f.is_empty()) {
            fingers.push(finger(3, mm(60.0, 20.0)));
        }
        let signals = run(&mut fresh(), 10.0, &frames);
        assert!((moved(&signals) - 39.0 / 64.0).abs() < 1e-4);
        assert_eq!(signals.last(), Some(&signal("volume", Kind::Ended)));
    }

    #[test]
    fn a_second_finger_that_lands_late_is_pointing() {
        assert!(run(&mut fresh(), 10.0, &left_slide(0.2, 9.0)).is_empty());
    }

    #[test]
    fn a_palm_never_starts_a_gesture() {
        assert!(run(&mut fresh(), 10.0, &left_slide(DT, 20.0)).is_empty());
    }

    #[test]
    fn a_key_pressed_just_before_blocks_it() {
        assert!(run(&mut fresh(), 0.1, &left_slide(DT, 9.0)).is_empty());
    }

    #[test]
    fn a_key_pressed_during_a_hold_blocks_the_microphone() {
        let (a, b) = TOP_LEFT;
        let mut r = fresh();
        let mut key = 10.0;
        let mut signals = vec![];
        for i in 0..100 {
            let fingers = if i == 0 { vec![finger(1, a)] } else { vec![finger(1, a), finger(2, b)] };
            if i == 50 {
                key = 0.1;
            }
            signals.extend(r.frame(&Frame { t: i as f64 * DT, pad: PAD, fingers: &fingers }, || key));
        }
        assert!(signals.is_empty());
    }

    #[test]
    fn a_full_circle_turns_the_knob_and_clockwise_is_louder() {
        for clockwise in [true, false] {
            let p = circle(540.0, 1.8, clockwise);
            assert_eq!(p.signals.first(), Some(&signal("knob", Kind::Began)));
            assert_eq!(p.signals.last(), Some(&signal("knob", Kind::Ended)));
            let sum = moved(&p.signals);
            assert!(if clockwise { sum > 0.3 } else { sum < -0.3 }, "{sum}");
            let shut = p.answers.iter().position(|v| *v != V::Pass).expect("the circle shuts the gate");
            assert_eq!(p.answers[shut], V::PassAsEnded);
            assert!(p.answers[shut + 1..].iter().all(|v| *v == V::Drop));
        }
    }

    #[test]
    fn a_turn_of_330_degrees_wins_and_300_does_not() {
        for clockwise in [true, false] {
            assert_eq!(circle(360.0, 1.2, clockwise).signals.first(), Some(&signal("knob", Kind::Began)));
            let short = circle(300.0, 1.0, clockwise);
            assert!(short.signals.is_empty());
            assert!(all_pass(&short));
        }
    }

    #[test]
    fn a_long_slide_on_the_bottom_edge_switches_one_tab_per_15mm() {
        let p = touch(&mut fresh(), BOTTOM.0, BOTTOM.1, 0.5, |s| mm(45.0 * s, 0.0));
        assert!((moved(&p.signals) - 3.0).abs() < 1e-4);
    }

    #[test]
    fn scroll_table() {
        let shut = G::Shut { told: false };
        let told = G::Shut { told: true };
        let events =
            [S::Wheel, S::MayBegin, S::Began, S::Changed, S::Ended, S::Cancelled, S::Momentum { last: false }, S::Momentum { last: true }];
        let table: [(G, [(V, G); 8]); 5] = [
            (G::Open, [(V::Pass, G::Open); 8]),
            (
                shut,
                [
                    (V::Pass, shut),
                    (V::Pass, shut),
                    (V::PassAsCancelled, told),
                    (V::PassAsEnded, told),
                    (V::Drop, shut),
                    (V::Drop, shut),
                    (V::Drop, shut),
                    (V::Drop, shut),
                ],
            ),
            (
                told,
                [
                    (V::Pass, told),
                    (V::Drop, told),
                    (V::Drop, told),
                    (V::Drop, told),
                    (V::Drop, told),
                    (V::Drop, told),
                    (V::Drop, told),
                    (V::Drop, told),
                ],
            ),
            (
                G::Reopen,
                [
                    (V::Pass, G::Reopen),
                    (V::Pass, G::Open),
                    (V::Pass, G::Open),
                    (V::PassAsBegan, G::Open),
                    (V::Drop, G::Open),
                    (V::Drop, G::Open),
                    (V::Drop, G::Reopen),
                    (V::Drop, G::Reopen),
                ],
            ),
            (
                G::Glide,
                [
                    (V::Pass, G::Glide),
                    (V::Pass, G::Open),
                    (V::Pass, G::Open),
                    (V::Drop, G::Glide),
                    (V::Drop, G::Glide),
                    (V::Drop, G::Glide),
                    (V::Drop, G::Glide),
                    (V::Drop, G::Open),
                ],
            ),
        ];
        for (gate, cells) in table {
            for (e, (verdict, next)) in events.into_iter().zip(cells) {
                let mut r = fresh();
                r.gate = gate;
                assert_eq!(r.wants_events(0.0), gate != G::Open);
                assert_eq!((r.scroll(e), r.gate), (verdict, next), "{gate:?} {e:?}");
            }
        }
    }

    #[test]
    fn rows_bits() {
        assert_eq!(Rows::ALL, Rows(0b111_1111));
        let off = Rows::ALL.with(2, false);
        assert!(!off.has(2) && off.has(1) && off.has(3));
        assert_eq!(off.with(2, true), Rows::ALL);
        assert!(!Rows::ALL.has(20));
    }
}

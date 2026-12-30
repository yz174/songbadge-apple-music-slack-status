use crate::{
    model::{Art, SongNo},
    source::SourceId,
    status::{Emoji, Line},
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone)]
pub struct SlackGoal {
    pub status: Option<Status>,
    pub photo: PhotoGoal,
}
#[derive(Clone)]
pub struct Status {
    pub line: Line,
    /// Unix seconds. Slack clears the status then. 0 is never.
    pub expires: i64,
}
impl Status {
    /// Within 5 s, so a position reading does not cause a write.
    fn ends_at(&self, expires: i64) -> bool {
        (self.expires - expires).abs() <= 5
    }
}
/// Seconds the status outlives its song, so the next one is up before Slack clears it.
pub const LINGER: i64 = 120;
#[derive(Clone)]
pub enum PhotoGoal {
    Theirs,
    NotYet,
    Cover(SongNo, SourceId, Arc<Art>),
}
impl SlackGoal {
    pub const NOTHING: SlackGoal = SlackGoal { status: None, photo: PhotoGoal::Theirs };
    pub fn same(&self, other: &SlackGoal) -> bool {
        let status = match (&self.status, &other.status) {
            (None, None) => true,
            (Some(a), Some(b)) => a.line.same(&b.line) && a.ends_at(b.expires),
            _ => false,
        };
        let photo = match (&self.photo, &other.photo) {
            (PhotoGoal::Theirs, PhotoGoal::Theirs) | (PhotoGoal::NotYet, PhotoGoal::NotYet) => true,
            (PhotoGoal::Cover(a, _, x), PhotoGoal::Cover(b, _, y)) => a == b && Arc::ptr_eq(x, y),
            _ => false,
        };
        status && photo
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SlackReport {
    NotConnected,
    Connected {
        name: String,
        emoji: Emoji,
    },
    TheirStatus,
    TheirPhoto,
    /// Our cover is up and the saved original is gone.
    LostPhoto,
    /// They asked to disconnect, and our cover could not be taken down.
    StillConnected,
    BadToken,
    /// A new token did not work, and the login from before still does.
    OldLogin,
    Retrying,
}

pub struct Remote {
    pub line: Line,
    pub expires: i64,
    pub avatar: String,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Ledger {
    pub status: StatusLedger,
    pub photo: PhotoLedger,
}

/// Two slots, because a failed request leaves the older line on Slack and it is still ours.
#[derive(Default, Serialize, Deserialize)]
pub struct StatusLedger {
    pub sending: Option<Line>,
    pub confirmed: Option<Line>,
}

#[derive(Serialize, Deserialize)]
pub enum PhotoLedger {
    /// `hash` is Slack's for the photo we last put back. Slack compresses every upload again, so a match reuses the saved file.
    Theirs {
        kept: Option<Kept>,
    },
    Ours(Held),
}
impl Default for PhotoLedger {
    fn default() -> Self {
        PhotoLedger::Theirs { kept: None }
    }
}
#[derive(Serialize, Deserialize)]
pub struct Kept {
    pub hash: String,
}
#[derive(Serialize, Deserialize)]
pub struct Held {
    /// Slack's hash before our upload. Any other hash after a cover is ours.
    #[serde(default)]
    pub before: String,
    /// The upload puts their own photo back, so any other hash after it is theirs.
    #[serde(default)]
    pub restoring: bool,
    pub ours: Option<String>,
    /// None until the upload went through. Not saved, because song numbers restart at every launch.
    #[serde(skip)]
    pub up: Option<SongNo>,
}

#[derive(Debug, PartialEq)]
pub enum StatusStep {
    Leave,
    Write,
    Clear,
    TheirsNow,
}

pub fn plan_status(goal: Option<&Status>, remote: &Remote, ledger: &StatusLedger) -> StatusStep {
    let ours = remote.line.is_empty() || [&ledger.sending, &ledger.confirmed].into_iter().flatten().any(|l| remote.line.same(l));
    match goal {
        Some(g) if remote.line.same(&g.line) => {
            if g.ends_at(remote.expires) {
                StatusStep::Leave
            } else {
                StatusStep::Write
            }
        }
        _ if !ours => StatusStep::TheirsNow,
        Some(_) => StatusStep::Write,
        None if remote.line.is_empty() => StatusStep::Leave,
        None => StatusStep::Clear,
    }
}

#[derive(Debug, PartialEq)]
pub enum PhotoStep {
    Leave,
    Show,
    Restore,
    TheirsNow,
}

pub fn plan_photo(goal: &PhotoGoal, remote: &Remote, ledger: &PhotoLedger) -> PhotoStep {
    match (ledger, goal) {
        (_, PhotoGoal::NotYet) => PhotoStep::Leave,
        (PhotoLedger::Theirs { .. }, PhotoGoal::Theirs) => PhotoStep::Leave,
        (PhotoLedger::Theirs { .. }, PhotoGoal::Cover(..)) => PhotoStep::Show,
        (PhotoLedger::Ours(held), _) if held.ours.as_ref().is_some_and(|h| *h != remote.avatar) => PhotoStep::TheirsNow,
        (PhotoLedger::Ours(held), PhotoGoal::Cover(song, ..)) if held.up == Some(*song) => PhotoStep::Leave,
        (PhotoLedger::Ours(_), PhotoGoal::Cover(..)) => PhotoStep::Show,
        (PhotoLedger::Ours(_), PhotoGoal::Theirs) => PhotoStep::Restore,
    }
}

/// Slack allows 10 profile updates a minute. Normal writes stop at 8 so that a quit can still
/// clear and restore.
#[derive(Clone, Default)]
pub struct Budget {
    recent: Vec<f64>,
}
impl Budget {
    pub const NORMAL: usize = 8;
    pub const AT_QUIT: usize = 10;
    /// Err(when): full until then.
    pub fn take(&mut self, limit: usize, now: f64) -> Result<(), f64> {
        self.recent.retain(|&t| now - t < 60.0);
        if self.recent.len() >= limit {
            return Err(self.recent.iter().copied().fold(f64::INFINITY, f64::min) + 60.0);
        }
        self.recent.push(now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Pixels;

    fn line(text: &str) -> Line {
        Line { text: text.into(), emoji: if text.is_empty() { String::new() } else { ":cd:".into() } }
    }
    fn remote(text: &str, avatar: &str) -> Remote {
        Remote { line: line(text), expires: 100, avatar: avatar.into() }
    }
    fn art() -> Arc<Art> {
        let p = || Pixels { width: 1, height: 1, rgba: vec![0; 4] };
        Arc::new(Art { encoded: vec![], cover: p(), glow: p() })
    }

    #[test]
    fn every_row_of_plan_status() {
        use StatusStep::*;
        let goal = Status { line: line("Spinning Tom & Jerry"), expires: 100 };
        let ledger =
            StatusLedger { sending: Some(line("Slow Tide by Coral Avenue")), confirmed: Some(line("Night Bloom by Violet Static")) };
        let cases = [
            (Some(&goal), "Spinning Tom &amp; Jerry", Leave),
            (Some(&goal), "", Write),
            (Some(&goal), "Slow Tide by Coral Avenue", Write),
            (Some(&goal), "Night Bloom by Violet Static", Write),
            (Some(&goal), "In a meeting", TheirsNow),
            (None, "Slow Tide by Coral Avenue", Clear),
            (None, "Night Bloom by Violet Static", Clear),
            (None, "", Leave),
            (None, "In a meeting", TheirsNow),
        ];
        for (goal, shown, step) in cases {
            assert_eq!(plan_status(goal, &remote(shown, "h"), &ledger), step, "{shown:?}");
        }
        assert_eq!(plan_status(Some(&goal), &remote("Slow Tide by Coral Avenue", "h"), &StatusLedger::default()), TheirsNow);
    }

    #[test]
    fn the_same_song_with_a_new_end_is_written_again() {
        let shown = remote("Slow Tide by Coral Avenue", "h");
        let ledger = StatusLedger { sending: None, confirmed: Some(shown.line.clone()) };
        let goal = |expires| Status { line: shown.line.clone(), expires };
        assert_eq!(plan_status(Some(&goal(104)), &shown, &ledger), StatusStep::Leave);
        assert_eq!(plan_status(Some(&goal(190)), &shown, &ledger), StatusStep::Write, "after a jump back or a repeat");
    }

    #[test]
    fn every_row_of_plan_photo() {
        use PhotoStep::*;
        let a = art();
        let theirs = PhotoLedger::Theirs { kept: Some(Kept { hash: "mine".into() }) };
        let held = |ours: Option<&str>| {
            PhotoLedger::Ours(Held { before: "theirs".into(), restoring: false, up: Some(3), ours: ours.map(String::from) })
        };
        let cover = |song| PhotoGoal::Cover(song, SourceId::AppleMusic, a.clone());
        let cases = [
            (PhotoGoal::NotYet, held(Some("other")), Leave),
            (PhotoGoal::NotYet, PhotoLedger::default(), Leave),
            (PhotoGoal::Theirs, theirs, Leave),
            (cover(3), PhotoLedger::default(), Show),
            (cover(4), held(Some("other")), TheirsNow),
            (PhotoGoal::Theirs, held(Some("other")), TheirsNow),
            (cover(3), held(Some("ours")), Leave),
            (cover(3), held(None), Leave),
            (cover(4), held(Some("ours")), Show),
            (cover(4), held(None), Show),
            (PhotoGoal::Theirs, held(Some("ours")), Restore),
            (PhotoGoal::Theirs, held(None), Restore),
        ];
        for (i, (goal, ledger, step)) in cases.into_iter().enumerate() {
            assert_eq!(plan_photo(&goal, &remote("", "ours"), &ledger), step, "row {i}");
        }
    }

    #[test]
    fn budget_keeps_two_for_quitting() {
        let mut b = Budget::default();
        for i in 0..8 {
            assert_eq!(b.take(Budget::NORMAL, i as f64), Ok(()));
        }
        assert_eq!(b.take(Budget::NORMAL, 10.0), Err(60.0));
        assert_eq!(b.take(Budget::AT_QUIT, 10.0), Ok(()));
        assert_eq!(b.take(Budget::AT_QUIT, 11.0), Ok(()));
        assert_eq!(b.take(Budget::AT_QUIT, 12.0), Err(60.0));
        assert_eq!(b.take(Budget::NORMAL, 60.0), Err(61.0), "only the first one has aged out");
        assert_eq!(b.take(Budget::NORMAL, 68.0), Ok(()));
    }

    #[test]
    fn goals_within_five_seconds_are_the_same() {
        let a = art();
        let goal = |expires, song| SlackGoal {
            status: Some(Status { line: line("Slow Tide by Coral Avenue"), expires }),
            photo: PhotoGoal::Cover(song, SourceId::Spotify, a.clone()),
        };
        assert!(goal(100, 1).same(&goal(105, 1)));
        assert!(!goal(100, 1).same(&goal(106, 1)));
        assert!(!goal(100, 1).same(&goal(100, 2)));
        assert!(!goal(100, 1).same(&SlackGoal::NOTHING));
        assert!(SlackGoal::NOTHING.same(&SlackGoal::NOTHING));
        let other_art = SlackGoal { photo: PhotoGoal::Cover(1, SourceId::Spotify, art()), ..goal(100, 1) };
        assert!(!goal(100, 1).same(&other_art));
    }
}

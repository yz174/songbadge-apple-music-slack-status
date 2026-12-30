use crate::{model::Event, source::SourceId};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    Loading,
    Hello,
    Choose,
    Asking(SourceId),
    Waiting(SourceId),
    Finding,
    Song,
    Landing,
    Ring,
    #[default]
    Over,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Ready,
    Start,
    Pick(SourceId),
    Answered,
    Song,
    NoSong,
    Skip,
    Late,
    Broken,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    ShowPage,
    AskPermission(SourceId),
    /// They are off while the scene is open.
    AllowGestures,
    Follow(Option<SourceId>),
    OpenPanel,
    CloseScene,
}

impl Stage {
    pub fn next(self, input: Input) -> Option<(Stage, Vec<Do>)> {
        use Do::*;
        use Stage::*;
        Some(match (self, input) {
            (Loading, Input::Ready) => (Hello, vec![ShowPage]),
            (Hello, Input::Start) => (Choose, vec![ShowPage]),
            (Hello | Choose, Input::Skip) => (Landing, vec![Follow(None), ShowPage]),
            (Choose, Input::Pick(s)) => (Asking(s), vec![ShowPage, AskPermission(s)]),
            (Asking(s), Input::Answered) => (Finding, vec![ShowPage, Follow(Some(s))]),
            (Asking(s), Input::Skip | Input::Late | Input::Broken) => (Waiting(s), vec![CloseScene, AllowGestures]),
            (Waiting(s), Input::Answered) => (Over, vec![Follow(Some(s)), OpenPanel]),
            (Finding, Input::Song) => (Song, vec![ShowPage]),
            (Finding, Input::NoSong | Input::Skip | Input::Late) | (Song, Input::Skip | Input::Late) => (Landing, vec![ShowPage]),
            (Landing, Input::Late) => (Ring, vec![AllowGestures, OpenPanel]),
            (Loading, Input::Late) | (Loading | Hello | Choose, Input::Broken) => {
                (Over, vec![Follow(None), AllowGestures, OpenPanel, CloseScene])
            }
            (Finding | Song | Landing, Input::Broken) => (Over, vec![AllowGestures, OpenPanel, CloseScene]),
            (Ring, Input::Late | Input::Broken) => (Over, vec![CloseScene]),
            _ => return None,
        })
    }

    pub fn limit(self, reduce_motion: bool) -> Option<Duration> {
        let ms = match self {
            Stage::Loading => 5000,
            Stage::Asking(_) => 60_000,
            Stage::Finding => 4000,
            Stage::Song if reduce_motion => 2500,
            Stage::Song => 4600,
            Stage::Landing if reduce_motion => 300,
            // As long as the flight in scene.js.
            Stage::Landing => 1100,
            Stage::Ring if reduce_motion => 100,
            Stage::Ring => 1500,
            _ => return None,
        };
        Some(Duration::from_millis(ms))
    }

    pub fn takes_clicks(self) -> bool {
        matches!(self, Stage::Hello | Stage::Choose | Stage::Finding | Stage::Song)
    }
}

pub fn heard(event: &Event) -> Option<Input> {
    match event {
        Event::Everything(_, report) if report.track.is_none() => Some(Input::NoSong),
        Event::Position(_, Err(_)) => Some(Input::NoSong),
        Event::Cover(..) => Some(Input::Song),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// AppKit's areas, y up. The note's middle from the screen's top left, y down.
pub fn landing(note: Area, screen: Area, notch: Option<(f64, f64)>) -> Option<(f64, f64)> {
    let mid = note.x + note.w / 2.0;
    let y = screen.y + screen.h - (note.y + note.h / 2.0);
    let hidden = note.w <= 0.0
        || note.h <= 0.0
        || !(screen.x..=screen.x + screen.w).contains(&mid)
        || !(-note.h..=note.h).contains(&y)
        || notch.is_some_and(|(left, right)| note.x < right && note.x + note.w > left);
    // A hidden menu bar puts the note above the screen.
    (!hidden).then_some((mid - screen.x, y.max(0.0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PlayerError, Playing, Report, Track};
    use Stage::*;

    const AM: SourceId = SourceId::AppleMusic;
    const SP: SourceId = SourceId::Spotify;
    const STAGES: [Stage; 12] =
        [Loading, Hello, Choose, Asking(AM), Asking(SP), Waiting(AM), Waiting(SP), Finding, Song, Landing, Ring, Over];
    const INPUTS: [Input; 10] = [
        Input::Ready,
        Input::Start,
        Input::Pick(AM),
        Input::Pick(SP),
        Input::Answered,
        Input::Song,
        Input::NoSong,
        Input::Skip,
        Input::Late,
        Input::Broken,
    ];

    fn walk(stage: Stage, done: &[Do]) {
        let count = |want: fn(&Do) -> bool| done.iter().filter(|d| want(d)).count();
        let counts = [
            count(|d| matches!(d, Do::Follow(_))),
            count(|d| *d == Do::OpenPanel),
            count(|d| *d == Do::CloseScene),
            count(|d| *d == Do::AllowGestures),
        ];
        assert!(counts.iter().all(|&n| n <= 1), "one of them twice in {done:?}");
        assert!(stage != Over || counts == [1; 4], "one missing at Over after {done:?}");
        for input in INPUTS {
            let Some((to, todo)) = stage.next(input) else { continue };
            for d in &todo {
                if let Do::AskPermission(s) = d {
                    assert_eq!(input, Input::Pick(*s), "{stage:?} asked after {input:?}");
                }
            }
            walk(to, &[done, todo.as_slice()].concat());
        }
    }

    #[test]
    fn every_way_through_asks_only_after_a_pick_and_ends_each_part_once() {
        walk(Loading, &[]);
    }

    #[test]
    fn waiting_too_long_ends_everything_but_the_questions() {
        for stage in STAGES {
            assert_eq!(stage.limit(false).is_some(), stage.next(Input::Late).is_some(), "{stage:?}");
            assert_eq!(stage.limit(false).is_some(), stage.limit(true).is_some(), "{stage:?}");
            let mut now = stage;
            while let Some((to, _)) = now.next(Input::Late) {
                now = to;
            }
            match stage {
                Hello | Choose | Waiting(_) => assert_eq!(now, stage),
                Asking(s) => assert_eq!(now, Waiting(s), "the macOS prompt is still open"),
                _ => assert_eq!(now, Over, "{stage:?}"),
            }
        }
    }

    #[test]
    fn an_answer_after_the_scene_closed_still_opens_the_panel() {
        let (stage, todo) = Choose.next(Input::Pick(SP)).expect("a pick");
        assert_eq!(todo, [Do::ShowPage, Do::AskPermission(SP)], "the level drops before the prompt");
        let (stage, todo) = stage.next(Input::Skip).expect("escape while macOS asks");
        assert_eq!((stage, todo), (Waiting(SP), vec![Do::CloseScene, Do::AllowGestures]));
        assert_eq!(stage.next(Input::Answered), Some((Over, vec![Do::Follow(Some(SP)), Do::OpenPanel])));
    }

    #[test]
    fn a_broken_page_skips_to_the_end() {
        assert_eq!(Hello.next(Input::Broken), Some((Over, vec![Do::Follow(None), Do::AllowGestures, Do::OpenPanel, Do::CloseScene])));
        assert_eq!(Song.next(Input::Broken), Some((Over, vec![Do::AllowGestures, Do::OpenPanel, Do::CloseScene])));
        assert_eq!(Ring.next(Input::Broken), Some((Over, vec![Do::CloseScene])));
        assert_eq!(Asking(AM).next(Input::Broken), Some((Waiting(AM), vec![Do::CloseScene, Do::AllowGestures])));
        assert_eq!(Waiting(AM).next(Input::Broken), None, "the answer still opens the panel");
        assert_eq!(Over.next(Input::Broken), None);
    }

    fn note(x: f64, y: f64) -> Area {
        Area { x, y, w: 24.0, h: 24.0 }
    }
    const SCREEN: Area = Area { x: 0.0, y: 0.0, w: 1512.0, h: 982.0 };

    #[test]
    fn the_light_lands_on_the_middle_of_the_note() {
        assert_eq!(landing(note(1180.0, 958.0), SCREEN, None), Some((1192.0, 12.0)));
        assert_eq!(landing(note(1180.0, 958.0), SCREEN, Some((662.0, 850.0))), Some((1192.0, 12.0)));
    }

    #[test]
    fn a_note_behind_the_notch_is_hidden() {
        assert_eq!(landing(note(700.0, 958.0), SCREEN, Some((662.0, 850.0))), None);
        assert_eq!(landing(note(645.0, 958.0), SCREEN, Some((662.0, 850.0))), None, "half behind it");
    }

    #[test]
    fn a_hidden_menu_bar_lands_on_the_top_edge() {
        assert_eq!(landing(note(1180.0, 982.0), SCREEN, None), Some((1192.0, 0.0)));
    }

    #[test]
    fn a_note_on_another_screen_or_without_a_frame_is_hidden() {
        assert_eq!(landing(note(2000.0, 958.0), SCREEN, None), None);
        let right = Area { x: 1512.0, y: -200.0, w: 1920.0, h: 1080.0 };
        assert_eq!(landing(note(3000.0, 856.0), right, None), Some((1500.0, 12.0)));
        let above = Area { x: -530.0, y: 982.0, w: 2560.0, h: 1440.0 };
        assert_eq!(landing(note(1180.0, 958.0), above, None), None, "the note is on the screen below");
        assert_eq!(landing(note(1180.0, 2398.0), SCREEN, None), None, "the note is on the screen above");
        assert_eq!(landing(Area { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }, SCREEN, None), None);
    }

    #[test]
    fn what_the_player_says_ends_the_search() {
        let report = |track| Report { playing: Playing::Yes, track, position: Some(1.0) };
        let tide = Track { title: "Slow Tide".into(), artist: "Coral Avenue".into(), album: "Harbour Lights".into(), length: None };
        assert_eq!(heard(&Event::Everything(1, report(None))), Some(Input::NoSong));
        assert_eq!(heard(&Event::Everything(1, report(Some(tide)))), None, "the cover comes next");
        for error in [PlayerError::NotAllowed, PlayerError::NotRunning, PlayerError::Failed] {
            assert_eq!(heard(&Event::Position(1, Err(error))), Some(Input::NoSong));
        }
        assert_eq!(heard(&Event::Position(1, Ok(3.0))), None);
        assert_eq!(heard(&Event::Cover(2, None)), Some(Input::Song));
        assert_eq!(heard(&Event::Tick), None);
    }
}

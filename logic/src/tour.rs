use crate::gesture::{Action, GESTURES, Kind, Motion, Signal};

const MIN_SLIDE_MM: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tour {
    Try { gesture: usize, slid_mm: f32 },
    Made { gesture: usize },
    Finished,
}

impl Tour {
    pub const START: Tour = Tour::Try { gesture: 0, slid_mm: 0.0 };

    pub fn gesture(&self) -> Option<usize> {
        match *self {
            Tour::Try { gesture, .. } | Tour::Made { gesture } => Some(gesture),
            Tour::Finished => None,
        }
    }

    /// True when this signal makes the gesture.
    pub fn signal(&mut self, s: Signal) -> bool {
        let Tour::Try { gesture, slid_mm } = *self else { return false };
        if s.gesture != gesture {
            return false;
        }
        let g = &GESTURES[gesture];
        *self = match (g.motion, s.kind) {
            (Motion::Tap | Motion::Hold, Kind::Fired) | (Motion::Circle, Kind::Ended) => Tour::Made { gesture },
            (Motion::Slide, Kind::Moved(amount)) => Tour::Try { gesture, slid_mm: slid_mm + amount.abs() / g.gain },
            (Motion::Slide, Kind::Ended) if slid_mm >= MIN_SLIDE_MM => Tour::Made { gesture },
            (Motion::Slide, Kind::Ended) => Tour::Try { gesture, slid_mm: 0.0 },
            _ => return false,
        };
        matches!(self, Tour::Made { .. })
    }

    pub fn next(&mut self) {
        if let Some(i) = self.gesture() {
            *self = if i + 1 < GESTURES.len() { Tour::Try { gesture: i + 1, slid_mm: 0.0 } } else { Tour::Finished };
        }
    }
}

pub struct Lesson {
    pub title: &'static str,
    pub how: &'static str,
    pub made: &'static str,
}

pub fn lesson(gesture: usize, can_switch_tabs: bool) -> Lesson {
    let g = &GESTURES[gesture];
    let (title, how, made) = match (g.action, g.motion) {
        (Action::Volume, Motion::Circle) => {
            ("Volume knob", "Draw a circle with two fingers in the middle, like turning a knob.", "Clockwise is louder.")
        }
        (Action::Volume, _) => {
            ("Volume", "Put two fingers on the left edge, one of them right on the rim. Slide up or down.", "That's your volume.")
        }
        (Action::Brightness, _) => ("Brightness", "Do the same on the right edge. Slide up or down.", "That's your screen's brightness."),
        (Action::Scrub, _) => {
            ("Move through a song", "Put two fingers on the top edge. Slide left or right.", "That moves back and forward in the song.")
        }
        (Action::PlayPause, _) => ("Play or pause", "Tap a top corner with two fingers.", "That plays or pauses your song."),
        (Action::Tab, _) if can_switch_tabs => {
            ("Switch tabs", "Put two fingers on the bottom edge. Slide left or right.", "That switches tabs.")
        }
        (Action::Tab, _) => (
            "Skip a song",
            "Put two fingers on the bottom edge. Slide left or right.",
            "That skips a song. To switch tabs instead, open Trackpad gestures in the menu.",
        ),
        (Action::MicMute, _) => (
            "Mute your microphone",
            "Hold two fingers still on a top corner for a second.",
            "That mutes your microphone. Hold again to turn it back on.",
        ),
    };
    Lesson { title, how, made }
}

/// The tour only pretends to do the rest, so that learning never mutes the microphone or skips a song.
pub fn is_real(action: Action) -> bool {
    matches!(action, Action::Volume | Action::Brightness)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(key: &str) -> usize {
        GESTURES.iter().position(|g| g.key == key).expect("a row with this key")
    }
    fn send(tour: &mut Tour, gesture: usize, kinds: &[Kind]) -> Vec<bool> {
        kinds.iter().map(|&kind| tour.signal(Signal { gesture, kind })).collect()
    }
    fn clean_signals(gesture: usize) -> Vec<Kind> {
        let g = &GESTURES[gesture];
        match g.motion {
            Motion::Slide => vec![Kind::Began, Kind::Moved(6.0 * g.gain), Kind::Moved(6.0 * g.gain), Kind::Ended],
            Motion::Circle => vec![Kind::Began, Kind::Moved(-40.0 * g.gain), Kind::Ended],
            Motion::Tap | Motion::Hold => vec![Kind::Fired],
        }
    }

    #[test]
    fn each_of_the_seven_is_made_by_its_own_signals_and_seven_nexts_finish() {
        let mut tour = Tour::START;
        for (i, g) in GESTURES.iter().enumerate() {
            assert_eq!(tour.gesture(), Some(i));
            let made = send(&mut tour, i, &clean_signals(i));
            assert_eq!(made.iter().filter(|m| **m).count(), 1, "{}", g.key);
            assert_eq!(made.last(), Some(&true), "{}", g.key);
            assert_eq!(tour, Tour::Made { gesture: i });
            tour.next();
        }
        assert_eq!(tour, Tour::Finished);
        assert_eq!(tour.gesture(), None);
    }

    #[test]
    fn signals_of_the_other_six_never_make_it() {
        for (i, g) in GESTURES.iter().enumerate() {
            let mut tour = Tour::Try { gesture: i, slid_mm: 0.0 };
            for (j, other) in GESTURES.iter().enumerate().filter(|&(j, _)| j != i) {
                assert!(send(&mut tour, j, &clean_signals(j)).iter().all(|m| !m), "{} made {}", other.key, g.key);
            }
            assert_eq!(tour, Tour::Try { gesture: i, slid_mm: 0.0 });
        }
    }

    #[test]
    fn a_slide_of_4mm_does_not_count_and_the_next_one_of_12mm_does() {
        for i in (0..GESTURES.len()).filter(|&i| GESTURES[i].motion == Motion::Slide) {
            let gain = GESTURES[i].gain;
            let mut tour = Tour::Try { gesture: i, slid_mm: 0.0 };
            assert_eq!(send(&mut tour, i, &[Kind::Began, Kind::Moved(-4.0 * gain), Kind::Ended]), [false; 3], "{}", GESTURES[i].key);
            assert_eq!(tour, Tour::Try { gesture: i, slid_mm: 0.0 });
            let twelve = [Kind::Began, Kind::Moved(5.0 * gain), Kind::Moved(-7.0 * gain), Kind::Ended];
            assert_eq!(send(&mut tour, i, &twelve).last(), Some(&true));
            assert_eq!(tour, Tour::Made { gesture: i });
        }
    }

    #[test]
    fn signals_after_it_is_made_and_after_finished_change_nothing() {
        let play = row("play");
        for mut tour in [Tour::Made { gesture: play }, Tour::Finished] {
            let before = tour;
            for i in 0..GESTURES.len() {
                assert!(send(&mut tour, i, &clean_signals(i)).iter().all(|m| !m));
            }
            assert_eq!(tour, before);
        }
        let mut finished = Tour::Finished;
        finished.next();
        assert_eq!(finished, Tour::Finished);
    }

    #[test]
    fn only_volume_and_brightness_are_real() {
        let real: Vec<&str> = GESTURES.iter().filter(|g| is_real(g.action)).map(|g| g.key).collect();
        assert_eq!(real, ["volume", "brightness", "knob"]);
    }

    #[test]
    fn each_lesson_follows_its_gesture_and_the_bottom_edge_follows_the_permission() {
        let title = |key, tabs| lesson(row(key), tabs).title;
        assert_eq!(title("volume", true), "Volume");
        assert_eq!(title("knob", true), "Volume knob");
        assert_eq!(title("play", true), "Play or pause");
        assert_eq!(title("mic", true), "Mute your microphone");
        assert_eq!(title("tabs", true), "Switch tabs");
        assert_eq!(title("tabs", false), "Skip a song");
    }
}

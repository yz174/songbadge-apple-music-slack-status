use crate::{model::Track, source::Source};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StyleId {
    Progress,
    Clean,
    Record,
    OnLoop,
}

pub struct Style {
    pub id: StyleId,
    pub name: &'static str,
    pub bar: bool,
    pub before: &'static str,
    pub artist: bool,
    pub after: &'static str,
    /// None: the source's own emoji.
    pub emoji: Option<&'static str>,
    /// Built into every workspace. Used when the custom one is missing.
    pub plain_emoji: &'static str,
}

pub const STYLES: [Style; 4] = [
    Style {
        id: StyleId::Progress,
        name: "Progress",
        bar: true,
        before: "",
        artist: true,
        after: "",
        emoji: None,
        plain_emoji: ":headphones:",
    },
    Style { id: StyleId::Clean, name: "Clean", bar: false, before: "", artist: true, after: "", emoji: None, plain_emoji: ":headphones:" },
    Style {
        id: StyleId::Record,
        name: "Record",
        bar: false,
        before: "Spinning ",
        artist: true,
        after: "",
        emoji: Some(":record:"),
        plain_emoji: ":cd:",
    },
    Style {
        id: StyleId::OnLoop,
        name: "On loop",
        bar: false,
        before: "",
        artist: false,
        after: " on loop, send help",
        emoji: None,
        plain_emoji: ":headphones:",
    },
];

const _: () = {
    assert!(STYLES[0].id as usize == 0);
    assert!(STYLES[1].id as usize == 1);
    assert!(STYLES[2].id as usize == 2);
    assert!(STYLES[3].id as usize == 3);
};

impl StyleId {
    pub fn row(self) -> &'static Style {
        &STYLES[self as usize]
    }
}

pub const REST: &str = ":b4:";
pub const END: &str = ":b5:";
pub const MAX_CHARS: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub text: String,
    pub emoji: String,
}

impl Line {
    /// True if Slack could have returned `self` for what we sent as `other`: it escapes &, < and >, and trims.
    pub fn same(&self, other: &Line) -> bool {
        fn plain(s: &str) -> String {
            s.trim().replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
        }
        plain(&self.text) == plain(&other.text) && plain(&self.emoji) == plain(&other.emoji)
    }
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.emoji.is_empty()
    }
}

/// Names in the workspace, with their colons.
pub type Emoji = HashSet<String>;

/// Never longer than MAX_CHARS. Cuts the artist first, then the title.
pub fn compose(style: StyleId, source: &Source, track: &Track, position: f64, have: &Emoji) -> Line {
    let style = style.row();
    let emoji = style.emoji.unwrap_or(source.emoji);
    let emoji = if have.contains(emoji) { emoji } else { style.plain_emoji };
    let bar = match track.length {
        Some(length) if style.bar => progress_bar(source, knob(position, length), have),
        _ => String::new(),
    };
    let room = MAX_CHARS - width(&bar) - width(style.before) - width(style.after);
    let artist = if style.artist { track.artist.trim() } else { "" };
    let song = fit(track.title.trim(), artist, room);
    Line { text: format!("{bar}{}{song}{}", style.before, style.after), emoji: emoji.to_string() }
}

/// Empty until the workspace has every tile: a bar of text characters looks broken in Slack.
fn progress_bar(source: &Source, knob: usize, have: &Emoji) -> String {
    let [first, full, head] = source.bar;
    let tiles = [first, full, head, REST, END];
    if !tiles.iter().all(|t| have.contains(*t)) {
        return String::new();
    }
    let mut out: String = (0..9)
        .map(|i| match i {
            0 => first,
            8 => END,
            i if i < knob => full,
            i if i == knob => head,
            _ => REST,
        })
        .collect();
    out.push(' ');
    out
}

fn fit(title: &str, artist: &str, room: usize) -> String {
    const BY: &str = " by ";
    if artist.is_empty() {
        return cut(title, room);
    }
    let left = room.saturating_sub(width(title) + width(BY));
    if width(artist) <= left {
        format!("{title}{BY}{artist}")
    } else if left >= 2 {
        format!("{title}{BY}{}", cut(artist, left))
    } else {
        cut(title, room)
    }
}

fn cut(s: &str, room: usize) -> String {
    if width(s) <= room {
        return s.to_string();
    }
    let mut used = width("…");
    let kept: String = s
        .chars()
        .take_while(|&c| {
            used += char_width(c);
            used <= room
        })
        .collect();
    format!("{}…", kept.trim_end())
}

fn width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

/// Slack may count UTF-16 units of the escaped text. Counting the larger keeps every write under its limit.
fn char_width(c: char) -> usize {
    match c {
        '&' => 5,
        '<' | '>' => 4,
        c => c.len_utf16(),
    }
}

/// Knob place, 1 to 7.
pub fn knob(position: f64, length: f64) -> usize {
    1 + (position / length * 6.0).round().clamp(0.0, 6.0) as usize
}

/// Seconds into the song at which the knob next moves. None once it is at the end.
pub fn next_step(position: f64, length: f64) -> Option<f64> {
    let k = (position / length * 6.0).round().clamp(0.0, 6.0);
    if k.is_nan() || k >= 6.0 {
        return None;
    }
    let mut at = (k + 0.5) / 6.0 * length;
    // Rounding can leave `at` an ulp short of the next place, and the timer would then fire early.
    while knob(at, length) <= k as usize + 1 {
        at = at.next_up();
    }
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{SOURCES, SourceId};

    fn track(title: &str, artist: &str, length: Option<f64>) -> Track {
        Track { title: title.into(), artist: artist.into(), album: "Harbour Lights".into(), length }
    }

    fn all_emoji() -> Emoji {
        let mut have: Emoji = [REST, END, ":record:"].iter().map(|s| s.to_string()).collect();
        for s in &SOURCES {
            have.insert(s.emoji.into());
            have.extend(s.bar.iter().map(|b| b.to_string()));
        }
        have
    }

    #[test]
    fn the_four_styles() {
        let am = SourceId::AppleMusic.row();
        let t = track("Slow Tide", "Coral Avenue", Some(228.0));
        let full = all_emoji();
        let none = Emoji::new();
        let cases = [
            (StyleId::Progress, &full, ":am1::am2::am2::am3::b4::b4::b4::b4::b5: Slow Tide by Coral Avenue", ":applemusic-dark:"),
            (StyleId::Progress, &none, "Slow Tide by Coral Avenue", ":headphones:"),
            (StyleId::Clean, &full, "Slow Tide by Coral Avenue", ":applemusic-dark:"),
            (StyleId::Record, &full, "Spinning Slow Tide by Coral Avenue", ":record:"),
            (StyleId::Record, &none, "Spinning Slow Tide by Coral Avenue", ":cd:"),
            (StyleId::OnLoop, &full, "Slow Tide on loop, send help", ":applemusic-dark:"),
        ];
        for (style, have, text, emoji) in cases {
            let line = compose(style, am, &t, 76.0, have);
            assert_eq!(line, Line { text: text.into(), emoji: emoji.into() }, "{style:?}");
        }
    }

    #[test]
    fn spotify_tiles_and_radio() {
        let sp = SourceId::Spotify.row();
        let line = compose(StyleId::Progress, sp, &track("A", "B", Some(100.0)), 0.0, &all_emoji());
        assert_eq!(line.text, ":sp1::sp3::b4::b4::b4::b4::b4::b4::b5: A by B");
        assert_eq!(line.emoji, ":spotify:");
        let radio = compose(StyleId::Progress, sp, &track("A", "B", None), 50.0, &all_emoji());
        assert_eq!(radio.text, "A by B", "Progress reads like Clean without a length");
    }

    #[test]
    fn a_missing_tile_drops_the_bar() {
        let mut have = all_emoji();
        have.remove(END);
        let line = compose(StyleId::Progress, SourceId::AppleMusic.row(), &track("A", "B", Some(60.0)), 60.0, &have);
        assert_eq!(line.text, "A by B");
    }

    #[test]
    fn never_longer_than_slack_allows() {
        let titles = [
            "Slow Tide".to_string(),
            "x".repeat(300),
            "A very long song title that goes on and on well past what fits ".repeat(4),
            "Ça plane pour moi, élégie à la façon de Zoë Brontë ".repeat(5),
            "e\u{301}".repeat(120),
            "🎵🔥 ".repeat(60),
            "👨‍👩‍👧 family".repeat(20),
            "Tom & Jerry <3> ".repeat(12),
            "東京の夜に流れる歌".repeat(15),
        ];
        let artists = ["Coral Avenue".to_string(), "y".repeat(200), "Beyoncé & JAY-Z ".repeat(10), "🎸".repeat(80), String::new()];
        for source in &SOURCES {
            for style in &STYLES {
                for have in [all_emoji(), Emoji::new()] {
                    for title in &titles {
                        for artist in &artists {
                            for length in [Some(228.0), None] {
                                let line = compose(style.id, source, &track(title, artist, length), 228.0, &have);
                                assert!(line.text.chars().count() <= MAX_CHARS, "{:?} {}", style.id, line.text);
                                assert!(width(&line.text) <= MAX_CHARS, "{:?} {}", style.id, line.text);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_artist_is_cut_before_the_title() {
        let am = SourceId::AppleMusic.row();
        let line = compose(StyleId::Clean, am, &track("Slow Tide", &"y".repeat(200), Some(228.0)), 0.0, &all_emoji());
        assert!(line.text.starts_with("Slow Tide by yyy"), "{}", line.text);
        assert!(line.text.ends_with('…'));
        assert_eq!(width(&line.text), MAX_CHARS);

        let line = compose(StyleId::Clean, am, &track(&"x".repeat(200), "Coral Avenue", Some(228.0)), 0.0, &all_emoji());
        assert!(!line.text.contains(" by "), "{}", line.text);
        assert!(line.text.ends_with('…'));
    }

    #[test]
    fn same_undoes_slack_escaping() {
        let sent = Line { text: "Tom & Jerry <3> ".into(), emoji: ":cd:".into() };
        let back = Line { text: "Tom &amp; Jerry &lt;3&gt;".into(), emoji: ":cd:".into() };
        assert!(back.same(&sent));
        assert!(!back.same(&Line { emoji: ":record:".into(), ..sent.clone() }));
        assert!(!Line { text: "&amp;lt;".into(), emoji: String::new() }.same(&Line { text: "<".into(), emoji: String::new() }));
        assert!(Line { text: String::new(), emoji: String::new() }.is_empty());
    }

    #[test]
    fn seven_knob_places() {
        let length = 228.0;
        for k in 0..=6 {
            assert_eq!(knob(k as f64 / 6.0 * length, length), k + 1);
        }
        assert_eq!(knob(-5.0, length), 1);
        assert_eq!(knob(999.0, length), 7);
    }

    #[test]
    fn next_step_is_where_the_knob_moves() {
        let length = 228.0;
        let mut position = 0.0;
        let mut places = vec![knob(position, length)];
        while let Some(at) = next_step(position, length) {
            assert!(at > position);
            assert_eq!(knob(at, length), knob(position, length) + 1, "at {at}");
            assert_eq!(knob(at - 0.01, length), knob(position, length));
            position = at;
            places.push(knob(position, length));
        }
        assert_eq!(places, [1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(next_step(0.0, length), Some(19.0));
        assert_eq!(next_step(length, length), None);
        assert_eq!(next_step(0.0, 0.0), None);
    }
}

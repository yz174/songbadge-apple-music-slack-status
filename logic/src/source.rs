#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SourceId {
    AppleMusic,
    Spotify,
}

pub struct Source {
    pub id: SourceId,
    pub name: &'static str,
    pub bundle_id: &'static str,
    pub notification: &'static str,
    /// Key of the length, in milliseconds, in that notification.
    pub length_key: &'static str,
    /// Apple Event class and id, as in the app's scripting dictionary.
    pub play_pause: [u8; 8],
    pub next: [u8; 8],
    pub previous: [u8; 8],
    pub emoji: &'static str,
    /// Start cap, filled tile, knob.
    pub bar: [&'static str; 3],
}

pub const SOURCES: [Source; 2] = [
    Source {
        id: SourceId::AppleMusic,
        name: "Apple Music",
        bundle_id: "com.apple.Music",
        notification: "com.apple.Music.playerInfo",
        length_key: "Total Time",
        play_pause: *b"hookPlPs", // these three are from com.apple.Music.sdef
        next: *b"hookNext",
        previous: *b"hookBack", // "back track": restart the song, or go back if near its start
        emoji: ":applemusic-dark:",
        bar: [":am1:", ":am2:", ":am3:"],
    },
    Source {
        id: SourceId::Spotify,
        name: "Spotify",
        bundle_id: "com.spotify.client",
        notification: "com.spotify.client.PlaybackStateChanged",
        length_key: "Duration",
        play_pause: *b"spfyPlPs", // not tried with a real Spotify yet
        next: *b"spfyNext",
        previous: *b"spfyPrev",
        emoji: ":spotify:",
        bar: [":sp1:", ":sp2:", ":sp3:"],
    },
];

const _: () = {
    assert!(SOURCES[0].id as usize == 0);
    assert!(SOURCES[1].id as usize == 1);
};

impl SourceId {
    pub fn row(self) -> &'static Source {
        &SOURCES[self as usize]
    }

    pub fn other(self) -> SourceId {
        match self {
            SourceId::AppleMusic => SourceId::Spotify,
            SourceId::Spotify => SourceId::AppleMusic,
        }
    }
}

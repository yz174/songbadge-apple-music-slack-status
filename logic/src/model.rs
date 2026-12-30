#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Seconds. None for radio.
    pub length: Option<f64>,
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

pub type SongNo = u32;

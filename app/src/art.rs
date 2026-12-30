use crate::{player, post};
use logic::cover::{Candidate, best};
use logic::model::{Art, Event, Pixels, SongNo, Track};
use logic::source::SourceId;
use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetData, CGColor, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGInterpolationQuality, CGPath, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSData, NSDictionary, NSLocale, NSString};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use ureq::tls::{TlsConfig, TlsProvider};

pub const APPLE_MUSIC_ICON: &[u8] = include_bytes!("../assets/applemusic.png");
pub const SPOTIFY_ICON: &[u8] = include_bytes!("../assets/spotify.png");

pub fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).build())
            .timeout_global(Some(Duration::from_secs(10)))
            .user_agent("SongBadge/0.1")
            // For redirects as well. The fake Slack in the tests has no certificate.
            .https_only(!cfg!(test))
            .build()
            .into()
    })
}

pub fn fetch(url: &str, limit: u64) -> Result<Vec<u8>, ureq::Error> {
    let mut response = agent().get(url).call()?;
    response.body_mut().with_config().limit(limit).read_to_vec()
}

pub fn start() -> Sender<(SourceId, SongNo, Track)> {
    let (tx, rx) = channel();
    std::thread::spawn(move || art_worker(rx));
    tx
}

fn art_worker(rx: Receiver<(SourceId, SongNo, Track)>) {
    type Song = (SourceId, String, String, String);
    let mut recent: VecDeque<(Song, Option<Arc<Art>>)> = VecDeque::new();
    while let Ok(mut job) = rx.recv() {
        while let Ok(newer) = rx.try_recv() {
            job = newer;
        }
        let (source, song, track) = job;
        let key = (source, track.title.clone(), track.artist.clone(), track.album.clone());
        let art = match recent.iter().find(|(k, _)| *k == key) {
            Some((_, art)) => art.clone(),
            None => {
                let answer = autoreleasepool(|_| find(source, &track));
                if let Some(art) = &answer {
                    recent.push_front((key, art.clone()));
                    recent.truncate(8);
                }
                answer.flatten()
            }
        };
        post(Event::Cover(song, art));
    }
}

fn find(source: SourceId, track: &Track) -> Option<Option<Arc<Art>>> {
    let url = match source {
        SourceId::AppleMusic => {
            if let Some(art) = player::current_artwork(source, &track.title).and_then(build) {
                return Some(Some(Arc::new(art)));
            }
            itunes(track).ok()?
        }
        SourceId::Spotify => Some(player::spotify_cover(track)?),
    };
    let Some(url) = url else { return Some(None) };
    let bytes = fetch(&url, 10 << 20).ok()?;
    Some(build(bytes).map(Arc::new))
}

fn itunes(track: &Track) -> Result<Option<String>, ureq::Error> {
    let region = NSLocale::currentLocale().regionCode().map(|c| c.to_string()).unwrap_or_else(|| "US".into());
    let mut response = agent()
        .get("https://itunes.apple.com/search")
        .query("entity", "song")
        .query("limit", "25")
        .query("country", &region)
        .query("term", format!("{} {}", track.title, track.artist))
        .call()?;
    let found: Value = response.body_mut().read_json()?;
    let text = |r: &Value, key: &str| r[key].as_str().unwrap_or_default().to_string();
    let candidates: Vec<Candidate> = found["results"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| Candidate {
            title: text(r, "trackName"),
            artist: text(r, "artistName"),
            album: text(r, "collectionName"),
            seconds: r["trackTimeMillis"].as_f64().unwrap_or(0.0) / 1000.0,
            artwork: text(r, "artworkUrl100"),
        })
        .filter(|c| !c.artwork.is_empty())
        .collect();
    Ok(best(track, &candidates).map(|c| c.artwork.replace("100x100bb", "1000x1000bb")))
}

pub fn build(encoded: Vec<u8>) -> Option<Art> {
    let cover = decode(&encoded)?;
    let glow = glow(&cover);
    Some(Art { encoded, cover, glow })
}

/// RGBA, top row first, at most 1024 px a side.
pub fn decode(bytes: &[u8]) -> Option<Pixels> {
    let image = image(bytes)?;
    let (w, h) = (CGImage::width(Some(&*image)), CGImage::height(Some(&*image)));
    let scale = (1024.0 / w.max(h) as f64).min(1.0);
    let (width, height) = (((w as f64 * scale).round() as usize).max(1), ((h as f64 * scale).round() as usize).max(1));
    let canvas = canvas(width, height)?;
    CGContext::draw_image(Some(&*canvas), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width as f64, height as f64)), Some(&*image));
    let data = CGBitmapContextGetData(Some(&*canvas)) as *const u8;
    if data.is_null() {
        return None;
    }
    let rgba = unsafe { std::slice::from_raw_parts(data, width * height * 4) }.to_vec();
    Some(Pixels { width, height, rgba })
}

/// A small file can hold a huge image, and decoding takes at least 4 bytes a pixel.
const MAX_PIXELS: isize = 50_000_000;

fn image(bytes: &[u8]) -> Option<Retained<CGImage>> {
    let image = NSBitmapImageRep::imageRepWithData(&NSData::with_bytes(bytes))?;
    if image.pixelsWide().saturating_mul(image.pixelsHigh()) > MAX_PIXELS {
        return None;
    }
    image.CGImage()
}

fn canvas(width: usize, height: usize) -> Option<CFRetained<CGContext>> {
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
    let bitmap = CGImageAlphaInfo::PremultipliedLast.0;
    let canvas = unsafe { CGBitmapContextCreate(std::ptr::null_mut(), width, height, 8, width * 4, Some(&*space), bitmap) }?;
    CGContext::set_interpolation_quality(Some(&*canvas), CGInterpolationQuality::High);
    Some(canvas)
}

fn square(at: f64, side: f64) -> CGRect {
    CGRect::new(CGPoint::new(at, at), CGSize::new(side, side))
}

fn fill(canvas: &CGContext, image: &CGImage, into: CGRect) {
    let (w, h) = (CGImage::width(Some(image)) as f64, CGImage::height(Some(image)) as f64);
    let scale = (into.size.width / w).max(into.size.height / h);
    let size = CGSize::new(w * scale, h * scale);
    let origin = CGPoint::new(into.origin.x + (into.size.width - size.width) / 2.0, into.origin.y + (into.size.height - size.height) / 2.0);
    CGContext::draw_image(Some(canvas), CGRect::new(origin, size), Some(image));
}

fn png(canvas: &CGContext) -> Result<Vec<u8>, String> {
    let image = CGBitmapContextCreateImage(Some(canvas)).ok_or("could not draw the photo")?;
    let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &image);
    let data = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::<NSString, AnyObject>::new()) };
    Ok(data.ok_or("could not encode the photo")?.to_vec())
}

pub fn profile_photo(cover: &[u8], face: &[u8], source: SourceId) -> Result<Vec<u8>, String> {
    let cover = image(cover).ok_or("the cover did not decode")?;
    let face = image(face).ok_or("the photo did not decode")?;
    let icon = match source {
        SourceId::AppleMusic => APPLE_MUSIC_ICON,
        SourceId::Spotify => SPOTIFY_ICON,
    };
    let mark = image(icon).ok_or("the icon did not decode")?;
    let side = 512.0;
    let canvas = canvas(512, 512).ok_or("could not make a canvas")?;
    fill(&canvas, &cover, square(0.0, side));

    let inset = square(side * 0.08, side * 0.84);
    let corner = inset.size.width * 0.12;
    let rounded = unsafe { CGPath::with_rounded_rect(inset, corner, corner, std::ptr::null()) };
    CGContext::save_g_state(Some(&*canvas));
    CGContext::add_path(Some(&*canvas), Some(&*rounded));
    CGContext::clip(Some(&*canvas));
    fill(&canvas, &face, inset);
    CGContext::restore_g_state(Some(&*canvas));

    let px = side / 255.0;
    let shadow = CGColor::new_srgb(0.0, 0.0, 0.0, 0.6);
    CGContext::set_shadow_with_color(Some(&*canvas), CGSize::new(0.0, -2.0 * px), 6.0 * px, Some(&*shadow));
    fill(&canvas, &mark, CGRect::new(CGPoint::new(side * 0.04, side * 0.04), CGSize::new(side * 0.25, side * 0.25)));
    png(&canvas)
}

/// Slack takes squares of 512 to 1024 px.
pub fn fit_for_slack(photo: Vec<u8>) -> Result<Vec<u8>, String> {
    let image = image(&photo).ok_or("the photo did not decode")?;
    let (w, h) = (CGImage::width(Some(&*image)), CGImage::height(Some(&*image)));
    if w == h && (512..=1024).contains(&w) {
        return Ok(photo);
    }
    let side = w.min(h).clamp(512, 1024);
    let canvas = canvas(side, side).ok_or("could not make a canvas")?;
    fill(&canvas, &image, square(0.0, side as f64));
    png(&canvas)
}

const SMALL: usize = 128;
const GLOW: usize = 64;
const TINT: [f32; 3] = [18.0, 16.0, 23.0];

fn glow(cover: &Pixels) -> Pixels {
    let sigma = 80.0 / 1760.0 * SMALL as f32;
    let radius = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round() as usize;
    let mut small = shrink(cover, SMALL);
    for _ in 0..3 {
        small = box_blur(&small, radius, true);
        small = box_blur(&small, radius, false);
    }
    let mut rgba = Vec::with_capacity(GLOW * GLOW * 4);
    for y in 0..GLOW {
        for x in 0..GLOW {
            let u = (204.0 + 344.0 * (x as f32 + 0.5) / GLOW as f32) / 1760.0;
            let v = (474.0 + 812.0 * (y as f32 + 0.5) / GLOW as f32) / 1760.0;
            let c = sample(&small, u * SMALL as f32 - 0.5, v * SMALL as f32 - 0.5);
            let c = saturate(c, 1.5).map(|c| c.clamp(0.0, 255.0) * 0.62);
            for (c, tint) in c.iter().zip(TINT) {
                rgba.push((c * 0.32 + tint * 0.68).round() as u8);
            }
            rgba.push(255);
        }
    }
    Pixels { width: GLOW, height: GLOW, rgba }
}

fn shrink(p: &Pixels, n: usize) -> Vec<[f32; 3]> {
    let span = |t: usize, len: usize| {
        let a = t * len / n;
        a..((t + 1) * len / n).max(a + 1)
    };
    let mut out = Vec::with_capacity(n * n);
    for ty in 0..n {
        for tx in 0..n {
            let (mut sum, mut count) = ([0.0f32; 3], 0.0);
            for y in span(ty, p.height) {
                for x in span(tx, p.width) {
                    let i = (y * p.width + x) * 4;
                    for c in 0..3 {
                        sum[c] += p.rgba[i + c] as f32;
                    }
                    count += 1.0;
                }
            }
            out.push(sum.map(|s| s / count));
        }
    }
    out
}

fn box_blur(src: &[[f32; 3]], radius: usize, rows: bool) -> Vec<[f32; 3]> {
    let n = SMALL;
    let at = |line: usize, i: usize| if rows { line * n + i } else { i * n + line };
    let width = (2 * radius + 1) as f32;
    let mut out = vec![[0.0; 3]; n * n];
    for line in 0..n {
        for i in 0..n {
            let mut sum = [0.0; 3];
            for k in 0..=2 * radius {
                let p = src[at(line, (i + k).saturating_sub(radius).min(n - 1))];
                for c in 0..3 {
                    sum[c] += p[c];
                }
            }
            out[at(line, i)] = sum.map(|s| s / width);
        }
    }
    out
}

fn sample(img: &[[f32; 3]], u: f32, v: f32) -> [f32; 3] {
    let last = (SMALL - 1) as f32;
    let (u, v) = (u.clamp(0.0, last), v.clamp(0.0, last));
    let (x0, y0) = (u as usize, v as usize);
    let (x1, y1) = ((x0 + 1).min(SMALL - 1), (y0 + 1).min(SMALL - 1));
    let (fx, fy) = (u - x0 as f32, v - y0 as f32);
    let px = |x: usize, y: usize| img[y * SMALL + x];
    std::array::from_fn(|c| {
        let top = px(x0, y0)[c] * (1.0 - fx) + px(x1, y0)[c] * fx;
        let bottom = px(x0, y1)[c] * (1.0 - fx) + px(x1, y1)[c] * fx;
        top * (1.0 - fy) + bottom * fy
    })
}

/// CSS `saturate()`.
fn saturate([r, g, b]: [f32; 3], s: f32) -> [f32; 3] {
    [
        (0.213 + 0.787 * s) * r + (0.715 - 0.715 * s) * g + (0.072 - 0.072 * s) * b,
        (0.213 - 0.213 * s) * r + (0.715 + 0.285 * s) * g + (0.072 - 0.072 * s) * b,
        (0.213 - 0.213 * s) * r + (0.715 - 0.715 * s) * g + (0.072 + 0.928 * s) * b,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_red_cover_glows_dark_red() {
        let cover = Pixels { width: 64, height: 64, rgba: [255, 0, 0, 255].repeat(64 * 64) };
        let glow = glow(&cover);
        assert_eq!((glow.width, glow.height, glow.rgba.len()), (64, 64, 64 * 64 * 4));
        for p in glow.rgba.chunks(4) {
            let [r, g, b, a] = [p[0], p[1], p[2], p[3]];
            assert!(r > g + 30 && r > b + 30, "reddish, got {r} {g} {b}");
            assert!(r < 100, "dark, got {r}");
            assert_eq!(a, 255);
        }
    }

    #[test]
    fn the_glow_shows_the_middle_left_of_the_cover() {
        let mut rgba = Vec::new();
        for _y in 0..300 {
            for x in 0..300 {
                rgba.extend(if x < 60 { [0, 0, 255, 255] } else { [0, 255, 0, 255] });
            }
        }
        let glow = glow(&Pixels { width: 300, height: 300, rgba });
        let (left, right) = (&glow.rgba[32 * 256..32 * 256 + 4], &glow.rgba[32 * 256 + 63 * 4..32 * 256 + 64 * 4]);
        assert!(left[2] > left[1], "left edge leans blue: {left:?}");
        assert!(right[1] > right[2], "right edge leans green: {right:?}");
    }

    #[test]
    fn an_image_with_too_many_pixels_is_not_decoded() {
        let blank = |w, h| png(&canvas(w, h).expect("a canvas")).expect("a photo");
        assert!(decode(&blank(3000, 3000)).is_some());
        assert!(decode(&blank(8000, 6300)).is_none());
    }
}

use crate::model::Track;

pub struct Candidate {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub seconds: f64,
    pub artwork: String,
}

/// None: no confident match.
pub fn best<'a>(track: &Track, found: &'a [Candidate]) -> Option<&'a Candidate> {
    let title = plain(&track.title);
    let artist = plain(&track.artist);
    let album = plain(&track.album);
    let rank = |c: &Candidate| -> Option<u8> {
        if plain(&c.title) != title || !plain(&c.artist).split_whitespace().any(|w| artist.split_whitespace().any(|a| a == w)) {
            return None;
        }
        let near = track.length.is_some_and(|l| (c.seconds - l).abs() <= 2.0);
        let theirs = plain(&c.album);
        let on_album = if album.is_empty() {
            if !near {
                return None;
            }
            0
        } else if theirs == album {
            2
        } else if !theirs.is_empty() && (theirs.starts_with(&album) || album.starts_with(&theirs)) {
            1
        } else {
            return None;
        };
        Some(on_album + if near { 2 } else { 0 })
    };
    let mut best: Option<(u8, &Candidate)> = None;
    for c in found {
        if let Some(r) = rank(c)
            && best.is_none_or(|(b, _)| r > b)
        {
            best = Some((r, c));
        }
    }
    best.map(|(_, c)| c)
}

fn plain(s: &str) -> String {
    let mut depth = 0u32;
    let mut outside = String::new();
    for c in s.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            c if depth == 0 => outside.push(c),
            _ => {}
        }
    }
    let lower = outside.to_lowercase();
    let lower = lower.trim_end();
    let lower = lower.strip_suffix(" - single").or_else(|| lower.strip_suffix(" - ep")).unwrap_or(lower);
    let spaced: String = lower
        .chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| {
            let c = unaccent(c);
            if c.is_alphanumeric() { c } else { ' ' }
        })
        .collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn unaccent(c: char) -> char {
    const LATIN: [(&str, char); 19] = [
        ("àáâãäåāăą", 'a'),
        ("çćĉċč", 'c'),
        ("ďđ", 'd'),
        ("èéêëēĕėęě", 'e'),
        ("ĝğġģ", 'g'),
        ("ĥħ", 'h'),
        ("ìíîïĩīĭįı", 'i'),
        ("ĵ", 'j'),
        ("ķ", 'k'),
        ("ĺļľŀł", 'l'),
        ("ñńņňŉ", 'n'),
        ("òóôõöøōŏő", 'o'),
        ("ŕŗř", 'r'),
        ("śŝşšș", 's'),
        ("ţťŧț", 't'),
        ("ùúûüũūŭůűų", 'u'),
        ("ŵ", 'w'),
        ("ýÿŷ", 'y'),
        ("źżž", 'z'),
    ];
    LATIN.iter().find(|(from, _)| from.contains(c)).map_or(c, |&(_, to)| to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(album: &str, length: Option<f64>) -> Track {
        Track { title: "Slow Tide".into(), artist: "Coral Avenue".into(), album: album.into(), length }
    }

    fn found(title: &str, artist: &str, album: &str, seconds: f64) -> Candidate {
        Candidate {
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            seconds,
            artwork: format!("{title}|{album}|{seconds}"),
        }
    }

    fn pick(t: &Track, list: &[Candidate]) -> Option<String> {
        best(t, list).map(|c| c.artwork.clone())
    }

    #[test]
    fn picks_the_right_release() {
        let list = [
            found("Slow Tide (Live)", "Coral Avenue", "Live in Lisbon", 241.0),
            found("Slow Tide (Night Remix)", "Coral Avenue & DJ Kelp", "Slow Tide (Night Remix) - Single", 244.0),
            found("Slow Tide", "Coral Avenue", "Harbour Lights Deluxe", 228.0),
            found("Slow Tide", "Coral Avenue", "Harbour Lights", 228.0),
            found("Slow Tide", "Coral Avenue", "Harbour Lights", 228.5),
        ];
        assert_eq!(pick(&track("Harbour Lights", Some(228.0)), &list).as_deref(), Some("Slow Tide|Harbour Lights|228"));
        assert_eq!(
            pick(&track("Harbour Lights (Deluxe Edition)", Some(228.0)), &list).as_deref(),
            Some("Slow Tide|Harbour Lights|228"),
            "brackets go, so the deluxe edition matches the album exactly",
        );
        assert_eq!(
            pick(&track("Harbour Lights", Some(228.0)), &list[..3]).as_deref(),
            Some("Slow Tide|Harbour Lights Deluxe|228"),
            "an album that extends ours is the next best",
        );
    }

    #[test]
    fn refuses_a_wrong_release() {
        let list = [
            found("Slow Tide (Live)", "Coral Avenue", "Live in Lisbon", 241.0),
            found("Slow Tide (Night Remix)", "Coral Avenue & DJ Kelp", "Slow Tide (Night Remix) - Single", 244.0),
            found("Slow Tide", "Coral Avenue", "Greatest Hits", 228.0),
            found("Slow Tides", "Coral Avenue", "Harbour Lights", 228.0),
            found("Slow Tide", "Paper Harbor", "Harbour Lights", 228.0),
        ];
        assert_eq!(pick(&track("Harbour Lights", Some(228.0)), &list), None);
        assert_eq!(pick(&track("Harbour Lights", Some(228.0)), &[]), None);
    }

    #[test]
    fn without_an_album_the_length_decides() {
        let list = [
            found("Slow Tide (Night Remix)", "Coral Avenue", "Slow Tide - EP", 244.0),
            found("Slow Tide (Live)", "Coral Avenue", "Live in Lisbon", 241.0),
            found("Slow Tide", "Coral Avenue", "Harbour Lights", 229.5),
        ];
        assert_eq!(pick(&track("", Some(228.0)), &list).as_deref(), Some("Slow Tide|Harbour Lights|229.5"));
        assert_eq!(pick(&track("", Some(228.0)), &list[..2]), None, "a remix 16 s longer is another recording");
        assert_eq!(pick(&track("", None), &list), None, "radio gives no length to check");
    }

    #[test]
    fn plain_text() {
        let cases = [
            ("Café Lumière - Single", "cafe lumiere"),
            ("Don’t Stop (Remastered 2011) [Bonus]", "don t stop"),
            ("Don't Stop", "don t stop"),
            ("Harbour Lights - EP", "harbour lights"),
            ("  Beyoncé  &  JAY-Z ", "beyonce jay z"),
            ("Ze\u{301}ro", "zero"),
            ("Søren Łukasz", "soren lukasz"),
            ("東京 (Live)", "東京"),
        ];
        for (from, to) in cases {
            assert_eq!(plain(from), to, "{from}");
        }
    }

    #[test]
    fn accents_and_singles_match() {
        let t =
            Track { title: "Café Lumière".into(), artist: "Zoë".into(), album: "Café Lumière - Single".into(), length: Some(200.0) };
        let list = [found("Cafe Lumiere", "Zoe & Friends", "Cafe Lumiere", 200.0)];
        assert!(best(&t, &list).is_some());
    }
}

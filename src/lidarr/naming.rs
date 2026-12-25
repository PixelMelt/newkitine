use std::fmt;

const TECHNICAL_WORDS: &[&str] = &[
    "320", "aac", "alac", "ape", "cbr", "flac", "kbps", "khz", "lossless", "m4a", "mp3", "ogg",
    "opus", "v0", "v2", "vbr", "wav", "wavpack", "web", "wma", "wv",
];
const TECHNICAL_UNITS: &[&str] = &["bit", "bits", "hz", "k", "kbps", "khz"];

#[derive(Debug)]
pub(super) struct AlbumName {
    pub name: String,
    notes: Vec<String>,
    year: Option<String>,
}

impl fmt::Display for AlbumName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)?;
        for note in self.notes.iter().chain(&self.year) {
            write!(f, " ({note})")?;
        }
        Ok(())
    }
}

impl AlbumName {
    pub fn parse(folder: &str, artist: &[String], album: &[String]) -> Option<Self> {
        let folder = printable(folder).replace('_', " ");
        let (plain, groups) = split_groups(&folder, album);
        let is_year = |word: &str| is_year(word) && !album.iter().any(|wanted| wanted == word);

        let mut segments: Vec<Vec<&str>> = plain
            .split(" - ")
            .map(|segment| segment.split_whitespace().collect())
            .collect();
        segments.retain(|segment: &Vec<&str>| !segment.is_empty());
        let credited = segments
            .first()
            .is_some_and(|segment| without_article(words(&segment.join(" "))) == artist)
            .then(|| segments.remove(0).join(" "));

        let mut plain_years = Vec::new();
        segments.retain(|segment| {
            let year = segment.len() == 1 && is_year(segment[0]);
            if year {
                plain_years.push(segment[0].to_owned());
            }
            !year
        });
        if let Some(first) = segments.first_mut().filter(|segment| segment.len() > 1)
            && let Some(year) = Some(first[0].trim_end_matches('.')).filter(|word| is_year(word))
        {
            plain_years.push(year.to_owned());
            first.remove(0);
        }
        if let Some(last) = segments.last_mut().filter(|segment| segment.len() > 1)
            && is_year(last[last.len() - 1])
        {
            plain_years.extend(last.pop().map(str::to_owned));
        }
        for segment in &mut segments {
            segment.retain(|word| {
                !is_technical(word) || words(word).iter().any(|part| album.contains(part))
            });
        }
        let mut name = segments
            .into_iter()
            .map(|segment| segment.join(" "))
            .filter(|segment| segment.chars().any(char::is_alphanumeric))
            .collect::<Vec<_>>()
            .join(" - ");

        let mut years: Vec<String> = groups
            .iter()
            .map(|group| group.trim())
            .filter(|group| is_year(group))
            .map(str::to_owned)
            .collect();
        if name.is_empty() && !years.is_empty() {
            name.extend(plain_years.pop());
        }
        years.extend(plain_years);
        if name.is_empty() {
            name = credited.filter(|_| !years.is_empty() || !album.is_empty())?;
        }
        Some(Self {
            name,
            notes: groups.iter().filter_map(|group| note(group)).collect(),
            year: years.into_iter().min(),
        })
    }
}

pub(super) fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

pub(super) fn without_article(mut words: Vec<String>) -> Vec<String> {
    if words.len() > 1 && words[0] == "the" {
        words.remove(0);
    }
    words
}

pub(super) fn printable(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

fn split_groups(folder: &str, album: &[String]) -> (String, Vec<String>) {
    let mut plain = String::new();
    let mut groups = Vec::new();
    let mut group = String::new();
    let mut depth = 0u32;
    for c in folder.chars() {
        match c {
            '(' | '[' | '{' => {
                depth += 1;
                group.push(' ');
            }
            ')' | ']' | '}' if depth > 0 => {
                depth -= 1;
                group.push(' ');
                if depth == 0 {
                    let group = std::mem::take(&mut group);
                    plain.push(' ');
                    if words(&group).iter().all(|word| album.contains(word)) {
                        plain.push_str(&group);
                    } else {
                        groups.push(group);
                    }
                }
            }
            ')' | ']' | '}' => {}
            c if depth > 0 => group.push(c),
            c => plain.push(c),
        }
    }
    groups.push(group);
    (plain, groups)
}

fn note(group: &str) -> Option<String> {
    let kept: Vec<&str> = group
        .split_whitespace()
        .filter(|word| !is_technical(word) && word.chars().filter(char::is_ascii_digit).count() < 2)
        .collect();
    let kept = kept.join(" ");
    let kept = kept.trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | ','));
    kept.chars()
        .any(char::is_alphabetic)
        .then(|| kept.to_owned())
}

fn is_year(word: &str) -> bool {
    word.len() == 4
        && (word.starts_with("19") || word.starts_with("20"))
        && word.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_technical(word: &str) -> bool {
    let parts = words(word);
    let numeric = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let technical = |part: &str| {
        TECHNICAL_WORDS.contains(&part)
            || TECHNICAL_UNITS.iter().any(|unit| {
                part.strip_suffix(unit)
                    .is_some_and(|number| !number.is_empty() && numeric(number))
            })
    };
    parts.iter().any(|part| technical(part))
        && parts.iter().all(|part| technical(part) || numeric(part))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(folder: &str, artist: &str, album: &str) -> String {
        AlbumName::parse(folder, &without_article(words(artist)), &words(album))
            .map(|name| name.to_string())
            .unwrap_or_default()
    }

    #[test]
    fn folder_names_reduce_to_album_notes_and_year() {
        let dark = |folder| name(folder, "Pink Floyd", "The Dark Side of the Moon");
        let plain = "The Dark Side of the Moon (1973)";
        assert_eq!(dark("1973 - The Dark Side of the Moon [FLAC]"), plain);
        assert_eq!(
            dark("Pink Floyd - 1973 - The Dark Side of the Moon (320 kbps)"),
            plain
        );
        assert_eq!(dark("(1973) The Dark Side of the Moon"), plain);
        assert_eq!(dark("The_Dark_Side_of_the_Moon_1973"), plain);
        assert_eq!(
            dark("1973. The Dark Side of the Moon FLAC 16bit-44.1kHz"),
            plain
        );
        assert_eq!(
            dark("The Dark Side of the Moon (1973) [2011 Remaster] {24-96}"),
            "The Dark Side of the Moon (Remaster) (1973)"
        );
    }

    #[test]
    fn the_original_year_wins_over_a_reissue() {
        assert_eq!(
            name("1973 - Album (2011)", "Artist", "Album"),
            "Album (1973)"
        );
    }

    #[test]
    fn words_of_the_wanted_album_are_never_read_as_year_or_quality() {
        assert_eq!(
            name("Taylor Swift - 1989 (2014) [FLAC]", "Taylor Swift", "1989"),
            "1989 (2014)"
        );
        assert_eq!(
            name("Eric Prydz - Opus (2016)", "Eric Prydz", "Opus"),
            "Opus (2016)"
        );
    }

    #[test]
    fn brackets_of_the_wanted_album_stay_in_place() {
        assert_eq!(
            name(
                "Oasis - (What's The Story) Morning Glory (1995) [FLAC]",
                "Oasis",
                "(What's the Story) Morning Glory?"
            ),
            "What's The Story Morning Glory (1995)"
        );
    }

    #[test]
    fn an_album_named_after_a_year_survives_an_artist_search() {
        assert_eq!(
            name("Taylor Swift - 1989 (2014)", "Taylor Swift", ""),
            "1989 (2014)"
        );
    }

    #[test]
    fn a_folder_that_only_names_the_artist_is_not_an_album() {
        assert_eq!(name("The Beatles", "The Beatles", ""), "");
        assert_eq!(name("Beatles [FLAC]", "The Beatles", ""), "");
    }

    #[test]
    fn a_self_titled_album_keeps_its_name() {
        assert_eq!(
            name("Weezer - Weezer (1994)", "Weezer", "Weezer"),
            "Weezer (1994)"
        );
        assert_eq!(name("Weezer (1994)", "Weezer", "Weezer"), "Weezer (1994)");
        assert_eq!(name("Weezer", "Weezer", "Weezer"), "Weezer");
        assert_eq!(name("Weezer - 1994", "Weezer", ""), "Weezer (1994)");
    }
}

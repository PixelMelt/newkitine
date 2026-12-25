use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use soulseek::client::FOLDER_DOWNLOAD_FILE_LIMIT;
use soulseek::types::{FileInfo, USERNAME_LIMIT};

use crate::search::SearchResponseView;

use super::naming::{AlbumName, printable, without_article, words};
use super::quality::Codec;

const OFFERS_PER_QUALITY: usize = 10;
pub(super) const MAX_OFFERS_PER_SEARCH: usize = 99;
const MAX_OFFER_BYTES: u64 = 256 << 30;
const MAX_PATH_BYTES: usize = 4096;

#[derive(Debug, Clone)]
pub(super) struct Offer {
    pub id: String,
    pub title: String,
    pub username: String,
    pub root: String,
    pub files: Vec<FileInfo>,
    pub size: u64,
    pub lossless: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Wanted {
    pub artist: String,
    pub album: String,
    pub year: Option<String>,
}

impl Wanted {
    pub fn query(&self) -> String {
        let mut seen = HashSet::new();
        self.artist_words()
            .into_iter()
            .chain(words(&self.album))
            .chain(self.year.clone())
            .filter(|word| seen.insert(word.clone()))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn artist_words(&self) -> Vec<String> {
        without_article(words(&self.artist))
    }
}

struct Candidate {
    offer: Offer,
    album: String,
    quality: String,
    free_slot: bool,
    queue_size: u32,
    speed: u32,
}

pub(super) fn offers(wanted: &Wanted, responses: Vec<SearchResponseView>) -> Vec<Offer> {
    let mut candidates: Vec<Candidate> = responses
        .into_iter()
        .filter(|response| response.username.len() <= USERNAME_LIMIT)
        .flat_map(|response| candidates(wanted, response))
        .collect();
    let expected = expected_tracks(&candidates);
    candidates.retain(|candidate| candidate.offer.files.len() * 2 >= expected[&candidate.album]);
    candidates.sort_by_key(|candidate| {
        (
            !candidate.free_slot,
            candidate.queue_size,
            Reverse(candidate.speed),
        )
    });
    let mut ranks: HashMap<(String, String), usize> = HashMap::new();
    let mut ranked: Vec<(usize, Offer)> = candidates
        .into_iter()
        .map(|candidate| {
            let rank = ranks
                .entry((candidate.album, candidate.quality))
                .or_default();
            *rank += 1;
            (*rank, candidate.offer)
        })
        .filter(|(rank, _)| *rank <= OFFERS_PER_QUALITY)
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked
        .into_iter()
        .map(|(_, offer)| offer)
        .take(MAX_OFFERS_PER_SEARCH)
        .collect()
}

fn expected_tracks(candidates: &[Candidate]) -> HashMap<String, usize> {
    let mut holders: HashMap<&str, BTreeMap<usize, usize>> = HashMap::new();
    for candidate in candidates {
        *holders
            .entry(&candidate.album)
            .or_default()
            .entry(candidate.offer.files.len())
            .or_default() += 1;
    }
    holders
        .into_iter()
        .filter_map(|(album, counts)| {
            let (tracks, _) = counts
                .into_iter()
                .max_by_key(|(tracks, holders)| (*tracks > 1, *holders, Reverse(*tracks)))?;
            Some((album.to_owned(), tracks))
        })
        .collect()
}

fn candidates(wanted: &Wanted, response: SearchResponseView) -> Vec<Candidate> {
    let mut groups: BTreeMap<(String, Codec), Vec<FileInfo>> = BTreeMap::new();
    for file in response.files {
        let Some(codec) = Codec::of(&file) else {
            continue;
        };
        let Some(root) = album_folder(&file.name) else {
            continue;
        };
        groups
            .entry((root.to_owned(), codec))
            .or_default()
            .push(file);
    }
    let artist_words = wanted.artist_words();
    let album_words = words(&wanted.album);
    groups
        .into_iter()
        .filter_map(|((root, codec), files)| {
            let folder = root.rsplit('\\').next()?;
            if files.len() > FOLDER_DOWNLOAD_FILE_LIMIT
                || files.iter().any(|file| file.name.len() > MAX_PATH_BYTES)
                || !mentions(&root, &artist_words)
                || !mentions(folder, &album_words)
                || missing_tracks(&files)
            {
                return None;
            }
            let album = AlbumName::parse(folder, &artist_words, &album_words)?;
            let size = total_size(&files)?;
            let quality = codec.quality(&files);
            let digest = format!(
                "{:x}",
                md5::compute(format!("{}\n{root}\n{codec:?}", response.username))
            );
            let title = format!(
                "{} - {album} [{quality}] [{}]",
                printable(&wanted.artist),
                letters(&digest)
            );
            Some(Candidate {
                album: if album_words.is_empty() {
                    album.name.to_lowercase()
                } else {
                    String::new()
                },
                offer: Offer {
                    id: digest,
                    title,
                    username: response.username.clone(),
                    root,
                    files,
                    size,
                    lossless: codec.lossless(),
                },
                quality,
                free_slot: response.free_upload_slots,
                queue_size: response.queue_size,
                speed: response.upload_speed,
            })
        })
        .collect()
}

fn total_size(files: &[FileInfo]) -> Option<u64> {
    files
        .iter()
        .try_fold(0u64, |total, file| total.checked_add(file.size))
        .filter(|size| (1..=MAX_OFFER_BYTES).contains(size))
}

fn mentions(text: &str, wanted: &[String]) -> bool {
    let text = text.to_lowercase();
    wanted.iter().all(|word| text.contains(word.as_str()))
}

fn letters(digest: &str) -> String {
    digest
        .bytes()
        .take(8)
        .map(|digit| char::from(b'a' + char::from(digit).to_digit(16).unwrap() as u8))
        .collect()
}

fn album_folder(virtual_path: &str) -> Option<&str> {
    let (folder, _) = virtual_path.rsplit_once('\\')?;
    match folder.rsplit_once('\\') {
        Some((parent, name)) if is_disc(name) => Some(parent),
        _ => Some(folder),
    }
}

fn is_disc(folder: &str) -> bool {
    let folder = folder.to_lowercase();
    ["cd", "disc", "disk"].iter().any(|prefix| {
        folder.strip_prefix(prefix).is_some_and(|rest| {
            rest.trim_start_matches([' ', '-', '_', '.'])
                .starts_with(|c: char| c.is_ascii_digit())
        })
    })
}

fn track_number(virtual_path: &str) -> Option<usize> {
    let name = virtual_path.rsplit('\\').next()?;
    let digits = name.chars().take_while(char::is_ascii_digit).count();
    let (number, rest) = name.split_at(digits);
    if digits == 1
        && let Some(disc_track) = rest.strip_prefix(['-', '.'])
        && disc_track.starts_with(|c: char| c.is_ascii_digit())
    {
        return track_number(disc_track);
    }
    let separated = rest.trim_start().starts_with(['-', '.', ')', '_']);
    if digits > 2 || !(separated || number.starts_with('0')) {
        return None;
    }
    number.parse().ok()
}

fn missing_tracks(files: &[FileInfo]) -> bool {
    let mut discs: BTreeMap<&str, Vec<Option<usize>>> = BTreeMap::new();
    for file in files {
        discs
            .entry(file.name.trim_end_matches(|c| c != '\\'))
            .or_default()
            .push(track_number(&file.name));
    }
    discs.into_values().any(|tracks| {
        let numbers = || tracks.iter().flatten();
        numbers()
            .min()
            .zip(numbers().max())
            .is_some_and(|(first, last)| last - first >= tracks.len() || *last > files.len())
    })
}

#[cfg(test)]
mod tests {
    use soulseek::types::FileAttributes;

    use super::*;

    fn wanted() -> Wanted {
        Wanted {
            artist: "The Artist".into(),
            album: "Some Album".into(),
            year: None,
        }
    }

    fn peer(username: &str, paths: &[String]) -> SearchResponseView {
        SearchResponseView {
            username: username.into(),
            free_upload_slots: true,
            upload_speed: 0,
            queue_size: 0,
            files: paths
                .iter()
                .map(|path| FileInfo {
                    name: path.clone(),
                    size: 100,
                    attributes: FileAttributes::default(),
                })
                .collect(),
        }
    }

    fn album(folder: &str, tracks: std::ops::RangeInclusive<u32>) -> Vec<String> {
        tracks
            .map(|track| format!("Music\\Artist\\{folder}\\{track:02} - Title.flac"))
            .collect()
    }

    fn holders(offers: &[Offer]) -> Vec<&str> {
        offers.iter().map(|offer| offer.username.as_str()).collect()
    }

    #[test]
    fn a_query_drops_the_article_repeats_and_operators() {
        let wanted = Wanted {
            artist: "The -Artist-".into(),
            album: "\"Artist\" *Live".into(),
            year: Some("1994".into()),
        };
        assert_eq!(wanted.query(), "artist live 1994");
    }

    #[test]
    fn a_folder_becomes_one_offer_titled_for_lidarr() {
        let offers = offers(
            &wanted(),
            vec![peer("alice", &album("2001 - Some Album [FLAC]", 1..=3))],
        );
        assert_eq!(offers.len(), 1);
        let offer = &offers[0];
        assert_eq!(offer.root, "Music\\Artist\\2001 - Some Album [FLAC]");
        assert_eq!((offer.files.len(), offer.size), (3, 300));
        let (title, tag) = offer.title.rsplit_once(" [").unwrap();
        assert_eq!(title, "The Artist - Some Album (2001) [FLAC]");
        assert!(
            tag.trim_end_matches(']')
                .bytes()
                .all(|c| c.is_ascii_lowercase())
        );
    }

    #[test]
    fn an_offer_keeps_its_identity_across_searches_and_differs_per_peer() {
        let files = album("Some Album", 1..=3);
        let search = || offers(&wanted(), vec![peer("alice", &files), peer("bob", &files)]);
        let (first, second) = (search(), search());
        assert_eq!(
            (&first[0].id, &first[0].title),
            (&second[0].id, &second[0].title)
        );
        assert_ne!(first[0].id, first[1].id);
        assert_ne!(first[0].title, first[1].title);
    }

    #[test]
    fn disc_folders_belong_to_their_album() {
        let mut files = album("Some Album\\CD1", 1..=3);
        files.extend(album("Some Album\\Disc 2 - Live", 4..=5));
        let offers = offers(&wanted(), vec![peer("alice", &files)]);
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0].root, "Music\\Artist\\Some Album");
        assert_eq!(offers[0].files.len(), 5);
    }

    #[test]
    fn a_gap_on_one_disc_is_not_hidden_by_another() {
        let mut files = album("Some Album\\CD1", 1..=1);
        files.extend(album("Some Album\\CD1", 3..=3));
        files.extend(album("Some Album\\CD2", 1..=2));
        assert!(offers(&wanted(), vec![peer("alice", &files)]).is_empty());
    }

    #[test]
    fn folders_that_do_not_name_the_album_or_miss_tracks_are_dropped() {
        let mut elsewhere = album("Another Album", 1..=3);
        elsewhere.push("Mixtapes\\Best Of\\Artist - Some Album.flac".into());
        let offers = offers(
            &wanted(),
            vec![
                peer("elsewhere", &elsewhere),
                peer("gap", &album("Some Album", 2..=3)),
                peer("single", &["Artist\\Some Album\\Title.flac".into()]),
                peer("whole", &album("Some Album", 1..=3)),
            ],
        );
        assert_eq!(holders(&offers), ["whole"]);
    }

    #[test]
    fn folders_no_honest_peer_would_send_are_dropped() {
        let mut huge = peer("huge", &album("Some Album", 1..=2));
        huge.files[0].size = u64::MAX;
        let long = album(&format!("Some Album {}", "x".repeat(MAX_PATH_BYTES)), 1..=2);
        assert!(offers(&wanted(), vec![huge, peer("long", &long)]).is_empty());
    }

    #[test]
    fn a_large_edition_does_not_push_out_the_common_one() {
        let mut responses = vec![peer("deluxe", &album("Some Album Deluxe", 1..=40))];
        assert_eq!(offers(&wanted(), responses.clone()).len(), 1);
        responses.push(peer("alice", &album("Some Album", 1..=10)));
        assert_eq!(offers(&wanted(), responses.clone()).len(), 2);
        for name in ["one", "two", "three"] {
            let song = "Artist\\Some Album\\01 Hit.flac".to_owned();
            responses.push(peer(name, &[song]));
        }
        let offers = offers(&wanted(), responses);
        assert_eq!(offers.len(), 2);
        assert!(offers.iter().all(|offer| offer.files.len() >= 10));
    }

    #[test]
    fn the_most_available_peers_are_offered_first() {
        let files = album("Some Album", 1..=3);
        let mut responses: Vec<SearchResponseView> = (0..OFFERS_PER_QUALITY as u32 + 2)
            .map(|queue_size| SearchResponseView {
                queue_size,
                free_upload_slots: queue_size != 0,
                ..peer(&format!("peer{queue_size}"), &files)
            })
            .collect();
        responses.reverse();
        let offers = offers(&wanted(), responses);
        assert_eq!(offers.len(), OFFERS_PER_QUALITY);
        assert_eq!(offers[0].username, "peer1");
        assert!(!holders(&offers).contains(&"peer0"));
    }

    #[test]
    fn an_artist_search_judges_each_album_on_its_own() {
        let wanted = Wanted {
            album: String::new(),
            ..wanted()
        };
        let mut files = album("Long Album", 1..=12);
        files.extend(album("Short EP", 1..=3));
        let offers = offers(&wanted, vec![peer("alice", &files)]);
        assert_eq!(offers.len(), 2);
    }

    #[test]
    fn track_numbers_are_told_apart_from_titles() {
        for (name, number) in [
            ("01 Title.mp3", Some(1)),
            ("5. Title.mp3", Some(5)),
            ("12 - Title.mp3", Some(12)),
            ("2-07 Title.mp3", Some(7)),
            ("7 Rings.mp3", None),
            ("99 Problems.mp3", None),
            ("1979 - Title.mp3", None),
            ("01-1979.mp3", Some(1)),
            ("01-50_cent-title.mp3", Some(1)),
            ("Title.mp3", None),
        ] {
            assert_eq!(track_number(&format!("Album\\{name}")), number, "{name}");
        }
    }
}

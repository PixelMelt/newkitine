use soulseek::types::FileInfo;

const LOSSLESS_BITRATE: u32 = 500;
const MP3_BITRATES: &[u32] = &[320, 256, 192, 160, 128, 96];
const AAC_BITRATES: &[u32] = &[320, 256, 192];
const VORBIS_BITRATES: &[u32] = &[500, 320, 256, 224, 192, 160];
const VBR_V0_BITRATE: u32 = 210;
const VBR_V2_BITRATE: u32 = 160;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Codec {
    Flac,
    Alac,
    Wav,
    Ape,
    WavPack,
    Mp3,
    Aac,
    Ogg,
    Opus,
    Wma,
}

impl Codec {
    pub fn of(file: &FileInfo) -> Option<Self> {
        let (_, extension) = file.name.rsplit_once('.')?;
        Some(match extension.to_lowercase().as_str() {
            "flac" => Self::Flac,
            "wav" => Self::Wav,
            "ape" => Self::Ape,
            "wv" => Self::WavPack,
            "mp3" => Self::Mp3,
            "m4a" => {
                let attributes = &file.attributes;
                if attributes.bit_depth.is_some()
                    || attributes
                        .bitrate
                        .is_some_and(|rate| rate > LOSSLESS_BITRATE)
                {
                    Self::Alac
                } else {
                    Self::Aac
                }
            }
            "ogg" => Self::Ogg,
            "opus" => Self::Opus,
            "wma" => Self::Wma,
            _ => return None,
        })
    }

    pub fn lossless(self) -> bool {
        matches!(
            self,
            Self::Flac | Self::Alac | Self::Wav | Self::Ape | Self::WavPack
        )
    }

    pub fn quality(self, files: &[FileInfo]) -> String {
        match self {
            Self::Flac => lossless("FLAC", files),
            Self::Alac => lossless("ALAC", files),
            Self::Wav => "WAV".into(),
            Self::Ape => "APE".into(),
            Self::WavPack => "WavPack".into(),
            Self::Wma => "WMA".into(),
            Self::Mp3 => mp3(files),
            Self::Aac => lossy("AAC", files, AAC_BITRATES),
            Self::Ogg => lossy("OGG", files, VORBIS_BITRATES),
            Self::Opus => lossy("Opus", files, VORBIS_BITRATES),
        }
    }
}

fn lossless(name: &str, files: &[FileInfo]) -> String {
    let deep = files
        .iter()
        .all(|file| file.attributes.bit_depth.is_some_and(|depth| depth >= 24));
    if deep {
        format!("{name} 24bit")
    } else {
        name.into()
    }
}

fn mp3(files: &[FileInfo]) -> String {
    let variable = files.iter().any(|file| file.attributes.vbr == Some(1));
    match bitrate(files) {
        Some(rate) if variable && rate >= VBR_V0_BITRATE => "MP3 VBR V0".into(),
        Some(rate) if variable && rate >= VBR_V2_BITRATE => "MP3 VBR V2".into(),
        _ => lossy("MP3", files, MP3_BITRATES),
    }
}

fn lossy(name: &str, files: &[FileInfo], named: &[u32]) -> String {
    let Some(rate) = bitrate(files) else {
        return name.into();
    };
    let named = named
        .iter()
        .find(|named| u64::from(rate) * 100 >= u64::from(**named) * 97);
    format!("{name} {}", named.unwrap_or(&rate))
}

fn bitrate(files: &[FileInfo]) -> Option<u32> {
    let rates: Vec<u64> = files
        .iter()
        .filter_map(|file| {
            let attributes = &file.attributes;
            attributes
                .bitrate
                .map(u64::from)
                .or_else(|| (file.size / 125).checked_div(u64::from(attributes.length?)))
        })
        .collect();
    let average = rates.iter().sum::<u64>().checked_div(rates.len() as u64)?;
    u32::try_from(average).ok()
}

#[cfg(test)]
mod tests {
    use soulseek::types::FileAttributes;

    use super::*;

    fn file(name: &str, attributes: FileAttributes) -> FileInfo {
        FileInfo {
            name: name.into(),
            size: 8_000_000,
            attributes,
        }
    }

    fn quality(name: &str, bitrate: Option<u32>, vbr: u32, bit_depth: Option<u32>) -> String {
        let file = file(
            name,
            FileAttributes {
                bitrate,
                length: Some(200),
                vbr: Some(vbr),
                sample_rate: None,
                bit_depth,
            },
        );
        Codec::of(&file).unwrap().quality(&[file])
    }

    #[test]
    fn qualities_use_the_names_lidarr_parses() {
        assert_eq!(quality("a.flac", None, 0, Some(16)), "FLAC");
        assert_eq!(quality("a.FLAC", None, 0, Some(24)), "FLAC 24bit");
        assert_eq!(quality("a.m4a", None, 0, Some(16)), "ALAC");
        assert_eq!(quality("a.m4a", Some(256), 0, None), "AAC 256");
        assert_eq!(quality("a.mp3", Some(320), 0, None), "MP3 320");
        assert_eq!(quality("a.mp3", Some(319), 0, None), "MP3 320");
        assert_eq!(quality("a.mp3", Some(224), 0, None), "MP3 192");
        assert_eq!(quality("a.mp3", Some(245), 1, None), "MP3 VBR V0");
        assert_eq!(quality("a.mp3", Some(190), 1, None), "MP3 VBR V2");
        assert_eq!(quality("a.mp3", Some(64), 0, None), "MP3 64");
        assert_eq!(quality("a.mp3", None, 0, None), "MP3 320");
    }

    #[test]
    fn a_file_without_any_rate_names_only_its_codec() {
        let file = file("a.mp3", FileAttributes::default());
        assert_eq!(Codec::Mp3.quality(&[file]), "MP3");
    }

    #[test]
    fn files_lidarr_cannot_import_have_no_codec() {
        for name in ["cover.jpg", "album.cue", "README"] {
            assert_eq!(Codec::of(&file(name, FileAttributes::default())), None);
        }
    }
}

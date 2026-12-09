//! What a stream is made of, shown only when it is known for sure: what
//! the player reports (Spotify's `streamInfo`), or what the stream's own
//! first bytes say (a FLAC header, MP3 or AAC frames).

use std::io::Read;
use std::time::Duration;

use crate::i18n::l;

#[derive(Clone, Debug, PartialEq)]
pub struct Quality {
    /// "FLAC", "MP3", "AAC"; none when only the player's figures are known.
    pub codec: Option<&'static str>,
    pub bits: Option<u8>,
    pub rate: Option<u32>,
    pub kbps: Option<u32>,
    pub lossless: bool,
    /// What a TV sends: its channels ("5.1"), or for Dolby Atmos the
    /// format that carries it ("Dolby Digital Plus").
    pub layout: Option<&'static str>,
}

impl Quality {
    /// Better than a CD: 24 bits, or more than 48 kHz.
    pub fn hi_res(&self) -> bool {
        self.lossless && (self.bits.unwrap_or(0) >= 24 || self.rate.unwrap_or(0) > 48_000)
    }

    /// Dolby Atmos, shown as a mark of its own like Hi-Res.
    pub fn immersive(&self) -> bool {
        self.codec == Some("Dolby Atmos")
    }

    /// "24 bits · 96 kHz", "192 kbit/s" for a lossy stream, "5.1" for
    /// what a TV sends.
    pub fn detail(&self) -> String {
        let mut parts: Vec<String> = self
            .layout
            .map(|layout| layout_label(layout).to_string())
            .into_iter()
            .collect();
        if self.lossless {
            if let Some(bits) = self.bits {
                parts.push(format!("{bits} bits"));
            }
        } else if let Some(kbps) = self.kbps {
            parts.push(format!("{kbps} kbit/s"));
        }
        if let Some(rate) = self.rate {
            parts.push(khz(rate));
        }
        parts.join(" · ")
    }
}

/// A layout as the language on screen says it: the channel counts and
/// format names stay, "stéréo" becomes "stereo".
fn layout_label(layout: &'static str) -> &'static str {
    match layout {
        "stéréo" => l("stéréo", "stereo"),
        other => other,
    }
}

/// A codec as the language on screen says it: "PCM multicanal" is
/// "Multichannel PCM"; the others are names.
pub fn codec_label(codec: &'static str) -> &'static str {
    match codec {
        "PCM multicanal" => l("PCM multicanal", "Multichannel PCM"),
        other => other,
    }
}

/// 44100 → "44,1 kHz" ("44.1 kHz" in English), 48000 → "48 kHz".
fn khz(rate: u32) -> String {
    let tenths = (rate + 50) / 100;
    if tenths.is_multiple_of(10) {
        format!("{} kHz", tenths / 10)
    } else {
        let point = l(",", ".");
        format!("{}{point}{} kHz", tenths / 10, tenths % 10)
    }
}

/// What a player reports in a track's metadata, `bd:16,sr:44100,c:0,l:1,d:0`:
/// bit depth, sample rate and lossless. Only a lossless stream is shown:
/// the player says nothing of a lossy one's bitrate. Spotify's lossless
/// streams are FLAC.
pub fn from_stream_info(info: &str, spotify: bool) -> Option<Quality> {
    let value = |key: &str| {
        info.split(',')
            .filter_map(|part| part.trim().split_once(':'))
            .find(|(k, _)| *k == key)
            .and_then(|(_, v)| v.parse::<u32>().ok())
    };
    if value("l")? != 1 {
        return None;
    }
    Some(Quality {
        codec: spotify.then_some("FLAC"),
        bits: value("bd").filter(|b| *b > 0).map(|b| b as u8),
        rate: value("sr").filter(|r| *r > 0),
        kbps: None,
        lossless: true,
        layout: None,
    })
}

/// What a soundbar says its TV sends (`HTAudioIn`), as SoCo lists the
/// codes; none when nothing comes in or the code is unknown.
pub fn from_tv_input(code: u32) -> Option<Quality> {
    let (codec, layout) = match code {
        2 => ("PCM", "stéréo"),
        7 | 33_554_488 => ("Dolby Digital", "2.0"),
        18 | 84_934_713 => ("Dolby Digital", "5.1"),
        59 => ("Dolby Atmos", "Dolby Digital Plus"),
        61 => ("Dolby Atmos", "TrueHD"),
        63 => ("Dolby Atmos", "MAT 2.0"),
        33_554_434 => ("PCM", "2.0"),
        33_554_490 => ("Dolby Digital Plus", "2.0"),
        33_554_492 => ("Dolby TrueHD", "2.0"),
        33_554_494 => ("PCM multicanal", "2.0"),
        84_934_658 | 84_934_718 => ("PCM multicanal", "5.1"),
        84_934_714 => ("Dolby Digital Plus", "5.1"),
        84_934_716 => ("Dolby TrueHD", "5.1"),
        84_934_721 => ("DTS", "5.1"),
        118_489_090 => ("PCM multicanal", "7.1"),
        118_489_146 => ("Dolby Digital Plus", "7.1"),
        118_489_148 => ("Dolby TrueHD", "7.1"),
        _ => return None,
    };
    Some(Quality {
        codec: Some(codec),
        bits: None,
        rate: None,
        kbps: None,
        lossless: false,
        layout: Some(layout),
    })
}

/// The address a radio's player reads, from its track address:
/// `aac://https://…`, `x-rincon-mp3radio://host/…` or plain HTTP.
pub fn stream_url(uri: &str) -> Option<String> {
    let rest = uri
        .strip_prefix("aac://")
        .or_else(|| uri.strip_prefix("x-rincon-mp3radio:"))
        .unwrap_or(uri);
    // TuneIn writes `x-rincon-mp3radio://https://…`, others `…://host/…`.
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let url = if rest.starts_with("http://") || rest.starts_with("https://") {
        rest.to_string()
    } else if uri.starts_with("aac://") || uri.starts_with("x-rincon-mp3radio:") {
        format!("http://{rest}")
    } else {
        rest.to_string()
    };
    (url.starts_with("http://") || url.starts_with("https://")).then_some(url)
}

/// Reads the first bytes of a stream or a file and tells what it is.
pub fn probe(url: &str) -> Option<Quality> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .build()
        .into();
    let mut response = agent
        .get(url)
        .header("Range", "bytes=0-65535")
        .header("Icy-MetaData", "0")
        .call()
        .ok()?;
    let declared = response
        .headers()
        .get("icy-br")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next()?.trim().parse().ok());
    let mut bytes = Vec::with_capacity(65_536);
    response
        .body_mut()
        .as_reader()
        .take(65_536)
        .read_to_end(&mut bytes)
        .ok()?;
    sniff(&bytes, declared)
}

/// What the bytes are: a FLAC header, MP3 frames or AAC (ADTS) frames.
/// `declared` is the bitrate the server announces (`icy-br`).
pub fn sniff(bytes: &[u8], declared: Option<u32>) -> Option<Quality> {
    flac(bytes)
        .or_else(|| mp3(bytes, declared))
        .or_else(|| adts(bytes, declared))
}

/// A FLAC stream's header (`fLaC` and its STREAMINFO block), also inside
/// an Ogg page.
fn flac(bytes: &[u8]) -> Option<Quality> {
    let head = &bytes[..bytes.len().min(256)];
    let at = head.windows(4).position(|w| w == b"fLaC")?;
    // The block header (type 0, STREAMINFO) then its 34 bytes.
    let info = bytes.get(at + 8..at + 8 + 18)?;
    if bytes.get(at + 4)? & 0x7F != 0 {
        return None;
    }
    let rate =
        (u32::from(info[10]) << 12) | (u32::from(info[11]) << 4) | (u32::from(info[12]) >> 4);
    let bits = (((info[12] & 1) << 4) | (info[13] >> 4)) + 1;
    (rate > 0).then_some(Quality {
        codec: Some("FLAC"),
        bits: Some(bits),
        rate: Some(rate),
        kbps: None,
        lossless: true,
        layout: None,
    })
}

/// MP3 frames, found by their sync and checked by chaining several in a
/// row. The bitrate counts only when every frame has the same.
fn mp3(bytes: &[u8], declared: Option<u32>) -> Option<Quality> {
    let mut start = 0;
    if bytes.starts_with(b"ID3") && bytes.len() > 10 {
        let size = bytes[6..10]
            .iter()
            .fold(0usize, |n, b| (n << 7) | usize::from(b & 0x7F));
        start = 10 + size;
    }
    for at in start..bytes.len().saturating_sub(4) {
        let Some(first) = mp3_frame(&bytes[at..]) else {
            continue;
        };
        let mut rates = vec![first.1];
        let mut next = at + first.0;
        while rates.len() < 8 {
            match bytes.get(next..).and_then(mp3_frame) {
                Some((length, kbps, rate)) if rate == first.2 => {
                    rates.push(kbps);
                    next += length;
                }
                _ => break,
            }
        }
        if rates.len() < 5 {
            continue;
        }
        let constant = rates.iter().all(|r| *r == first.1);
        return Some(Quality {
            codec: Some("MP3"),
            bits: None,
            rate: Some(first.2),
            kbps: if constant { Some(first.1) } else { declared },
            lossless: false,
            layout: None,
        });
    }
    None
}

/// One MP3 (MPEG audio layer III) frame header: its length, bitrate and
/// sample rate.
fn mp3_frame(bytes: &[u8]) -> Option<(usize, u32, u32)> {
    let h = bytes.get(..4)?;
    if h[0] != 0xFF || h[1] & 0xE0 != 0xE0 {
        return None;
    }
    let version = (h[1] >> 3) & 3; // 3: MPEG-1, 2: MPEG-2, 0: MPEG-2.5
    let layer = (h[1] >> 1) & 3; // 1: layer III
    if version == 1 || layer != 1 {
        return None;
    }
    let index = usize::from(h[2] >> 4);
    let rate_index = usize::from((h[2] >> 2) & 3);
    if index == 0 || index == 15 || rate_index == 3 {
        return None;
    }
    const V1: [u32; 15] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    const V2: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let (kbps, rate, factor) = match version {
        3 => (V1[index], [44_100, 48_000, 32_000][rate_index], 144),
        2 => (V2[index], [22_050, 24_000, 16_000][rate_index], 72),
        _ => (V2[index], [11_025, 12_000, 8_000][rate_index], 72),
    };
    let padding = usize::from((h[2] >> 1) & 1);
    let length = (factor * kbps * 1000 / rate) as usize + padding;
    (length > 4).then_some((length, kbps, rate))
}

/// AAC frames in ADTS, as most radios send them. The sample rate in a
/// frame is the core's, half the real one for HE-AAC, so it is left out;
/// the bitrate is the server's, or the frames' average when it lands on
/// a usual value.
fn adts(bytes: &[u8], declared: Option<u32>) -> Option<Quality> {
    const RATES: [u32; 13] = [
        96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025,
        8_000, 7_350,
    ];
    let header = |at: usize| -> Option<(usize, u32)> {
        let h = bytes.get(at..at + 7)?;
        if h[0] != 0xFF || h[1] & 0xF6 != 0xF0 {
            return None;
        }
        let rate = *RATES.get(usize::from((h[2] >> 2) & 0xF))?;
        let length =
            (usize::from(h[3] & 3) << 11) | (usize::from(h[4]) << 3) | usize::from(h[5] >> 5);
        (length > 7).then_some((length, rate))
    };
    for at in 0..bytes.len().saturating_sub(7) {
        let Some((length, rate)) = header(at) else {
            continue;
        };
        let mut lengths = vec![length];
        let mut next = at + length;
        while let Some((length, r)) = header(next) {
            if r != rate {
                break;
            }
            lengths.push(length);
            next += length;
        }
        if lengths.len() < 8 {
            continue;
        }
        let average = lengths.iter().sum::<usize>() as f64 / lengths.len() as f64;
        let measured = average * 8.0 * f64::from(rate) / 1024.0 / 1000.0;
        const USUAL: [u32; 12] = [24, 32, 48, 64, 96, 112, 128, 160, 192, 256, 320, 384];
        let usual = USUAL
            .into_iter()
            .find(|u| (measured - f64::from(*u)).abs() <= f64::from(*u) * 0.04);
        return Some(Quality {
            codec: Some("AAC"),
            bits: None,
            rate: None,
            kbps: declared.or(usual),
            lossless: false,
            layout: None,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotify_lossless_reads_from_the_player() {
        let q = from_stream_info("bd:16,sr:44100,c:0,l:1,d:0", true).unwrap();
        assert_eq!(q.codec, Some("FLAC"));
        assert_eq!(q.detail(), "16 bits · 44,1 kHz");
        assert!(!q.hi_res());
        let hi = from_stream_info("bd:24,sr:48000,c:0,l:1,d:0", false).unwrap();
        assert!(hi.hi_res() && hi.codec.is_none());
        assert_eq!(from_stream_info("bd:16,sr:44100,c:0,l:0,d:0", true), None);
        assert_eq!(from_stream_info("", true), None);
    }

    #[test]
    fn a_radio_address_gives_its_stream() {
        assert_eq!(
            stream_url("aac://https://stream9.xdevel.com/a/icecast.audio").as_deref(),
            Some("https://stream9.xdevel.com/a/icecast.audio")
        );
        assert_eq!(
            stream_url("x-rincon-mp3radio://radio.example/live.mp3").as_deref(),
            Some("http://radio.example/live.mp3")
        );
        assert_eq!(
            stream_url("x-rincon-mp3radio://https://tunein.example/bump.mp3").as_deref(),
            Some("https://tunein.example/bump.mp3")
        );
        assert_eq!(stream_url("x-sonosapi-stream:station%3aFIP?sid=585"), None);
    }

    #[test]
    fn a_flac_header_tells_bits_and_rate() {
        // fLaC, a last STREAMINFO block of 34 bytes: 96 kHz, 2 channels, 24 bits.
        let mut bytes = b"fLaC\x80\x00\x00\x22".to_vec();
        let mut info = [0u8; 34];
        let (rate, channels, bits) = (96_000u32, 2u8, 24u8);
        info[10] = (rate >> 12) as u8;
        info[11] = (rate >> 4) as u8;
        info[12] = ((rate & 0xF) as u8) << 4 | (channels - 1) << 1 | (bits - 1) >> 4;
        info[13] = ((bits - 1) & 0xF) << 4;
        bytes.extend_from_slice(&info);
        let q = sniff(&bytes, None).unwrap();
        assert_eq!(
            (q.codec, q.bits, q.rate),
            (Some("FLAC"), Some(24), Some(96_000))
        );
        assert!(q.hi_res());
        assert_eq!(q.detail(), "24 bits · 96 kHz");
    }

    #[test]
    fn constant_mp3_frames_give_their_bitrate() {
        // MPEG-1 layer III, 128 kbit/s, 44.1 kHz: 417 bytes a frame.
        let frame = |len: usize| {
            let mut f = vec![0u8; len];
            f[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            f
        };
        let mut bytes = vec![0x12, 0x34];
        for _ in 0..6 {
            bytes.extend(frame(417));
        }
        let q = sniff(&bytes, None).unwrap();
        assert_eq!(
            (q.codec, q.kbps, q.rate),
            (Some("MP3"), Some(128), Some(44_100))
        );
        assert_eq!(q.detail(), "128 kbit/s · 44,1 kHz");
    }

    #[test]
    fn aac_frames_give_a_usual_bitrate() {
        // ADTS, AAC LC, 44.1 kHz, frames of 557 bytes ≈ 192 kbit/s.
        let frame = |len: usize| {
            let mut f = vec![0u8; len];
            f[0] = 0xFF;
            f[1] = 0xF1;
            f[2] = (1 << 6) | (4 << 2);
            f[3] = 0x80 | ((len >> 11) & 3) as u8;
            f[4] = (len >> 3) as u8;
            f[5] = ((len & 7) << 5) as u8 | 0x1F;
            f[6] = 0xFC;
            f
        };
        let mut bytes = vec![0x00, 0x42];
        for _ in 0..10 {
            bytes.extend(frame(557));
        }
        let q = sniff(&bytes, None).unwrap();
        assert_eq!((q.codec, q.kbps, q.rate), (Some("AAC"), Some(192), None));
        assert_eq!(q.detail(), "192 kbit/s");
        // The server's figure wins when it gives one.
        assert_eq!(sniff(&bytes, Some(128)).unwrap().kbps, Some(128));
    }

    #[test]
    fn a_tv_input_names_its_format() {
        let atmos = from_tv_input(59).unwrap();
        assert!(atmos.immersive());
        assert_eq!(atmos.detail(), "Dolby Digital Plus");
        let film = from_tv_input(84_934_714).unwrap();
        assert_eq!(
            (film.codec, film.detail().as_str()),
            (Some("Dolby Digital Plus"), "5.1")
        );
        assert!(!film.immersive() && !film.hi_res());
        // No input, no sound, or a code nobody listed: nothing shown.
        for code in [0, 21, 22, 33_554_454, 12_345] {
            assert_eq!(from_tv_input(code), None);
        }
    }
}

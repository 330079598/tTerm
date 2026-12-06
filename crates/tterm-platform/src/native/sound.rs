//! The notification tones and the terminal bell, synthesized as small WAV
//! images in memory so no sound file ships, and played through the system's own
//! player.

use std::path::Path;

/// Mono 16-bit audio at the rate the browser timers use.
const SAMPLE_RATE: u32 = 44_100;
const SAMPLE_BYTES: usize = 2;
const CHANNELS: u16 = 1;
const BITS_PER_SAMPLE: u16 = 16;
/// The canonical PCM header every image here starts with.
const WAV_HEADER_BYTES: usize = 44;
/// A notification tone stays short; the browser's own envelope is cut here.
const MAX_TONE_SECONDS: f64 = 0.32;
/// The bell's single short note.
const BELL_SECONDS: f64 = 0.2;
/// Every note fades in over this long, as the browser envelope does.
const ATTACK_SECONDS: f64 = 0.01;
/// The relative level a note's fade reaches at the end of its decay.
const FADE_FLOOR: f64 = 0.0001;
/// How many samples are faded at each end so a cut tone never clicks.
const EDGE_SAMPLES: usize = 64;

/// One synthesized note, as `src/lib/notificationSound.ts` describes it.
#[derive(Clone, Copy, Debug)]
struct ToneNote {
    /// In Hz.
    frequency: f64,
    /// The pitch to slide to over the note, in Hz.
    glide_to: Option<f64>,
    /// Seconds after the tone starts.
    at: f64,
    /// Seconds the note takes to fade out.
    decay: f64,
    /// Peak gain, from 0 to 1.
    gain: f64,
}

impl ToneNote {
    const fn new(frequency: f64, at: f64, decay: f64, gain: f64) -> Self {
        Self {
            frequency,
            glide_to: None,
            at,
            decay,
            gain,
        }
    }

    const fn glide(frequency: f64, glide_to: f64, at: f64, decay: f64, gain: f64) -> Self {
        Self {
            frequency,
            glide_to: Some(glide_to),
            at,
            decay,
            gain,
        }
    }
}

/// Two notes a fifth apart, the second rising over the first.
const CHIME: &[ToneNote] = &[
    ToneNote::new(880.0, 0.0, 0.5, 0.12),
    ToneNote::new(1318.5, 0.12, 0.7, 0.12),
];
/// A small bell; its overtones are what make it sound struck.
const DING: &[ToneNote] = &[
    ToneNote::new(1046.5, 0.0, 0.9, 0.14),
    ToneNote::new(2093.0, 0.0, 0.4, 0.03),
    ToneNote::new(2890.0, 0.0, 0.25, 0.015),
];
/// A short blip whose pitch slides up.
const POP: &[ToneNote] = &[ToneNote::glide(520.0, 1100.0, 0.0, 0.12, 0.16)];
/// Three rising notes.
const RISE: &[ToneNote] = &[
    ToneNote::new(784.0, 0.0, 0.3, 0.1),
    ToneNote::new(988.0, 0.09, 0.3, 0.1),
    ToneNote::new(1175.0, 0.18, 0.5, 0.1),
];
/// The terminal bell: one 880 Hz tone, as `src/lib/bellSound.ts` plays it.
const BELL: &[ToneNote] = &[ToneNote::new(880.0, 0.0, 0.18, 0.15)];

/// The notes of a built-in notification tone, or `None` for another name.
fn notes(name: &str) -> Option<&'static [ToneNote]> {
    match name {
        "chime" => Some(CHIME),
        "ding" => Some(DING),
        "pop" => Some(POP),
        "rise" => Some(RISE),
        _ => None,
    }
}

/// The WAV image of a built-in notification tone, or `None` for an unknown name.
pub fn builtin_sound_bytes(name: &str) -> Option<Vec<u8>> {
    notes(name).map(|notes| render_wav(notes, MAX_TONE_SECONDS))
}

/// The WAV image of the terminal bell's short tone.
pub fn bell_sound_bytes() -> Vec<u8> {
    render_wav(BELL, BELL_SECONDS)
}

/// Plays a built-in notification tone; `false` when the name is unknown or no
/// player could start.
pub fn play_builtin_sound(name: &str) -> bool {
    match notes(name) {
        Some(notes) => platform::play_bytes(name, &render_wav(notes, MAX_TONE_SECONDS)),
        None => false,
    }
}

/// Plays the terminal bell; `false` when no player could start.
pub fn play_bell_sound() -> bool {
    platform::play_bytes("bell", &bell_sound_bytes())
}

/// Plays a sound file the settings picked, without blocking the caller. Returns
/// `false` when no player accepted the file, so the caller can fall back to the
/// system notification's own sound.
pub fn play_custom_sound_file(path: &Path) -> bool {
    platform::play_file(path)
}

/// Renders the notes into a mono 16-bit PCM WAV image.
fn render_wav(notes: &[ToneNote], seconds: f64) -> Vec<u8> {
    let frames = (seconds * f64::from(SAMPLE_RATE)).round().max(1.0) as usize;
    let mut samples = vec![0i16; frames];
    for note in notes {
        render_note(note, &mut samples);
    }
    fade_edges(&mut samples);

    let data_bytes = frames * SAMPLE_BYTES;
    let mut wav = Vec::with_capacity(WAV_HEADER_BYTES + data_bytes);
    wav.extend_from_slice(b"RIFF");
    push_u32(&mut wav, (WAV_HEADER_BYTES + data_bytes - 8) as u32);
    wav.extend_from_slice(b"WAVEfmt ");
    push_u32(&mut wav, 16);
    push_u16(&mut wav, 1);
    push_u16(&mut wav, CHANNELS);
    push_u32(&mut wav, SAMPLE_RATE);
    push_u32(
        &mut wav,
        SAMPLE_RATE * u32::from(CHANNELS) * u32::from(BITS_PER_SAMPLE) / 8,
    );
    push_u16(&mut wav, CHANNELS * BITS_PER_SAMPLE / 8);
    push_u16(&mut wav, BITS_PER_SAMPLE);
    wav.extend_from_slice(b"data");
    push_u32(&mut wav, data_bytes as u32);
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

/// Adds one note to the buffer, mixing it with the notes already there.
fn render_note(note: &ToneNote, samples: &mut [i16]) {
    let start = (note.at * f64::from(SAMPLE_RATE)).round() as usize;
    let gain = note.gain.clamp(0.0, 1.0);
    let decay = note.decay.max(ATTACK_SECONDS * 2.0);
    let mut phase = 0.0_f64;
    for (index, sample) in samples.iter_mut().enumerate().skip(start) {
        let time = (index - start) as f64 / f64::from(SAMPLE_RATE);
        if time > decay {
            break;
        }
        let frequency = match note.glide_to {
            Some(target) => {
                note.frequency * (target / note.frequency).powf((time / decay).min(1.0))
            }
            None => note.frequency,
        };
        phase += std::f64::consts::TAU * frequency / f64::from(SAMPLE_RATE);
        let mixed =
            f64::from(*sample) / f64::from(i16::MAX) + envelope(time, decay, gain) * phase.sin();
        *sample = (mixed.clamp(-1.0, 1.0) * f64::from(i16::MAX)).round() as i16;
    }
}

/// The browser's attack and exponential fade: silence to `gain` and back.
fn envelope(time: f64, decay: f64, gain: f64) -> f64 {
    if time < ATTACK_SECONDS {
        gain * (time / ATTACK_SECONDS)
    } else {
        let fade =
            ((time - ATTACK_SECONDS) / (decay - ATTACK_SECONDS).max(ATTACK_SECONDS)).min(1.0);
        gain * FADE_FLOOR.powf(fade)
    }
}

/// Fades the first and last samples so a tone never starts or stops with a click.
fn fade_edges(samples: &mut [i16]) {
    let length = samples.len();
    let edge = EDGE_SAMPLES.min(length / 2);
    if edge == 0 {
        return;
    }
    for (index, sample) in samples.iter_mut().take(edge).enumerate() {
        let factor = index as f64 / edge as f64;
        *sample = (f64::from(*sample) * factor).round() as i16;
    }
    for (index, sample) in samples.iter_mut().rev().take(edge).enumerate() {
        let factor = index as f64 / edge as f64;
        *sample = (f64::from(*sample) * factor).round() as i16;
    }
}

fn push_u16(buffer: &mut Vec<u8>, value: u16) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

#[cfg(windows)]
mod platform {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::Mutex;
    use windows::Win32::Media::Audio::{
        PlaySoundW, SND_ASYNC, SND_FILENAME, SND_MEMORY, SND_NODEFAULT, SND_PURGE,
    };
    use windows::core::PCWSTR;

    /// The image the player is reading. `SND_ASYNC` reads it after the call
    /// returns, so it must outlive playback; a new sound stops the old one first.
    static ACTIVE: Mutex<Vec<u8>> = Mutex::new(Vec::new());

    pub(super) fn play_bytes(_name: &str, bytes: &[u8]) -> bool {
        let Ok(mut active) = ACTIVE.lock() else {
            return false;
        };
        // Stopping the previous sound is what makes replacing its buffer safe.
        // SAFETY: a null sound with SND_PURGE stops this process's playback.
        unsafe {
            let _ = PlaySoundW(PCWSTR::null(), None, SND_PURGE);
        }
        active.clear();
        active.extend_from_slice(bytes);
        // SAFETY: `active` keeps the image alive until the next call stops the sound.
        let played = unsafe {
            PlaySoundW(
                PCWSTR(active.as_ptr().cast()),
                None,
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            )
        };
        played.as_bool()
    }

    pub(super) fn play_file(path: &Path) -> bool {
        // PlaySound only plays WAV files; other formats fall back to the system sound.
        if !path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("wav"))
            || !path.is_file()
        {
            return false;
        }
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: the path is a live nul-terminated string for the duration of the call.
        let played = unsafe {
            PlaySoundW(
                PCWSTR(wide.as_ptr()),
                None,
                SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
            )
        };
        played.as_bool()
    }
}

#[cfg(unix)]
mod unix_player {
    use std::path::{Path, PathBuf};

    /// Writes a built-in tone to the temporary folder, where the system player
    /// can open it, and reuses an image that has not changed.
    pub(super) fn cached_wav(name: &str, bytes: &[u8]) -> Option<PathBuf> {
        let path = std::env::temp_dir().join(format!("tterm-sound-{name}.wav"));
        if std::fs::read(&path).ok().as_deref() != Some(bytes) {
            std::fs::write(&path, bytes).ok()?;
        }
        Some(path)
    }

    /// Starts a player and reaps it in the background so the caller never waits.
    pub(super) fn spawn(player: &str, extra_args: &[&str], path: &Path) -> bool {
        let child = std::process::Command::new(player)
            .args(extra_args)
            .arg(path)
            .spawn();
        let Ok(mut child) = child else {
            return false;
        };
        // Reaping in the background keeps the caller non-blocking without a zombie.
        let _ = std::thread::Builder::new().spawn(move || {
            let _ = child.wait();
        });
        true
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::unix_player;
    use std::path::Path;

    const PLAYER: &str = "/usr/bin/afplay";

    pub(super) fn play_bytes(name: &str, bytes: &[u8]) -> bool {
        unix_player::cached_wav(name, bytes)
            .is_some_and(|path| unix_player::spawn(PLAYER, &[], &path))
    }

    pub(super) fn play_file(path: &Path) -> bool {
        unix_player::spawn(PLAYER, &[], path)
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use super::unix_player;
    use std::path::Path;

    /// PipeWire's PulseAudio shim serves `paplay`; plain ALSA systems have `aplay`.
    const PLAYERS: &[&str] = &["paplay", "aplay"];

    fn spawn_any(path: &Path) -> bool {
        PLAYERS
            .iter()
            .any(|player| unix_player::spawn(player, &[], path))
    }

    pub(super) fn play_bytes(name: &str, bytes: &[u8]) -> bool {
        unix_player::cached_wav(name, bytes).is_some_and(|path| spawn_any(&path))
    }

    pub(super) fn play_file(path: &Path) -> bool {
        spawn_any(path)
    }
}

#[cfg(not(any(windows, unix)))]
mod platform {
    use std::path::Path;

    pub(super) fn play_bytes(_name: &str, _bytes: &[u8]) -> bool {
        false
    }

    pub(super) fn play_file(_path: &Path) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_u16(bytes: &[u8], offset: usize) -> u16 {
        u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
    }

    fn read_u32(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ])
    }

    /// Checks every header field and returns the payload's length.
    fn assert_valid_wav(wav: &[u8]) -> usize {
        assert!(wav.len() > WAV_HEADER_BYTES, "the image has no samples");
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(read_u32(wav, 16), 16, "the PCM chunk must be canonical");
        assert_eq!(read_u16(wav, 20), 1, "the format must be PCM");
        assert_eq!(read_u16(wav, 22), 1, "the audio must be mono");
        assert_eq!(read_u32(wav, 24), SAMPLE_RATE);
        assert_eq!(read_u32(wav, 28), SAMPLE_RATE * 2, "the byte rate");
        assert_eq!(read_u16(wav, 32), 2, "the block alignment");
        assert_eq!(read_u16(wav, 34), 16, "the sample size");
        assert_eq!(&wav[36..40], b"data");
        let data = read_u32(wav, 40) as usize;
        assert_eq!(read_u32(wav, 4) as usize, 36 + data, "the RIFF size");
        assert_eq!(wav.len(), WAV_HEADER_BYTES + data);
        assert_eq!(data % SAMPLE_BYTES, 0, "a whole number of samples");
        data
    }

    fn samples(wav: &[u8]) -> impl DoubleEndedIterator<Item = i16> + '_ {
        wav[WAV_HEADER_BYTES..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|bytes| i16::from_le_bytes(*bytes))
    }

    fn seconds(wav: &[u8]) -> f64 {
        let frames = samples(wav).count() as f64;
        frames / f64::from(SAMPLE_RATE)
    }

    #[test]
    fn every_builtin_tone_is_a_valid_short_wav() {
        for name in ["chime", "ding", "pop", "rise"] {
            let wav = builtin_sound_bytes(name).unwrap_or_else(|| panic!("{name} must exist"));
            assert_valid_wav(&wav);
            let length = seconds(&wav);
            assert!(
                (0.12..=MAX_TONE_SECONDS).contains(&length),
                "{name} lasts {length}s"
            );
            assert!(
                samples(&wav).any(|sample| sample.unsigned_abs() > 500),
                "{name} is silent"
            );
            assert_eq!(samples(&wav).next(), Some(0), "{name} starts with a click");
            assert_eq!(samples(&wav).last(), Some(0), "{name} ends with a click");
        }
    }

    #[test]
    fn the_bell_is_a_valid_short_wav() {
        let wav = bell_sound_bytes();
        assert_valid_wav(&wav);
        let length = seconds(&wav);
        assert!((0.1..=0.25).contains(&length), "the bell lasts {length}s");
        assert!(
            samples(&wav).any(|sample| sample.unsigned_abs() > 500),
            "the bell is silent"
        );
    }

    #[test]
    fn unknown_names_have_no_sound() {
        assert!(builtin_sound_bytes("system").is_none());
        assert!(builtin_sound_bytes("custom").is_none());
        assert!(builtin_sound_bytes("").is_none());
    }

    #[test]
    fn the_envelope_fades_in_and_out() {
        assert_eq!(envelope(0.0, 0.5, 0.12), 0.0);
        let peak = envelope(ATTACK_SECONDS, 0.5, 0.12);
        assert!((peak - 0.12).abs() < 1e-9, "the attack reaches the gain");
        assert!(
            envelope(0.5, 0.5, 0.12) < FADE_FLOOR,
            "the fade ends near silence"
        );
        assert!(envelope(0.4, 0.5, 0.12) > envelope(0.5, 0.5, 0.12));
    }
}

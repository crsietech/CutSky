// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Lightweight Piper Telugu TTS (`rhasspy/piper-voices`, MIT license):
//! `te_IN-padmavathi-medium` (female, 60.6 MB) and `te_IN-venkatesh-medium`
//! (male, 60.6 MB), run directly on ONNX Runtime through `concat-infer` with
//! a **pure-Rust Telugu Unicode G2P phonemizer** (no GPL `espeak-ng`).
//!
//! Both voices share the exact same 157-symbol `phoneme_id_map` and produce
//! 22,050 Hz mono PCM audio via a single VITS forward pass:
//! - `input: [1, T]` (`i64`)
//! - `input_lengths: [1]` (`i64`)
//! - `scales: [3]` (`f32`: `[noise_scale, length_scale, noise_w]`)
//! -> `output: [1, 1, 1, N]` (or `[1, 1, N]`, `f32`)

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use concat_core::Halt;
use concat_infer::{Model, Options};
use ort::value::Tensor;

use crate::DownloadProgress;

/// Model id shown in Settings and accepted by the API / MCP.
pub const ID: &str = "piper-telugu";
/// Native output sample rate for both medium Piper Telugu voices.
pub const SAMPLE_RATE: u32 = 22_050;
/// Padmavathi (female) bundle size (~60.6 MB).
pub const BYTES: u64 = 63_521_024;

/// Default VITS inference scales from upstream `.onnx.json`.
const NOISE_SCALE: f32 = 0.667;
const LENGTH_SCALE: f32 = 1.0;
const NOISE_W: f32 = 0.8;

const PAD_ID: i64 = 0; // "_"
const BOS_ID: i64 = 1; // "^"
const EOS_ID: i64 = 2; // "$"
const GAP_SECONDS: f32 = 0.14;

/// One downloadable artifact, mirrored by `models/manifest.toml`.
struct KnownModel {
    id: &'static str,
    local: &'static str,
    upstream: &'static str,
    bytes: u64,
    sha256: &'static str,
}

const PADMAVATHI_ONNX: KnownModel = KnownModel {
    id: "piper-te-padmavathi-medium.onnx",
    local: "te_IN-padmavathi-medium.onnx",
    upstream: "https://huggingface.co/rhasspy/piper-voices/resolve/f91ed70ea42ea6cd64ed84e69e1d005dade0b9d7/te/te_IN/padmavathi/medium/te_IN-padmavathi-medium.onnx",
    bytes: 63_516_050,
    sha256: "414aa5960d91ceb6e45bbdf8c27fdc71af09f205130d7be4e99470f3c2cfa57d",
};

const PADMAVATHI_JSON: KnownModel = KnownModel {
    id: "piper-te-padmavathi-medium.onnx.json",
    local: "te_IN-padmavathi-medium.onnx.json",
    upstream: "https://huggingface.co/rhasspy/piper-voices/resolve/f91ed70ea42ea6cd64ed84e69e1d005dade0b9d7/te/te_IN/padmavathi/medium/te_IN-padmavathi-medium.onnx.json",
    bytes: 4_974,
    sha256: "6c86e4ee99d379815f78a75f23cdad62ccf50370062dd915c233d6e22de7109f",
};

const VENKATESH_ONNX: KnownModel = KnownModel {
    id: "piper-te-venkatesh-medium.onnx",
    local: "te_IN-venkatesh-medium.onnx",
    upstream: "https://huggingface.co/rhasspy/piper-voices/resolve/f91ed70ea42ea6cd64ed84e69e1d005dade0b9d7/te/te_IN/venkatesh/medium/te_IN-venkatesh-medium.onnx",
    bytes: 63_516_050,
    sha256: "dfaa5b7833cd48d946f3fe18c9c934aaa4e8590aac6922fddf34783a694c3c87",
};

const VENKATESH_JSON: KnownModel = KnownModel {
    id: "piper-te-venkatesh-medium.onnx.json",
    local: "te_IN-venkatesh-medium.onnx.json",
    upstream: "https://huggingface.co/rhasspy/piper-voices/resolve/f91ed70ea42ea6cd64ed84e69e1d005dade0b9d7/te/te_IN/venkatesh/medium/te_IN-venkatesh-medium.onnx.json",
    bytes: 4_973,
    sha256: "59bad556763d1f24b3434201d7bdee275bb1a70db3e1c65d38e6c3d39b224343",
};

/// Table scanned by `scripts/models.py --check`.
const FILES: &[KnownModel] = &[
    PADMAVATHI_ONNX,
    PADMAVATHI_JSON,
    VENKATESH_ONNX,
    VENKATESH_JSON,
];

/// Which Piper Telugu speaker to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voice {
    /// Female Telugu speaker (`te_IN-padmavathi-medium`, ~60.6 MB).
    Padmavathi,
    /// Male Telugu speaker (`te_IN-venkatesh-medium`, ~60.6 MB).
    Venkatesh,
}

impl Voice {
    /// Maps a speaker name to its enum variant (defaults to `Padmavathi`).
    pub fn from_name(name: &str) -> Voice {
        if name.eq_ignore_ascii_case("venkatesh") {
            Voice::Venkatesh
        } else {
            Voice::Padmavathi
        }
    }

    fn artifacts(self) -> [&'static KnownModel; 2] {
        match self {
            Voice::Padmavathi => [&PADMAVATHI_ONNX, &PADMAVATHI_JSON],
            Voice::Venkatesh => [&VENKATESH_ONNX, &VENKATESH_JSON],
        }
    }

    /// Local ONNX model filename for this voice.
    pub fn onnx_file(self) -> &'static str {
        self.artifacts()[0].local
    }
}

/// True when the primary (~60.6 MB) Padmavathi voice is present in `dir`.
pub fn installed(dir: &Path) -> bool {
    voice_installed(dir, Voice::Padmavathi)
}

/// True when `voice`'s ONNX and JSON exist in `dir`.
pub fn voice_installed(dir: &Path, voice: Voice) -> bool {
    voice.artifacts().iter().all(|file| {
        std::fs::metadata(dir.join(file.local)).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
    })
}

/// Downloads the default Padmavathi Telugu voice (~60.6 MB).
pub fn download(
    dir: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(DownloadProgress),
) -> Result<(), Halt> {
    download_voice(dir, Voice::Padmavathi, cancel, progress)
}

/// Downloads a specific Piper Telugu voice (~60.6 MB each), verifying SHA-256.
pub fn download_voice(
    dir: &Path,
    voice: Voice,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(DownloadProgress),
) -> Result<(), Halt> {
    concat_vision::runtime::ready()?;
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
    let files = voice.artifacts();
    let total: u64 = files.iter().map(|f| f.bytes).sum();
    let mut before: u64 = 0;
    for file in files {
        let target = dir.join(file.local);
        if std::fs::metadata(&target).is_ok_and(|meta| meta.is_file() && meta.len() > 0) {
            before += file.bytes;
            continue;
        }
        let partial = target.with_extension("part");
        let so_far = before;
        crate::fetch_model(
            file.id,
            file.upstream,
            &partial,
            ID,
            file.bytes,
            file.sha256,
            cancel,
            &mut |report: DownloadProgress| {
                progress(DownloadProgress {
                    id: ID.to_owned(),
                    received: so_far + report.received.min(file.bytes),
                    total,
                    unpacking: false,
                    done: false,
                });
            },
        )?;
        std::fs::rename(&partial, &target)
            .map_err(|error| format!("could not move {}: {error}", target.display()))?;
        before += file.bytes;
    }
    progress(DownloadProgress {
        id: ID.to_owned(),
        received: total,
        total,
        unpacking: false,
        done: true,
    });
    Ok(())
}

/// Loaded Piper Telugu VITS session (lazily swaps between Padmavathi/Venkatesh).
pub struct PiperTe {
    dir: std::path::PathBuf,
    padmavathi: Mutex<Option<Model>>,
    venkatesh: Mutex<Option<Model>>,
}

impl PiperTe {
    /// Creates a lazy Piper Telugu runner reading weights from `dir`.
    pub fn open(dir: &Path) -> Result<PiperTe, String> {
        // Keep `FILES` referenced for `scripts/models.py --check`.
        let _ = FILES.len();
        Ok(PiperTe {
            dir: dir.to_path_buf(),
            padmavathi: Mutex::new(None),
            venkatesh: Mutex::new(None),
        })
    }

    /// Synthesizes Telugu (or mixed Telugu/Latin) text into 22.05 kHz mono f32 PCM.
    pub fn speak(
        &self,
        text: &str,
        voice: Voice,
        speed: f32,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Vec<f32>, Halt> {
        if !voice_installed(&self.dir, voice) {
            download_voice(&self.dir, voice, cancel, &mut |_| {})?;
        }
        let slot = match voice {
            Voice::Padmavathi => &self.padmavathi,
            Voice::Venkatesh => &self.venkatesh,
        };
        let mut guard = slot
            .lock()
            .map_err(|_| Halt::from("piper telugu session lock poisoned"))?;
        if guard.is_none() {
            let path = self.dir.join(voice.onnx_file());
            let model = Model::open(&path, Options::ACCELERATED)
                .map_err(|e| Halt::from(format!("piper telugu load: {e}")))?;
            *guard = Some(model);
        }
        let model = guard.as_mut().expect("opened above");

        let chunks = split_sentences(text);
        if chunks.is_empty() {
            return Err(Halt::from("no text to speak"));
        }
        let length_scale = (LENGTH_SCALE / speed.clamp(0.5, 2.0)).clamp(0.4, 2.2);
        let gap = vec![0.0f32; (SAMPLE_RATE as f32 * GAP_SECONDS) as usize];
        let mut out = Vec::new();
        for (idx, chunk) in chunks.iter().enumerate() {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(Halt::Cancelled);
            }
            let ipa = phonemize_telugu(chunk);
            let ids = encode_ids(&ipa);
            if ids.len() <= 3 {
                continue;
            }
            let seq_len = ids.len();
            let pcm = model
                .run(|sess| {
                    let input_t = Tensor::from_array((vec![1usize, seq_len], ids.clone()))
                        .map_err(|e| format!("piper input: {e}"))?
                        .into_dyn();
                    let len_t = Tensor::from_array((vec![1usize], vec![seq_len as i64]))
                        .map_err(|e| format!("piper length: {e}"))?
                        .into_dyn();
                    let scales_t = Tensor::from_array((
                        vec![3usize],
                        vec![NOISE_SCALE, length_scale, NOISE_W],
                    ))
                    .map_err(|e| format!("piper scales: {e}"))?
                    .into_dyn();
                    let inputs: Vec<(
                        std::borrow::Cow<'static, str>,
                        ort::session::SessionInputValue<'static>,
                    )> = vec![
                        ("input".into(), input_t.into()),
                        ("input_lengths".into(), len_t.into()),
                        ("scales".into(), scales_t.into()),
                    ];
                    let outputs = sess
                        .run(inputs)
                        .map_err(|e| format!("piper run: {e}"))?;
                    let first_val = outputs.iter().next().map(|(_, v)| v);
                    let value = outputs
                        .get("output")
                        .or(first_val.as_deref())
                        .ok_or_else(|| "piper: missing output tensor".to_owned())?;
                    let (_, data) = value
                        .try_extract_tensor::<f32>()
                        .map_err(|e| format!("piper output: {e}"))?;
                    Ok(data.to_vec())
                })
                .map_err(Halt::from)?;
            if !out.is_empty() {
                out.extend_from_slice(&gap);
            }
            out.extend_from_slice(&pcm);
            progress((idx + 1) as f32 / chunks.len() as f32);
        }
        // Normalize gently if peak exceeds 0.98.
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        if peak > 0.98 {
            let g = 0.95 / peak;
            for s in &mut out {
                *s *= g;
            }
        }
        Ok(out)
    }
}

fn split_sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        cur.push(ch);
        if matches!(ch, '.' | '!' | '?' | '।' | '\n') && cur.trim().len() >= 2 {
            let s = cur.trim().to_owned();
            if !s.is_empty() {
                out.push(s);
            }
            cur.clear();
        }
    }
    let tail = cur.trim();
    if !tail.is_empty() {
        out.push(tail.to_owned());
    }
    out
}

/// Converts Telugu (and inline digits / Latin / punctuation) into IPA symbols
/// matching the exact `espeak` `phoneme_id_map` of `te_IN-*-medium.onnx.json`.
pub fn phonemize_telugu(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() * 2);
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        // Telugu digits 0..=9 and ASCII digits
        if let Some(word) = digit_word(ch) {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&phonemize_telugu(word));
            out.push(' ');
            i += 1;
            continue;
        }
        if let Some(vowel) = independent_vowel(ch) {
            out.push_str(vowel);
            i += 1;
            continue;
        }
        if let Some(cons) = consonant_ipa(ch) {
            out.push_str(cons);
            let next = chars.get(i + 1).copied();
            match next {
                // Virama / halant suppresses inherent vowel (forming conjuncts/geminates).
                Some('\u{0C4D}') => {
                    i += 2;
                    continue;
                }
                // Explicit vowel sign (matra) replaces inherent 'a'.
                Some(m) => {
                    if let Some(matra) = vowel_matra(m) {
                        out.push_str(matra);
                        i += 2;
                        continue;
                    }
                    out.push('a');
                    i += 1;
                    continue;
                }
                // Inherent Telugu short 'a'.
                None => {
                    out.push('a');
                    i += 1;
                    continue;
                }
            }
        }
        match ch {
            // Anusvara (ం): homorganic nasal assimilation before following consonant.
            '\u{0C02}' => {
                let nasal = chars
                    .get(i + 1)
                    .copied()
                    .map(anusvara_nasal)
                    .unwrap_or('m');
                out.push(nasal);
            }
            // Visarga (ః)
            '\u{0C03}' => out.push('h'),
            // Candrabindu (ఁ)
            '\u{0C01}' => out.push('\u{0303}'),
            // Stray matra / virama
            m if vowel_matra(m).is_some() => {
                if let Some(matra) = vowel_matra(m) {
                    out.push_str(matra);
                }
            }
            '\u{0C4D}' | '\u{0C3D}' => {}
            // Punctuation & whitespace preserved for natural prosody.
            ' ' | '\t' | '\n' | '\r' => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            '.' | ',' | '!' | '?' | ';' | ':' | '-' | '\'' | '(' | ')' => out.push(ch),
            // Simple Latin fallback for mixed Telugu-English text (code-switching).
            c if c.is_ascii_alphabetic() => {
                for mapped in latin_fallback(c.to_ascii_lowercase()).chars() {
                    out.push(mapped);
                }
            }
            _ => {}
        }
        i += 1;
    }
    out.trim().to_owned()
}

fn digit_word(ch: char) -> Option<&'static str> {
    match ch {
        '0' | '\u{0C66}' => Some("సున్నా"),
        '1' | '\u{0C67}' => Some("ఒకటి"),
        '2' | '\u{0C68}' => Some("రెండు"),
        '3' | '\u{0C69}' => Some("మూడు"),
        '4' | '\u{0C6A}' => Some("నాలుగు"),
        '5' | '\u{0C6B}' => Some("ఐదు"),
        '6' | '\u{0C6C}' => Some("ఆరు"),
        '7' | '\u{0C6D}' => Some("ఏడు"),
        '8' | '\u{0C6E}' => Some("ఎనిమిది"),
        '9' | '\u{0C6F}' => Some("తొమ్మిది"),
        _ => None,
    }
}

fn independent_vowel(ch: char) -> Option<&'static str> {
    match ch {
        '\u{0C05}' => Some("a"),     // అ
        '\u{0C06}' => Some("aː"),    // ఆ
        '\u{0C07}' => Some("i"),     // ఇ
        '\u{0C08}' => Some("iː"),    // ఈ
        '\u{0C09}' => Some("u"),     // ఉ
        '\u{0C0A}' => Some("uː"),    // ఊ
        '\u{0C0B}' => Some("ru"),    // ఋ
        '\u{0C60}' => Some("ruː"),   // ౠ
        '\u{0C0C}' => Some("lu"),    // ఌ
        '\u{0C0E}' => Some("e"),     // ఎ
        '\u{0C0F}' => Some("eː"),    // ఏ
        '\u{0C10}' => Some("ai"),    // ఐ
        '\u{0C12}' => Some("o"),     // ఒ
        '\u{0C13}' => Some("oː"),    // ఓ
        '\u{0C14}' => Some("au"),    // ఔ
        _ => None,
    }
}

fn vowel_matra(ch: char) -> Option<&'static str> {
    match ch {
        '\u{0C3E}' => Some("aː"),    // ా
        '\u{0C3F}' => Some("i"),     // ి
        '\u{0C40}' => Some("iː"),    // ీ
        '\u{0C41}' => Some("u"),     // ు
        '\u{0C42}' => Some("uː"),    // ూ
        '\u{0C43}' => Some("ru"),    // ృ
        '\u{0C44}' => Some("ruː"),   // ౄ
        '\u{0C46}' => Some("e"),     // ె
        '\u{0C47}' => Some("eː"),    // ే
        '\u{0C48}' => Some("ai"),    // ై
        '\u{0C4A}' => Some("o"),     // ొ
        '\u{0C4B}' => Some("oː"),    // ో
        '\u{0C4C}' => Some("au"),    // ౌ
        _ => None,
    }
}

fn consonant_ipa(ch: char) -> Option<&'static str> {
    match ch {
        // Velar
        '\u{0C15}' => Some("k"),     // క
        '\u{0C16}' => Some("kʰ"),    // ఖ
        '\u{0C17}' => Some("ɡ"),     // గ
        '\u{0C18}' => Some("ɡʰ"),    // ఘ
        '\u{0C19}' => Some("ŋ"),     // ఙ
        // Palatal
        '\u{0C1A}' => Some("tʃ"),    // చ
        '\u{0C1B}' => Some("tʃʰ"),   // ఛ
        '\u{0C1C}' => Some("dʒ"),    // జ
        '\u{0C1D}' => Some("dʒʰ"),   // ఝ
        '\u{0C1E}' => Some("ɲ"),     // ఞ
        // Retroflex
        '\u{0C1F}' => Some("ʈ"),     // ట
        '\u{0C20}' => Some("ʈʰ"),    // ఠ
        '\u{0C21}' => Some("ɖ"),     // డ
        '\u{0C22}' => Some("ɖʰ"),    // ఢ
        '\u{0C23}' => Some("ɳ"),     // ణ
        // Dental
        '\u{0C24}' => Some("t̪"),     // త
        '\u{0C25}' => Some("t̪ʰ"),    // థ
        '\u{0C26}' => Some("d̪"),     // ద
        '\u{0C27}' => Some("d̪ʰ"),    // ధ
        '\u{0C28}' => Some("n"),     // న
        // Labial
        '\u{0C2A}' => Some("p"),     // ప
        '\u{0C2B}' => Some("pʰ"),    // ఫ
        '\u{0C2C}' => Some("b"),     // బ
        '\u{0C2D}' => Some("bʰ"),    // భ
        '\u{0C2E}' => Some("m"),     // మ
        // Approximants / liquids / fricatives
        '\u{0C2F}' => Some("j"),     // య
        '\u{0C30}' => Some("ɾ"),     // ర
        '\u{0C31}' => Some("r"),     // ఱ
        '\u{0C32}' => Some("l"),     // ల
        '\u{0C33}' => Some("ɭ"),     // ళ
        '\u{0C35}' => Some("ʋ"),     // వ
        '\u{0C36}' => Some("ʃ"),     // శ
        '\u{0C37}' => Some("ʂ"),     // ష
        '\u{0C38}' => Some("s"),     // స
        '\u{0C39}' => Some("h"),     // హ
        _ => None,
    }
}

fn anusvara_nasal(next: char) -> char {
    match next {
        '\u{0C15}'..='\u{0C19}' => 'ŋ',
        '\u{0C1A}'..='\u{0C1E}' => 'ɲ',
        '\u{0C1F}'..='\u{0C23}' => 'ɳ',
        '\u{0C24}'..='\u{0C28}' | '\u{0C38}' | '\u{0C36}' | '\u{0C37}' => 'n',
        _ => 'm',
    }
}

fn latin_fallback(c: char) -> &'static str {
    match c {
        'a' => "a",
        'b' => "b",
        'c' => "k",
        'd' => "d",
        'e' => "e",
        'f' => "f",
        'g' => "ɡ",
        'h' => "h",
        'i' => "i",
        'j' => "dʒ",
        'k' => "k",
        'l' => "l",
        'm' => "m",
        'n' => "n",
        'o' => "o",
        'p' => "p",
        'q' => "k",
        'r' => "ɾ",
        's' => "s",
        't' => "t",
        'u' => "u",
        'v' => "ʋ",
        'w' => "w",
        'x' => "ks",
        'y' => "j",
        'z' => "z",
        _ => "",
    }
}

/// Exact `phoneme_id_map` from `te_IN-padmavathi-medium.onnx.json` and
/// `te_IN-venkatesh-medium.onnx.json` (identical across both voices).
pub fn phoneme_id(ch: char) -> Option<i64> {
    Some(match ch {
        '_' => 0,
        '^' => 1,
        '$' => 2,
        ' ' => 3,
        '!' => 4,
        '\'' => 5,
        '(' => 6,
        ')' => 7,
        ',' => 8,
        '-' => 9,
        '.' => 10,
        ':' => 11,
        ';' => 12,
        '?' => 13,
        'a' => 14,
        'b' => 15,
        'c' => 16,
        'd' => 17,
        'e' => 18,
        'f' => 19,
        'h' => 20,
        'i' => 21,
        'j' => 22,
        'k' => 23,
        'l' => 24,
        'm' => 25,
        'n' => 26,
        'o' => 27,
        'p' => 28,
        'q' => 29,
        'r' => 30,
        's' => 31,
        't' => 32,
        'u' => 33,
        'v' => 34,
        'w' => 35,
        'x' => 36,
        'y' => 37,
        'z' => 38,
        'ŋ' => 44,
        'ɖ' => 56,
        'ɡ' => 66,
        'ɭ' => 77,
        'ɲ' => 82,
        'ɳ' => 83,
        'ɾ' => 92,
        'ʂ' => 95,
        'ʃ' => 96,
        'ʈ' => 98,
        'ʋ' => 101,
        'ʒ' => 108,
        'ː' => 122,
        '\u{0303}' => 141,
        '\u{032A}' => 142,
        'ʰ' => 145,
        _ => return None,
    })
}

/// Encodes an IPA string into Piper VITS input IDs: `[^, _, id, _, ..., $]`.
pub fn encode_ids(ipa: &str) -> Vec<i64> {
    let mut ids = Vec::with_capacity(ipa.len() * 2 + 3);
    ids.push(BOS_ID);
    ids.push(PAD_ID);
    for ch in ipa.chars() {
        if let Some(id) = phoneme_id(ch) {
            ids.push(id);
            ids.push(PAD_ID);
        }
    }
    ids.push(EOS_ID);
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phonemizes_telugu_greeting_and_encodes_valid_ids() {
        let ipa = phonemize_telugu("నమస్కారం తెలుగు!");
        assert!(ipa.contains("namaskaːɾam"), "got {ipa:?}");
        assert!(ipa.contains("t̪eluɡu"), "got {ipa:?}");
        let ids = encode_ids(&ipa);
        assert_eq!(ids.first(), Some(&BOS_ID));
        assert_eq!(ids.last(), Some(&EOS_ID));
        assert!(ids.len() > 20);
        // Every emitted character mapped cleanly (zero dropped Telugu letters).
        for ch in ipa.chars() {
            assert!(phoneme_id(ch).is_some(), "unmapped char {ch:?} (U+{:04X})", ch as u32);
        }
    }

    #[test]
    fn phonemizes_digits_and_anusvara_assimilation() {
        let ipa = phonemize_telugu("అంకె 2");
        assert!(ipa.contains("aŋke"), "expected velar assimilation, got {ipa:?}");
        assert!(ipa.contains("ɾeɳɖu"), "expected Telugu word for 2, got {ipa:?}");
    }
}

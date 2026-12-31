use std::env;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use tinyasr::{Files, Models, Transcription, Word};

const HF_REVISION: &str = "444b8ff30da9237f4b0e9532bf483d158dde40cb";
const FA_MODEL_SHA256: &str = "88dce8f9af55e337f325834222808017fe5764a35e5a8ac52375b4779808e71f";
const VAD_MODEL_SHA256: &str = "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13";

#[derive(Debug)]
pub struct SpeechResult {
    pub language: String,
    pub text: String,
    pub words: Vec<Word>,
}

fn data_root() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("MILI_DATA_HOME").or_else(|| env::var_os("NEXUS_DATA_HOME")) {
        return Ok(PathBuf::from(path));
    }
    if let Some(path) = env::var_os("XDG_DATA_HOME") {
        return Ok(PathBuf::from(path).join("nexus"));
    }
    let home = env::var_os("HOME").ok_or("HOME is not set")?;
    Ok(PathBuf::from(home).join(".local/share/nexus"))
}

fn model_dir() -> Result<PathBuf, String> {
    Ok(data_root()?.join("models/tinyasr"))
}

fn model_paths() -> Result<(PathBuf, PathBuf), String> {
    let dir = model_dir()?;
    Ok((dir.join("fa.tzf"), dir.join("silero_vad.onnx")))
}

fn ensure_private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| e.to_string())?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())
}

fn sha256(path: &Path) -> Result<String, String> {
    let output = Command::new("sha256sum")
        .arg(path)
        .output()
        .map_err(|e| format!("Could not run sha256sum: {e}"))?;
    if !output.status.success() {
        return Err("sha256sum failed".into());
    }
    let line = String::from_utf8_lossy(&output.stdout);
    Ok(line
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string())
}

fn download_and_extract(name: &str, expected_sha: &str, destination: &Path) -> Result<(), String> {
    let dir = destination.parent().ok_or("Invalid model destination")?;
    let compressed = dir.join(format!(".{name}.download.gz"));
    let extracted = dir.join(format!(".{name}.extracting"));
    let url = format!(
        "https://huggingface.co/TelegramMessenger/TinyASR/resolve/{HF_REVISION}/models/{name}.gz?download=true"
    );

    let status = Command::new("curl")
        .args([
            "--fail",
            "--location",
            "--retry",
            "2",
            "--connect-timeout",
            "20",
            "--output",
        ])
        .arg(&compressed)
        .arg(&url)
        .status()
        .map_err(|e| format!("Could not run curl: {e}"))?;
    if !status.success() {
        let _ = fs::remove_file(&compressed);
        return Err(format!("Download failed for {name}"));
    }

    let actual_sha = sha256(&compressed)?;
    if actual_sha != expected_sha {
        let _ = fs::remove_file(&compressed);
        return Err(format!(
            "SHA-256 mismatch for {name}; refusing to install the model"
        ));
    }

    let output = File::create(&extracted).map_err(|e| e.to_string())?;
    let status = Command::new("gzip")
        .args(["-dc"])
        .arg(&compressed)
        .stdout(Stdio::from(output))
        .status()
        .map_err(|e| format!("Could not run gzip: {e}"))?;
    let _ = fs::remove_file(&compressed);
    if !status.success() {
        let _ = fs::remove_file(&extracted);
        return Err(format!("Could not decompress {name}"));
    }

    fs::set_permissions(&extracted, fs::Permissions::from_mode(0o600))
        .map_err(|e| e.to_string())?;
    fs::rename(&extracted, destination).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn install(pack: &str) -> Result<Value, String> {
    if !matches!(pack, "fa") {
        return Err("Supported model pack: fa. English and additional packs can be installed in a later release.".into());
    }
    let dir = model_dir()?;
    ensure_private_dir(&dir)?;
    let (asr, vad) = model_paths()?;

    if !asr.is_file() {
        download_and_extract("fa.tzf", FA_MODEL_SHA256, &asr)?;
    }
    if !vad.is_file() {
        download_and_extract("silero_vad.onnx", VAD_MODEL_SHA256, &vad)?;
    }

    Ok(json!({
        "installed": true,
        "pack": pack,
        "language": "fa",
        "model": asr,
        "vad": vad,
        "source": "TelegramMessenger/TinyASR",
        "revision": HF_REVISION
    }))
}

pub fn status() -> Result<Value, String> {
    let (asr, vad) = model_paths()?;
    Ok(json!({
        "installed": asr.is_file() && vad.is_file(),
        "language": "fa",
        "model": asr,
        "model_exists": asr.is_file(),
        "vad": vad,
        "vad_exists": vad.is_file(),
        "storage": "local"
    }))
}

struct Engine {
    models: Models,
    language: String,
}

impl Engine {
    fn load(language: &str) -> Result<Self, String> {
        if !matches!(language, "fa") {
            return Err("The installed MILI TinyASR pack currently supports Persian (fa).".into());
        }
        let (asr_path, vad_path) = model_paths()?;
        if !asr_path.is_file() || !vad_path.is_file() {
            return Err("TinyASR models are missing. Run: mx speech install --pack fa".into());
        }

        let asr = fs::read(&asr_path)
            .map_err(|e| format!("Could not read {}: {e}", asr_path.display()))?;
        let vad = fs::read(&vad_path)
            .map_err(|e| format!("Could not read {}: {e}", vad_path.display()))?;
        let mut models = Models::load(Files {
            asr: &asr,
            vad: &vad,
        })
        .map_err(|e| format!("TinyASR could not load its models: {e}"))?;
        models.set_threads(4);
        Ok(Self {
            models,
            language: language.to_string(),
        })
    }

    fn transcriber(&self) -> Result<Transcription<'_>, String> {
        Transcription::new(&self.models, &self.language, 4)
    }

    fn finish(&self, mut transcriber: Transcription<'_>) -> SpeechResult {
        transcriber.finish();
        let mut words = Vec::new();
        for piece in transcriber {
            words.extend(piece);
        }
        let text = format_words(&words);
        SpeechResult {
            language: self.language.clone(),
            text,
            words,
        }
    }
}

fn format_words(words: &[Word]) -> String {
    let mut text = String::new();
    for word in words {
        if !text.is_empty() && !word.join && !word.text.starts_with('\n') {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
    text.trim().to_string()
}

fn feed_f32<R: Read>(reader: &mut R, transcriber: &mut Transcription<'_>) -> Result<(), String> {
    let mut buffer = [0u8; 64 * 1024];
    let mut pending = Vec::<u8>::new();
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|e| format!("Could not read decoded audio: {e}"))?;
        if read == 0 {
            break;
        }
        pending.extend_from_slice(&buffer[..read]);
        let complete = pending.len() / 4 * 4;
        if complete == 0 {
            continue;
        }
        let samples = pending[..complete]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|sample| f32::from_le_bytes(*sample))
            .collect::<Vec<_>>();
        transcriber.push(&samples);
        pending.drain(..complete);
    }
    if !pending.is_empty() {
        return Err("Audio decoder returned an incomplete float sample".into());
    }
    Ok(())
}

fn feed_s16<R: Read>(reader: &mut R, transcriber: &mut Transcription<'_>) -> Result<(), String> {
    let mut buffer = [0u8; 64 * 1024];
    let mut pending = Vec::<u8>::new();
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|e| format!("Could not read microphone audio: {e}"))?;
        if read == 0 {
            break;
        }
        pending.extend_from_slice(&buffer[..read]);
        let complete = pending.len() / 2 * 2;
        if complete == 0 {
            continue;
        }
        let samples = pending[..complete]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|sample| i16::from_le_bytes(*sample) as f32 / 32768.0)
            .collect::<Vec<_>>();
        transcriber.push(&samples);
        pending.drain(..complete);
    }
    if !pending.is_empty() {
        return Err("Microphone returned an incomplete PCM sample".into());
    }
    Ok(())
}

pub fn transcribe_file(path: &Path, language: &str) -> Result<SpeechResult, String> {
    if !path.is_file() {
        return Err(format!("Audio file does not exist: {}", path.display()));
    }
    let engine = Engine::load(language)?;
    let mut transcriber = engine.transcriber()?;
    let mut child = Command::new("ffmpeg")
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args([
            "-f",
            "f32le",
            "-acodec",
            "pcm_f32le",
            "-ac",
            "1",
            "-ar",
            "16000",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("Could not start ffmpeg: {e}. Install ffmpeg first."))?;
    let mut stdout = child.stdout.take().ok_or("Could not open ffmpeg output")?;
    let feed_result = feed_f32(&mut stdout, &mut transcriber);
    drop(stdout);
    let status = child.wait().map_err(|e| e.to_string())?;
    feed_result?;
    if !status.success() {
        return Err("ffmpeg could not decode the input audio".into());
    }
    Ok(engine.finish(transcriber))
}

pub fn listen(duration_seconds: u32, language: &str) -> Result<SpeechResult, String> {
    if !(1..=120).contains(&duration_seconds) {
        return Err("Recording duration must be between 1 and 120 seconds.".into());
    }
    let engine = Engine::load(language)?;
    let mut transcriber = engine.transcriber()?;
    eprintln!("Recording for {duration_seconds} seconds · 16 kHz mono. Speak now...");
    let mut child = Command::new("arecord")
        .args([
            "-q", "-D", "default", "-f", "S16_LE", "-r", "16000", "-c", "1", "-d",
        ])
        .arg(duration_seconds.to_string())
        .args(["-t", "raw"])
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("Could not start arecord: {e}. Install alsa-utils first."))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or("Could not open microphone stream")?;
    let feed_result = feed_s16(&mut stdout, &mut transcriber);
    drop(stdout);
    let status = child.wait().map_err(|e| e.to_string())?;
    feed_result?;
    if !status.success() {
        return Err(
            "Microphone recording failed. Check the default ALSA input device and permissions."
                .into(),
        );
    }
    Ok(engine.finish(transcriber))
}

pub fn result_json(result: &SpeechResult) -> Value {
    json!({
        "language": result.language,
        "text": result.text,
        "words": result.words.iter().map(|word| json!({
            "text": word.text,
            "start": word.start,
            "end": word.end,
            "join": word.join
        })).collect::<Vec<_>>()
    })
}

#[cfg(test)]
mod tests {
    use super::format_words;
    use tinyasr::Word;

    #[test]
    fn joins_persian_words_with_spaces() {
        let words = vec![
            Word {
                text: "سلام".into(),
                start: 0.0,
                end: 0.3,
                join: false,
            },
            Word {
                text: "دنیا".into(),
                start: 0.4,
                end: 0.8,
                join: false,
            },
        ];
        assert_eq!(format_words(&words), "سلام دنیا");
    }

    #[test]
    fn respects_language_specific_join_markers() {
        let words = vec![
            Word {
                text: "سلام".into(),
                start: 0.0,
                end: 0.3,
                join: false,
            },
            Word {
                text: "دنیا".into(),
                start: 0.4,
                end: 0.8,
                join: true,
            },
        ];
        assert_eq!(format_words(&words), "سلامدنیا");
    }
}

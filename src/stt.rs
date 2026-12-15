//! Cross-platform Offline & Live Streaming Speech-to-Text (STT) engine for My Only Notes.
//!
//! Architecture (zero native C/C++ build dependencies so Linux/Windows/macOS CI always succeeds):
//! 1. **Live Streaming Mode**: Captures 16 kHz mono 16-bit PCM directly from the microphone
//!    (`pw-record` / `arecord` / `ffmpeg`) and pipes it into a persistent `faster-whisper` worker
//!    that keeps the model resident in RAM, detects speech pauses (adaptive energy VAD), and
//!    streams transcribed text live into the active note as you speak.
//! 2. **Audio File Mode**: Decodes `.wav`/`.mp3`/`.m4a`/`.ogg`/`.flac` to 16 kHz mono `float32`
//!    PCM (`wave` / `ffmpeg`) and passes a NumPy `float32` array directly to `faster-whisper`,
//!    completely avoiding the `PyAV` `av.open(metadata_errors=...)` incompatibility in newer `av`.
//! 3. **Guided 1-Click Installer**: Installs `faster-whisper` into an isolated user venv
//!    (`~/.local/share/catatan-notebook/stt/venv`).

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SttLanguage {
    Auto,
    Indonesian,
    English,
}

impl SttLanguage {
    pub fn code(self) -> &'static str {
        match self {
            SttLanguage::Auto => "auto",
            SttLanguage::Indonesian => "id",
            SttLanguage::English => "en",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SttLanguage::Auto => "Auto",
            SttLanguage::Indonesian => "Indonesia",
            SttLanguage::English => "English",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhisperModel {
    Tiny,
    Base,
    Small,
}

impl WhisperModel {
    pub fn name(self) -> &'static str {
        match self {
            WhisperModel::Tiny => "tiny",
            WhisperModel::Base => "base",
            WhisperModel::Small => "small",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            WhisperModel::Tiny => "Tiny (Paling cepat)",
            WhisperModel::Base => "Base (Seimbang)",
            WhisperModel::Small => "Small (Paling akurat)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SttBackend {
    WhisperCpp { binary: PathBuf, model_path: PathBuf },
    FasterWhisper { python: PathBuf },
    OpenAiWhisperCli { binary: PathBuf },
    None,
}

impl SttBackend {
    pub fn display_name(&self) -> String {
        match self {
            SttBackend::WhisperCpp { .. } => "whisper.cpp (Offline Native)".into(),
            SttBackend::FasterWhisper { .. } => "Faster-Whisper (Offline Live AI)".into(),
            SttBackend::OpenAiWhisperCli { .. } => "OpenAI Whisper CLI (Offline)".into(),
            SttBackend::None => "Belum terpasang".into(),
        }
    }

    pub fn is_available(&self) -> bool {
        !matches!(self, SttBackend::None)
    }
}

/// Live streaming events emitted from the background STT thread to the UI.
#[derive(Debug, Clone)]
pub enum LiveSttEvent {
    /// Model finished loading into RAM; microphone is now actively streaming live.
    Ready,
    /// A newly spoken phrase ready to be inserted directly into the editor.
    Transcript(String),
    /// Non-fatal or fatal error message.
    Error(String),
    /// Session exited cleanly.
    Stopped,
}

/// Handle to an active live streaming Speech-to-Text session.
pub struct LiveSttHandle {
    pub page_id: String,
    pub started_at: Instant,
    pub ready: bool,
    stop_flag: Arc<AtomicBool>,
    recorder_pid: Arc<Mutex<Option<u32>>>,
}

impl LiveSttHandle {
    pub fn elapsed_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    /// Signals the live microphone recorder to stop so the worker flushes any final spoken words
    /// and exits cleanly.
    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.recorder_pid.lock() {
            if let Some(pid) = guard.take() {
                terminate_pid(pid);
            }
        }
    }
}

impl Drop for LiveSttHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn terminate_pid(pid: u32) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-INT", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// Directory for STT isolated virtual environment & Whisper GGML models.
pub fn stt_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("catatan-notebook")
        .join("stt")
}

fn stt_venv_python() -> PathBuf {
    let venv = stt_data_dir().join("venv");
    #[cfg(target_os = "windows")]
    {
        venv.join("Scripts").join("python.exe")
    }
    #[cfg(not(target_os = "windows"))]
    {
        venv.join("bin").join("python3")
    }
}

/// Detects the best available open-source offline Whisper engine on this system.
pub fn detect_backend(preferred_model: WhisperModel) -> SttBackend {
    // 1. Prefer isolated/system `faster-whisper` (supports true persistent RAM live streaming!)
    let venv_py = stt_venv_python();
    if venv_py.is_file() && python_has_module(&venv_py, "faster_whisper") {
        return SttBackend::FasterWhisper { python: venv_py };
    }
    for py_name in ["python3", "python"] {
        if let Some(py) = find_in_path(py_name) {
            if python_has_module(&py, "faster_whisper") {
                return SttBackend::FasterWhisper { python: py };
            }
        }
    }

    // 2. Check whisper.cpp (`whisper-cli` / `whisper-cpp`) + local GGML model
    let model_dir = stt_data_dir().join("models");
    let model_candidates = [
        model_dir.join(format!("ggml-{}.bin", preferred_model.name())),
        model_dir.join("ggml-base.bin"),
        model_dir.join("ggml-small.bin"),
        model_dir.join("ggml-tiny.bin"),
    ];
    for bin_name in ["whisper-cli", "whisper-cpp", "main"] {
        if let Some(bin) = find_in_path(bin_name) {
            if let Some(mp) = model_candidates.iter().find(|p| p.is_file()) {
                return SttBackend::WhisperCpp {
                    binary: bin,
                    model_path: mp.clone(),
                };
            }
        }
    }

    // 3. Check `whisper` CLI
    if let Some(bin) = find_in_path("whisper") {
        return SttBackend::OpenAiWhisperCli { binary: bin };
    }

    SttBackend::None
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(target_os = "windows")]
        {
            let exe = dir.join(format!("{name}.exe"));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

fn python_has_module(python: &Path, module: &str) -> bool {
    let mut cmd = Command::new(python);
    cmd.args(["-c", &format!("import {module}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

/// Spawns a cross-platform raw 16 kHz mono signed 16-bit PCM microphone stream on stdout.
fn spawn_raw_pcm_recorder() -> Result<Child, String> {
    #[cfg(target_os = "linux")]
    {
        if find_in_path("pw-record").is_some() {
            return Command::new("pw-record")
                .args(["--raw", "--format=s16", "--rate=16000", "--channels=1", "-"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Gagal memulai pw-record: {e}"));
        }
        if find_in_path("arecord").is_some() {
            return Command::new("arecord")
                .args(["-q", "-f", "S16_LE", "-r", "16000", "-c", "1", "-t", "raw", "-"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Gagal memulai arecord: {e}"));
        }
        if find_in_path("ffmpeg").is_some() {
            return Command::new("ffmpeg")
                .args([
                    "-v", "error", "-f", "pulse", "-i", "default", "-ar", "16000", "-ac", "1",
                    "-f", "s16le", "-acodec", "pcm_s16le", "pipe:1",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Gagal memulai ffmpeg: {e}"));
        }
        Err("Perekam audio Linux (pw-record / arecord / ffmpeg) tidak ditemukan.".into())
    }

    #[cfg(target_os = "macos")]
    {
        if find_in_path("ffmpeg").is_some() {
            return Command::new("ffmpeg")
                .args([
                    "-v", "error", "-f", "avfoundation", "-i", ":0", "-ar", "16000", "-ac", "1",
                    "-f", "s16le", "-acodec", "pcm_s16le", "pipe:1",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Gagal memulai ffmpeg di macOS: {e}"));
        }
        if find_in_path("rec").is_some() {
            return Command::new("rec")
                .args(["-q", "-r", "16000", "-c", "1", "-b", "16", "-e", "signed-integer", "-t", "raw", "-"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Gagal memulai SoX rec: {e}"));
        }
        Err("Perekam audio macOS membutuhkan ffmpeg atau sox (`brew install ffmpeg`).".into())
    }

    #[cfg(target_os = "windows")]
    {
        if find_in_path("ffmpeg").is_some() {
            return Command::new("ffmpeg")
                .args([
                    "-v", "error", "-f", "dshow", "-i", "audio=default", "-ar", "16000", "-ac",
                    "1", "-f", "s16le", "-acodec", "pcm_s16le", "pipe:1",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Gagal memulai ffmpeg di Windows: {e}"));
        }
        Err("Perekam audio Windows membutuhkan ffmpeg di PATH (atau pakai Transkrip File Audio).".into())
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        Err("Platform ini belum mendukung perekaman mikrofon langsung.".into())
    }
}

/// Persistent Python streaming worker that keeps `WhisperModel` loaded in memory, reads raw
/// 16 kHz mono s16le PCM from stdin, detects speech + natural pauses, and emits `TEXT:...`
/// lines live — passing `float32` NumPy arrays directly so `PyAV` is never called!
const LIVE_FASTER_WHISPER_SCRIPT: &str = r#"
import sys, numpy as np
from faster_whisper import WhisperModel

model_name = sys.argv[1]
lang_code = sys.argv[2]

model = WhisperModel(model_name, device="cpu", compute_type="int8")
print("READY", flush=True)

RATE = 16000
FRAME_SAMPLES = 1600           # 100 ms per frame
FRAME_BYTES = FRAME_SAMPLES * 2
SILENCE_FLUSH_FRAMES = 7       # ~0.7 s pause triggers immediate live transcription
MAX_SPEECH_FRAMES = 45         # ~4.5 s max continuous chunk before streaming flush
MIN_SPEECH_FRAMES = 4          # ignore clicks < 0.4 s
PRE_ROLL_FRAMES = 3            # keep 0.3 s lead-in so first syllable isn't clipped

pre_roll = []
speech_buf = []
in_speech = False
silent_frames = 0
noise_floor = 0.008

def flush_chunk(frames):
    if len(frames) < MIN_SPEECH_FRAMES:
        return
    audio = np.concatenate(frames)
    kwargs = {"beam_size": 1, "vad_filter": False, "condition_on_previous_text": False}
    if lang_code != "auto":
        kwargs["language"] = lang_code
    segments, _ = model.transcribe(audio, **kwargs)
    text = " ".join(seg.text.strip() for seg in segments if seg.text.strip()).strip()
    if text:
        print(f"TEXT:{text}", flush=True)

stdin = sys.stdin.buffer
while True:
    raw = stdin.read(FRAME_BYTES)
    if not raw or len(raw) < FRAME_BYTES:
        break
    samples = np.frombuffer(raw, dtype=np.int16).astype(np.float32) / 32768.0
    rms = float(np.sqrt(np.mean(samples * samples)))
    threshold = max(0.014, min(0.06, noise_floor * 2.4))

    if rms >= threshold:
        if not in_speech:
            in_speech = True
            speech_buf = list(pre_roll)
            pre_roll.clear()
        speech_buf.append(samples)
        silent_frames = 0
        if len(speech_buf) >= MAX_SPEECH_FRAMES:
            flush_chunk(speech_buf)
            speech_buf = []
            in_speech = False
    else:
        if not in_speech:
            noise_floor = noise_floor * 0.92 + rms * 0.08
            pre_roll.append(samples)
            if len(pre_roll) > PRE_ROLL_FRAMES:
                pre_roll.pop(0)
        else:
            speech_buf.append(samples)
            silent_frames += 1
            if silent_frames >= SILENCE_FLUSH_FRAMES:
                flush_chunk(speech_buf)
                speech_buf = []
                in_speech = False
                silent_frames = 0

if speech_buf:
    flush_chunk(speech_buf)
"#;

/// Starts a real-time Live Streaming Speech-to-Text session that emits transcribed phrases
/// directly into the editor as you speak.
pub fn start_live_streaming(
    page_id: String,
    lang: SttLanguage,
    model: WhisperModel,
    ctx: eframe::egui::Context,
) -> Result<(LiveSttHandle, Receiver<LiveSttEvent>), String> {
    let backend = detect_backend(model);
    let python = match backend {
        SttBackend::FasterWhisper { python } => python,
        SttBackend::None => {
            return Err(
                "Mesin Speech-to-Text (Whisper) belum terpasang. Klik 'Pasang Mesin Whisper Offline' terlebih dahulu."
                    .into(),
            );
        }
        SttBackend::WhisperCpp { .. } | SttBackend::OpenAiWhisperCli { .. } => {
            return Err(
                "Mode dikte live real-time membutuhkan Faster-Whisper. Klik 'Pasang Mesin Whisper Offline' di panel Suara."
                    .into(),
            );
        }
    };

    // Verify microphone recorder can start cleanly before spawning background thread.
    let mut recorder = spawn_raw_pcm_recorder()?;
    let rec_pid = recorder.id();
    let rec_stdout = recorder
        .stdout
        .take()
        .ok_or("Gagal membuka aliran audio mikrofon.")?;

    let mut worker = Command::new(&python)
        .args(["-u", "-c", LIVE_FASTER_WHISPER_SCRIPT, model.name(), lang.code()])
        .stdin(Stdio::from(rec_stdout))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            let _ = recorder.kill();
            let _ = recorder.wait();
            format!("Gagal menjalankan worker dikte live: {e}")
        })?;

    let worker_stdout = worker
        .stdout
        .take()
        .ok_or("Gagal membaca keluaran worker STT.")?;

    let stop_flag = Arc::new(AtomicBool::new(false));
    let recorder_pid = Arc::new(Mutex::new(Some(rec_pid)));
    let (tx, rx) = mpsc::channel();

    let stop_bg = stop_flag.clone();
    let rec_pid_bg = recorder_pid.clone();
    std::thread::spawn(move || {
        let reader = BufReader::new(worker_stdout);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed == "READY" {
                let _ = tx.send(LiveSttEvent::Ready);
                ctx.request_repaint();
            } else if let Some(raw_text) = trimmed.strip_prefix("TEXT:") {
                let cleaned = clean_transcript(raw_text);
                if !cleaned.is_empty() {
                    let _ = tx.send(LiveSttEvent::Transcript(cleaned));
                    ctx.request_repaint();
                }
            }
        }

        // Clean up child processes
        if let Ok(mut g) = rec_pid_bg.lock() {
            *g = None;
        }
        let _ = recorder.kill();
        let _ = recorder.wait();
        let status = worker.wait_with_output();
        if !stop_bg.load(Ordering::SeqCst) {
            if let Ok(out) = status {
                if !out.status.success() {
                    let err = String::from_utf8_lossy(&out.stderr);
                    let tail = err
                        .lines()
                        .rev()
                        .take(2)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !tail.trim().is_empty() {
                        let _ = tx.send(LiveSttEvent::Error(format!(
                            "Dikte live berhenti: {tail}"
                        )));
                    }
                }
            }
        }
        let _ = tx.send(LiveSttEvent::Stopped);
        ctx.request_repaint();
    });

    Ok((
        LiveSttHandle {
            page_id,
            started_at: Instant::now(),
            ready: false,
            stop_flag,
            recorder_pid,
        },
        rx,
    ))
}

/// Installs the open-source `faster-whisper` offline engine into an isolated app virtualenv
/// (`~/.local/share/catatan-notebook/stt/venv`) so the user never touches system packages.
pub fn install_faster_whisper_engine() -> Result<String, String> {
    let base_dir = stt_data_dir();
    let venv_dir = base_dir.join("venv");
    fs::create_dir_all(&base_dir).map_err(|e| format!("Gagal membuat folder STT: {e}"))?;

    let py = find_in_path("python3")
        .or_else(|| find_in_path("python"))
        .ok_or("Python 3 tidak ditemukan di sistem Anda.")?;

    if !stt_venv_python().is_file() {
        let out = Command::new(&py)
            .args(["-m", "venv"])
            .arg(&venv_dir)
            .output()
            .map_err(|e| format!("Gagal membuat virtual environment Python: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("Gagal membuat venv STT: {}", err.trim()));
        }
    }

    let venv_py = stt_venv_python();
    let out = Command::new(&venv_py)
        .args(["-m", "pip", "install", "--upgrade", "faster-whisper"])
        .output()
        .map_err(|e| format!("Gagal memasang faster-whisper: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "Pemasangan faster-whisper gagal: {}",
            err.lines().rev().take(3).collect::<Vec<_>>().join(" | ")
        ));
    }

    Ok("Mesin Whisper Offline (faster-whisper) berhasil terpasang! Siap untuk dikte live suara ke teks.".into())
}

/// Python audio file transcriber that decodes audio into a 16 kHz mono `float32` NumPy array
/// via `wave` (fast path for 16 kHz WAV) or `ffmpeg` (for MP3/M4A/OGG/FLAC/any WAV),
/// completely bypassing `av.open(..., metadata_errors="ignore")` which breaks on newer PyAV!
const FILE_FASTER_WHISPER_SCRIPT: &str = r#"
import shutil, subprocess, sys, wave
import numpy as np
from faster_whisper import WhisperModel

audio_path, model_name, lang_code = sys.argv[1], sys.argv[2], sys.argv[3]

def load_pcm_16k(path):
    # 1. Fast path: native 16 kHz 16-bit mono WAV without external tools or PyAV
    if path.lower().endswith(".wav"):
        try:
            with wave.open(path, "rb") as wf:
                if wf.getnchannels() == 1 and wf.getsampwidth() == 2 and wf.getframerate() == 16000:
                    raw = wf.readframes(wf.getnframes())
                    return np.frombuffer(raw, dtype=np.int16).astype(np.float32) / 32768.0
        except Exception:
            pass
    # 2. Universal path: decode any format (mp3, m4a, ogg, flac, stereo wav) via ffmpeg -> float32 PCM
    if shutil.which("ffmpeg"):
        proc = subprocess.run(
            ["ffmpeg", "-v", "error", "-i", path, "-f", "s16le", "-ac", "1", "-ar", "16000", "pipe:1"],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        if proc.returncode == 0 and proc.stdout:
            return np.frombuffer(proc.stdout, dtype=np.int16).astype(np.float32) / 32768.0
    # 3. Last-resort PyAV fallback WITHOUT deprecated metadata_errors kwarg
    import av
    resampler = av.AudioResampler(format="s16", layout="mono", rate=16000)
    chunks = []
    with av.open(path) as container:
        for frame in container.decode(audio=0):
            for out_f in resampler.resample(frame):
                chunks.append(out_f.to_ndarray().reshape(-1))
    if not chunks:
        return np.zeros(0, dtype=np.float32)
    return np.concatenate(chunks).astype(np.float32) / 32768.0

audio_np = load_pcm_16k(audio_path)
if audio_np.size == 0:
    sys.exit(0)

model = WhisperModel(model_name, device="cpu", compute_type="int8")
kwargs = {"beam_size": 3, "vad_filter": True}
if lang_code != "auto":
    kwargs["language"] = lang_code
segments, _ = model.transcribe(audio_np, **kwargs)
print(" ".join(seg.text.strip() for seg in segments if seg.text.strip()))
"#;

/// Transcribes an audio file (`.wav`, `.mp3`, `.m4a`, `.ogg`, etc.) using the best local Whisper engine.
pub fn transcribe_audio_file(
    audio_path: &Path,
    lang: SttLanguage,
    model: WhisperModel,
) -> Result<String, String> {
    if !audio_path.is_file() {
        return Err("Berkas audio tidak ditemukan.".into());
    }
    let backend = detect_backend(model);
    match backend {
        SttBackend::WhisperCpp { binary, model_path } => {
            let mut cmd = Command::new(binary);
            cmd.arg("-m")
                .arg(model_path)
                .arg("-f")
                .arg(audio_path)
                .arg("--no-timestamps");
            if lang != SttLanguage::Auto {
                cmd.args(["-l", lang.code()]);
            }
            let out = cmd
                .output()
                .map_err(|e| format!("Gagal menjalankan whisper.cpp: {e}"))?;
            if !out.status.success() {
                return Err(format!(
                    "whisper.cpp gagal: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
            let text = clean_transcript(&String::from_utf8_lossy(&out.stdout));
            if text.is_empty() {
                Err("Tidak ada ucapan yang terdeteksi dari rekaman.".into())
            } else {
                Ok(text)
            }
        }
        SttBackend::FasterWhisper { python } => {
            let out = Command::new(python)
                .args([
                    "-c",
                    FILE_FASTER_WHISPER_SCRIPT,
                    &audio_path.to_string_lossy(),
                    model.name(),
                    lang.code(),
                ])
                .output()
                .map_err(|e| format!("Gagal menjalankan faster-whisper: {e}"))?;
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr);
                return Err(format!(
                    "Transkripsi faster-whisper gagal: {}",
                    err.lines().rev().take(2).collect::<Vec<_>>().join(" ")
                ));
            }
            let text = clean_transcript(&String::from_utf8_lossy(&out.stdout));
            if text.is_empty() {
                Err("Tidak ada ucapan yang terdeteksi dari rekaman.".into())
            } else {
                Ok(text)
            }
        }
        SttBackend::OpenAiWhisperCli { binary } => {
            let out_dir =
                std::env::temp_dir().join(format!("catatan-whisper-{}", std::process::id()));
            let _ = fs::create_dir_all(&out_dir);
            let mut cmd = Command::new(binary);
            cmd.arg(audio_path)
                .args(["--model", model.name(), "--output_format", "txt", "--output_dir"])
                .arg(&out_dir);
            if lang != SttLanguage::Auto {
                cmd.args(["--language", lang.code()]);
            }
            let out = cmd
                .output()
                .map_err(|e| format!("Gagal menjalankan whisper CLI: {e}"))?;
            if !out.status.success() {
                let _ = fs::remove_dir_all(&out_dir);
                return Err(format!(
                    "Whisper CLI gagal: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
            let stem = audio_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("audio");
            let txt_file = out_dir.join(format!("{stem}.txt"));
            let raw = fs::read_to_string(&txt_file).unwrap_or_default();
            let _ = fs::remove_dir_all(&out_dir);
            let text = clean_transcript(&raw);
            if text.is_empty() {
                Err("Tidak ada ucapan yang terdeteksi dari rekaman.".into())
            } else {
                Ok(text)
            }
        }
        SttBackend::None => Err(
            "Mesin Speech-to-Text (Whisper) belum terpasang. Klik 'Pasang Mesin Whisper Offline' di panel Suara untuk pemasangan otomatis 1 klik."
                .into(),
        ),
    }
}

/// Normalizes whitespace and strips stray Whisper timestamp/blank markers from transcribed output.
pub fn clean_transcript(raw: &str) -> String {
    let mut parts = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("[BLANK_AUDIO]")
            || trimmed.eq_ignore_ascii_case("(blank audio)")
        {
            continue;
        }
        // Strip leading `[00:00.000 --> 00:02.000]` if any CLI emits timestamps
        let cleaned = if trimmed.starts_with('[') {
            if let Some(end) = trimmed.find(']') {
                trimmed[end + 1..].trim()
            } else {
                trimmed
            }
        } else {
            trimmed
        };
        if !cleaned.is_empty() {
            parts.push(cleaned);
        }
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_transcript_strips_blank_markers_and_timestamps() {
        let raw = "[00:00.000 --> 00:03.200] Halo dunia catatan.\n[BLANK_AUDIO]\n  Ini rapat hari ini.  \n";
        assert_eq!(clean_transcript(raw), "Halo dunia catatan. Ini rapat hari ini.");
    }

    #[test]
    fn language_and_model_codes_match_whisper_cli() {
        assert_eq!(SttLanguage::Auto.code(), "auto");
        assert_eq!(SttLanguage::Indonesian.code(), "id");
        assert_eq!(SttLanguage::English.code(), "en");
        assert_eq!(WhisperModel::Tiny.name(), "tiny");
        assert_eq!(WhisperModel::Base.name(), "base");
        assert_eq!(WhisperModel::Small.name(), "small");
    }
}

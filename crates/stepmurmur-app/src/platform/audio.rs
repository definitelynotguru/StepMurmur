//! Microphone capture as 16 kHz mono s16le and earcon playback over PipeWire / PulseAudio.
//!
//! Capture prefers Rune's native stream and falls back to a `parecord` / `pw-record` subprocess
//! when Rune cannot open a device (missing libpulse/libasound, headless host, unknown source).

use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::process::{run_capture, which};

pub const SAMPLE_RATE_HZ: u32 = 16_000;
pub const CHANNELS: u16 = 1;
pub const CHUNK_MS: u32 = 20;

/// Mono samples in one 20 ms frame.
pub const FRAME_SAMPLES: usize = (SAMPLE_RATE_HZ as usize * CHUNK_MS as usize) / 1_000;
/// Bytes in one 20 ms s16le mono frame: 320 samples * 2 bytes = 640.
pub const PCM_FRAME_BYTES: usize = FRAME_SAMPLES * CHANNELS as usize * 2;

const DEFAULT_DEVICE_LABEL: &str = "System Default Microphone";
const PACTL_TIMEOUT: Duration = Duration::from_secs(2);

/// Receives every emitted 640-byte frame together with its perceptual 0.0..=1.0 level.
pub type ChunkCallback = Arc<dyn Fn(Vec<u8>, f32) + Send + Sync>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panicking callback must not wedge capture for the rest of the session.
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A selectable microphone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputDevice {
    pub id: String,
    pub label: String,
}

/// Lists microphones, the system default first.
///
/// Uses Rune's native PipeWire/PulseAudio source enumeration first (which filters out sink
/// monitors), falling back to `pactl list sources` if Rune finds no sources.
pub fn list_input_devices() -> Vec<InputDevice> {
    let mut devices = vec![InputDevice { id: String::new(), label: DEFAULT_DEVICE_LABEL.to_owned() }];

    for device in rune::list_audio_input_devices() {
        push_device(&mut devices, device.id(), device.name());
    }
    if devices.len() == 1 {
        for (id, label) in pactl_sources() {
            push_device(&mut devices, &id, &label);
        }
    }
    devices
}

fn push_device(devices: &mut Vec<InputDevice>, id: &str, label: &str) {
    let id = id.trim();
    if id.is_empty() || devices.iter().any(|device| device.id == id) {
        return;
    }
    let label = label.trim();
    devices.push(InputDevice {
        id: id.to_owned(),
        label: if label.is_empty() { id.to_owned() } else { label.to_owned() },
    });
}

fn pactl_sources() -> Vec<(String, String)> {
    let Some(pactl) = which("pactl") else { return Vec::new() };
    let mut command = Command::new(pactl);
    command.arg("list").arg("sources");
    let output = run_capture(&mut command, PACTL_TIMEOUT).unwrap_or_default();
    parse_pactl_sources(&String::from_utf8_lossy(&output))
}

fn parse_pactl_sources(text: &str) -> Vec<(String, String)> {
    let mut sources = Vec::new();
    let mut current: Option<(String, String, bool)> = None;

    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("Source #") {
            flush_source(&mut sources, current.take());
        } else if let Some(name) = line.strip_prefix("Name:") {
            let name = name.trim().to_owned();
            current = Some((name.clone(), String::new(), name.contains(".monitor")));
        } else if let Some(description) = line.strip_prefix("Description:") {
            if let Some((_, label, _)) = current.as_mut() {
                *label = description.trim().to_owned();
            }
        } else if line.starts_with("Monitor of Sink:")
            && !line.to_ascii_lowercase().contains("n/a")
            && let Some((_, _, monitor)) = current.as_mut()
        {
            *monitor = true;
        }
    }
    flush_source(&mut sources, current.take());
    sources
}

fn flush_source(sources: &mut Vec<(String, String)>, current: Option<(String, String, bool)>) {
    let Some((name, description, monitor)) = current else { return };
    if monitor {
        return;
    }
    let label = if description.is_empty() { name.clone() } else { description };
    sources.push((name, label));
}

/// Converts interleaved `f32` samples to little-endian `i16`, clamping to `-1.0..=1.0`.
pub fn f32_samples_to_s16le(samples: &[f32]) -> Vec<u8> {
    let mut pcm = Vec::with_capacity(samples.len() * 2);
    for &sample in samples {
        let scaled = sample.clamp(-1.0, 1.0) * f32::from(i16::MAX);
        pcm.extend_from_slice(&(scaled.round() as i16).to_le_bytes());
    }
    pcm
}

/// Perceptual RMS level of s16le PCM in `0.0..=1.0`, matching Kivi's `log1p(rms * 28) / log1p(28)`.
pub fn pcm_s16le_rms_level(pcm: &[u8]) -> f32 {
    let mut sum = 0.0f64;
    let mut count = 0usize;
    for &bytes in pcm.as_chunks::<2>().0 {
        let sample = f64::from(i16::from_le_bytes(bytes)) / 32_768.0;
        sum += sample * sample;
        count += 1;
    }
    if count == 0 {
        return 0.0;
    }
    let rms = (sum / count as f64).sqrt();
    ((rms * 28.0).ln_1p() / 28.0f64.ln_1p()).clamp(0.0, 1.0) as f32
}

/// A live capture that buffers every emitted frame into one full-take PCM buffer.
pub struct AudioCapture {
    pcm: Arc<Mutex<Vec<u8>>>,
    backend: Option<Backend>,
}

enum Backend {
    Rune { stream: rune::AudioInputStream, sink: Arc<Mutex<ChunkSink>> },
    Recorder { child: Child, reader: Option<JoinHandle<()>>, stop: Arc<AtomicBool> },
}

impl Backend {
    fn shutdown(self) {
        match self {
            Self::Rune { stream, sink } => {
                // Rune joins its capture thread inside `stop`, so nothing can land after the flush.
                stream.stop();
                lock(&sink).flush();
            }
            Self::Recorder { mut child, reader, stop } => {
                stop.store(true, Ordering::SeqCst);
                let _ = child.kill();
                let _ = child.wait();
                if let Some(reader) = reader {
                    let _ = reader.join();
                }
            }
        }
    }
}

impl AudioCapture {
    /// Starts capturing from `device` (an empty id means the system default).
    pub fn start(device: &str, on_chunk: ChunkCallback) -> Result<Self, String> {
        let pcm = Arc::new(Mutex::new(Vec::new()));
        let backend = match open_rune(device, &pcm, &on_chunk) {
            Ok(backend) => backend,
            Err(rune_error) => open_recorder(device, &pcm, &on_chunk)
                .map_err(|recorder_error| format!("{rune_error}; {recorder_error}"))?,
        };
        Ok(Self { pcm, backend: Some(backend) })
    }

    /// Stops capture and returns the complete recorded s16le PCM take.
    ///
    /// Never call this from inside the chunk callback: the callback runs on the capture thread
    /// while holding the chunk buffer, so a re-entrant stop would wait on itself.
    pub fn stop(mut self) -> Vec<u8> {
        self.shutdown();
        std::mem::take(&mut *lock(&self.pcm))
    }

    fn shutdown(&mut self) {
        if let Some(backend) = self.backend.take() {
            backend.shutdown();
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct ChunkSink {
    pending: Vec<f32>,
    pcm: Arc<Mutex<Vec<u8>>>,
    on_chunk: ChunkCallback,
}

impl ChunkSink {
    fn push(&mut self, samples: &[f32]) {
        self.pending.extend_from_slice(samples);
        while self.pending.len() >= FRAME_SAMPLES {
            let mut frame = [0.0f32; FRAME_SAMPLES];
            frame.copy_from_slice(&self.pending[..FRAME_SAMPLES]);
            self.pending.drain(..FRAME_SAMPLES);
            self.emit(&frame);
        }
    }

    fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let mut frame = [0.0f32; FRAME_SAMPLES];
        let filled = self.pending.len().min(FRAME_SAMPLES);
        frame[..filled].copy_from_slice(&self.pending[..filled]);
        self.pending.clear();
        self.emit(&frame);
    }

    fn emit(&self, frame: &[f32]) {
        emit_frame(f32_samples_to_s16le(frame), &self.pcm, &self.on_chunk);
    }
}

fn emit_frame(chunk: Vec<u8>, pcm: &Arc<Mutex<Vec<u8>>>, on_chunk: &ChunkCallback) {
    let level = pcm_s16le_rms_level(&chunk);
    lock(pcm).extend_from_slice(&chunk);
    on_chunk(chunk, level);
}

fn open_rune(device: &str, pcm: &Arc<Mutex<Vec<u8>>>, on_chunk: &ChunkCallback) -> Result<Backend, String> {
    let sink = Arc::new(Mutex::new(ChunkSink {
        pending: Vec::with_capacity(FRAME_SAMPLES),
        pcm: pcm.clone(),
        on_chunk: on_chunk.clone(),
    }));
    let callback_sink = sink.clone();

    let mut config = rune::AudioInputConfig::new(SAMPLE_RATE_HZ, CHANNELS)
        // The ring buffer is unused: every sample is consumed by the callback below.
        .buffer_capacity_samples(usize::from(CHANNELS))
        .on_samples(move |samples| lock(&callback_sink).push(samples));
    if !device.trim().is_empty() {
        config = config.device_id(device);
    }

    let stream = rune::AudioInputStream::open(config)
        .map_err(|error| format!("rune capture: {error}"))?;
    Ok(Backend::Rune { stream, sink })
}

fn open_recorder(device: &str, pcm: &Arc<Mutex<Vec<u8>>>, on_chunk: &ChunkCallback) -> Result<Backend, String> {
    let (mut command, program) = recorder_command(device)
        .ok_or_else(|| "neither parecord nor pw-record is installed".to_owned())?;
    // stderr is discarded rather than piped: an unread pipe would eventually block the recorder.
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = command.spawn().map_err(|error| format!("couldn't start {program}: {error}"))?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("{program} produced no audio pipe"));
    };

    let stop = Arc::new(AtomicBool::new(false));
    let reader_pcm = pcm.clone();
    let reader_chunk = on_chunk.clone();
    let reader_stop = stop.clone();
    let spawned = thread::Builder::new()
        .name("stepmurmur-audio".to_owned())
        .spawn(move || read_recorder(stdout, &reader_pcm, &reader_chunk, &reader_stop));
    let reader = match spawned {
        Ok(reader) => reader,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("couldn't spawn the {program} reader: {error}"));
        }
    };
    Ok(Backend::Recorder { child, reader: Some(reader), stop })
}

fn recorder_command(device: &str) -> Option<(Command, &'static str)> {
    if let Some(parecord) = which("parecord") {
        let mut command = Command::new(parecord);
        command
            .arg("--raw")
            .arg(format!("--rate={SAMPLE_RATE_HZ}"))
            .arg(format!("--channels={CHANNELS}"))
            .arg("--format=s16le")
            .arg(format!("--latency-msec={CHUNK_MS}"));
        if !device.trim().is_empty() {
            command.arg(format!("--device={device}"));
        }
        return Some((command, "parecord"));
    }
    if let Some(pw_record) = which("pw-record") {
        let mut command = Command::new(pw_record);
        command
            .arg("--raw")
            .arg("--format=s16")
            .arg(format!("--rate={SAMPLE_RATE_HZ}"))
            .arg(format!("--channels={CHANNELS}"));
        if !device.trim().is_empty() {
            command.arg(format!("--target={device}"));
        }
        command.arg("-");
        return Some((command, "pw-record"));
    }
    None
}

fn read_recorder(mut stdout: impl Read, pcm: &Arc<Mutex<Vec<u8>>>, on_chunk: &ChunkCallback, stop: &AtomicBool) {
    let mut pending: Vec<u8> = Vec::with_capacity(PCM_FRAME_BYTES);
    let mut buffer = [0u8; 4_096];
    loop {
        match stdout.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                pending.extend_from_slice(&buffer[..read]);
                while pending.len() >= PCM_FRAME_BYTES {
                    emit_frame(pending.drain(..PCM_FRAME_BYTES).collect(), pcm, on_chunk);
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
        if stop.load(Ordering::SeqCst) {
            break;
        }
    }
    if !pending.is_empty() {
        // The audio API takes exact 640-byte frames, so pad the tail with silence.
        pending.resize(PCM_FRAME_BYTES, 0);
        emit_frame(pending, pcm, on_chunk);
    }
}

/// Plays short UI sounds from `assets/sounds` without blocking the caller.
pub struct EarconPlayer {
    enabled: bool,
    player: Option<PathBuf>,
    sounds: Option<PathBuf>,
}

impl EarconPlayer {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            player: which("pw-play").or_else(|| which("paplay")).or_else(|| which("aplay")),
            sounds: find_sounds_dir(),
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Plays `{name}.wav` and returns whether a player was spawned.
    pub fn play(&self, name: &str) -> bool {
        if !self.enabled {
            return false;
        }
        let (Some(player), Some(sounds)) = (self.player.as_ref(), self.sounds.as_ref()) else {
            return false;
        };
        let sound = sounds.join(format!("{name}.wav"));
        if !sound.is_file() {
            return false;
        }
        let spawned = Command::new(player)
            .arg(&sound)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match spawned {
            Ok(mut child) => {
                // Reap off the calling thread so a stuck player cannot delay dictation.
                thread::spawn(move || {
                    let _ = child.wait();
                });
                true
            }
            Err(_) => false,
        }
    }
}

fn find_sounds_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(appdir) = std::env::var_os("APPDIR") {
        candidates.push(PathBuf::from(appdir).join("usr/share/stepmurmur/sounds"));
    }
    if let Some(exe_dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)) {
        candidates.push(exe_dir.join("assets/sounds"));
        candidates.push(exe_dir.join("../share/stepmurmur/sounds"));
    }
    if let Some(xdg_data) = std::env::var_os("XDG_DATA_HOME") {
        candidates.push(PathBuf::from(xdg_data).join("stepmurmur/sounds"));
    } else if let Some(home) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(home).join(".local/share/stepmurmur/sounds"));
    }
    candidates.push(PathBuf::from("/usr/share/stepmurmur/sounds"));
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    candidates.push(manifest_dir.join("assets/sounds"));
    candidates.push(manifest_dir.join("../../assets/sounds"));
    candidates.push(PathBuf::from("assets/sounds"));
    candidates.into_iter().find(|directory| directory.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_geometry_is_640_bytes() {
        assert_eq!(FRAME_SAMPLES, 320);
        assert_eq!(PCM_FRAME_BYTES, 640);
        assert_eq!(PCM_FRAME_BYTES, FRAME_SAMPLES * 2);
    }

    #[test]
    fn f32_samples_convert_to_little_endian_and_clamp() {
        let pcm = f32_samples_to_s16le(&[0.0, 1.0, -1.0, 2.0, -2.0, f32::NAN]);
        assert_eq!(
            pcm,
            vec![
                0x00, 0x00, // 0
                0xFF, 0x7F, // i16::MAX
                0x01, 0x80, // -i16::MAX
                0xFF, 0x7F, // clamped from 2.0
                0x01, 0x80, // clamped from -2.0
                0x00, 0x00, // NaN casts to 0
            ]
        );
    }

    #[test]
    fn rms_level_is_zero_for_silence() {
        assert_eq!(pcm_s16le_rms_level(&[]), 0.0);
        assert_eq!(pcm_s16le_rms_level(&[0u8; PCM_FRAME_BYTES]), 0.0);
    }

    #[test]
    fn rms_level_reaches_one_at_full_scale() {
        let full_scale: Vec<u8> = (0..FRAME_SAMPLES).flat_map(|_| i16::MAX.to_le_bytes()).collect();
        let level = pcm_s16le_rms_level(&full_scale);
        assert!(level > 0.999 && level <= 1.0, "level was {level}");
    }

    #[test]
    fn rms_level_is_perceptual() {
        let half_scale: Vec<u8> = (0..FRAME_SAMPLES).flat_map(|_| (i16::MAX / 4).to_le_bytes()).collect();
        let quiet = pcm_s16le_rms_level(&half_scale);
        let loud = pcm_s16le_rms_level(&(0..FRAME_SAMPLES).flat_map(|_| i16::MAX.to_le_bytes()).collect::<Vec<u8>>());
        assert!(quiet > 0.0 && quiet < 0.75, "quiet level was {quiet}");
        assert!(loud > quiet);
    }

    #[test]
    fn pactl_output_skips_monitors() {
        let text = "\
Source #1
\tState: RUNNING
\tName: alsa_output.pci-0000_00_1f.3.analog-stereo.monitor
\tDescription: Monitor of Built-in Audio Analog Stereo
\tMonitor of Sink: alsa_output.pci-0000_00_1f.3.analog-stereo
Source #2
\tState: SUSPENDED
\tName: alsa_input.pci-0000_00_1f.3.analog-stereo
\tDescription: Built-in Audio Analog Stereo
\tMonitor of Sink: n/a
";
        assert_eq!(
            parse_pactl_sources(text),
            vec![(
                "alsa_input.pci-0000_00_1f.3.analog-stereo".to_owned(),
                "Built-in Audio Analog Stereo".to_owned()
            )]
        );
    }

    #[test]
    fn pactl_output_falls_back_to_the_source_name() {
        let text = "\
Source #1
\tName: alsa_input.usb-mic
\tMonitor of Sink: n/a
";
        assert_eq!(
            parse_pactl_sources(text),
            vec![("alsa_input.usb-mic".to_owned(), "alsa_input.usb-mic".to_owned())]
        );
    }

    #[test]
    fn recorder_framing_splits_and_pads_to_640_bytes() {
        // 1000 bytes is one full frame plus a 360-byte tail that must be padded with silence.
        let source = vec![0x11u8; 1_000];
        let pcm = Arc::new(Mutex::new(Vec::new()));
        let emitted = Arc::new(Mutex::new(Vec::new()));
        let on_chunk: ChunkCallback = {
            let emitted = emitted.clone();
            Arc::new(move |chunk, level| emitted.lock().unwrap().push((chunk, level)))
        };

        read_recorder(std::io::Cursor::new(source), &pcm, &on_chunk, &AtomicBool::new(false));

        let frames = emitted.lock().unwrap();
        assert_eq!(frames.len(), 2);
        assert!(frames.iter().all(|(chunk, _)| chunk.len() == PCM_FRAME_BYTES));
        assert_eq!(frames[0].0, vec![0x11u8; PCM_FRAME_BYTES]);
        assert_eq!(&frames[1].0[..360], vec![0x11u8; 360].as_slice());
        assert!(frames[1].0[360..].iter().all(|byte| *byte == 0));
        assert_eq!(lock(&pcm).len(), 2 * PCM_FRAME_BYTES);
        assert!(frames[0].1 > frames[1].1 && frames[1].1 > 0.0);
    }

    #[test]
    fn shipped_sounds_are_discoverable() {
        let sounds = find_sounds_dir().expect("assets/sounds is part of the repo");
        assert!(sounds.join("start.wav").is_file());
        assert!(sounds.join("complete.wav").is_file());
    }
}

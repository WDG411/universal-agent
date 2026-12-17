//! Non-blocking 16kHz mono PCM WAV recorder for answered PSTN phone calls.
//!
//! - Records strictly post-answer audio (`DriverEvent::Active` onward); unanswered calls produce
//!   zero files on disk.
//! - Uses a bounded channel (`try_send`) feeding a dedicated OS writer thread so the 20ms real-time
//!   audio loop is never blocked by disk I/O.
//! - On finish, atomically patches the RIFF/WAVE header sizes and returns the temporary `.wav` path
//!   for `gateway-server`'s RabbitMQ (`q.pstn.recording`) async transcode & MinIO archival worker.

use std::fs::{self, File};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

pub const RECORDING_SAMPLE_RATE_HZ: u32 = 16_000;
pub const RECORDING_CHANNELS: u16 = 1;
const RECORDING_BITS_PER_SAMPLE: u16 = 16;
const DEFAULT_RECORDING_TMP_DIR: &str = "/tmp/agent-react-pstn-recordings";
const CHANNEL_CAPACITY_FRAMES: usize = 256; // ~5.1s of 20ms frames

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedRecording {
    pub wav_path: String,
    pub duration_ms: u64,
    pub bytes: u64,
}

struct RecorderInner {
    tx: Option<SyncSender<Vec<i16>>>,
    join: Option<JoinHandle<Option<FinishedRecording>>>,
}

#[derive(Clone)]
pub struct CallAudioRecorder {
    inner: Arc<Mutex<RecorderInner>>,
}

pub fn recording_tmp_dir() -> PathBuf {
    std::env::var("PSTN_RECORDING_TMP_DIR")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_RECORDING_TMP_DIR))
}

fn sanitize_call_id(call_id: &str) -> String {
    let cleaned: String = call_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(80)
        .collect();
    if cleaned.is_empty() {
        "call_unknown".to_string()
    } else {
        cleaned
    }
}

fn write_wav_header<W: Write>(w: &mut W, data_bytes: u32) -> std::io::Result<()> {
    let byte_rate = RECORDING_SAMPLE_RATE_HZ
        * u32::from(RECORDING_CHANNELS)
        * u32::from(RECORDING_BITS_PER_SAMPLE / 8);
    let block_align = RECORDING_CHANNELS * (RECORDING_BITS_PER_SAMPLE / 8);
    let riff_size = 36u32.saturating_add(data_bytes);

    w.write_all(b"RIFF")?;
    w.write_all(&riff_size.to_le_bytes())?;
    w.write_all(b"WAVE")?;
    w.write_all(b"fmt ")?;
    w.write_all(&16u32.to_le_bytes())?; // PCM fmt chunk size
    w.write_all(&1u16.to_le_bytes())?; // PCM format = 1
    w.write_all(&RECORDING_CHANNELS.to_le_bytes())?;
    w.write_all(&RECORDING_SAMPLE_RATE_HZ.to_le_bytes())?;
    w.write_all(&byte_rate.to_le_bytes())?;
    w.write_all(&block_align.to_le_bytes())?;
    w.write_all(&RECORDING_BITS_PER_SAMPLE.to_le_bytes())?;
    w.write_all(b"data")?;
    w.write_all(&data_bytes.to_le_bytes())?;
    Ok(())
}

fn run_writer_thread(path: PathBuf, rx: mpsc::Receiver<Vec<i16>>) -> Option<FinishedRecording> {
    let mut writer: Option<BufWriter<File>> = None;
    let mut total_samples: u64 = 0;
    let mut pcm_bytes_buf: Vec<u8> = Vec::with_capacity(640);

    while let Ok(frame) = rx.recv() {
        if frame.is_empty() {
            continue;
        }
        if writer.is_none() {
            if let Some(parent) = path.parent() {
                if let Err(err) = fs::create_dir_all(parent) {
                    eprintln!("[pstn-bridge][rec] create_dir_all {:?} failed: {}", parent, err);
                    return None;
                }
            }
            match File::create(&path) {
                Ok(f) => {
                    let mut bw = BufWriter::with_capacity(32 * 1024, f);
                    if let Err(err) = write_wav_header(&mut bw, 0) {
                        eprintln!("[pstn-bridge][rec] write placeholder header failed: {}", err);
                        let _ = fs::remove_file(&path);
                        return None;
                    }
                    writer = Some(bw);
                }
                Err(err) => {
                    eprintln!("[pstn-bridge][rec] create {:?} failed: {}", path, err);
                    return None;
                }
            }
        }

        let Some(ref mut bw) = writer else {
            continue;
        };
        pcm_bytes_buf.clear();
        pcm_bytes_buf.reserve(frame.len() * 2);
        for s in &frame {
            pcm_bytes_buf.extend_from_slice(&s.to_le_bytes());
        }
        if let Err(err) = bw.write_all(&pcm_bytes_buf) {
            eprintln!("[pstn-bridge][rec] write pcm failed: {}", err);
            break;
        }
        total_samples = total_samples.saturating_add(frame.len() as u64);
    }

    let Some(mut bw) = writer else {
        // Zero answered frames -> no file created.
        return None;
    };
    if total_samples == 0 {
        drop(bw);
        let _ = fs::remove_file(&path);
        return None;
    }

    if let Err(err) = bw.flush() {
        eprintln!("[pstn-bridge][rec] flush failed: {}", err);
    }
    let data_bytes_u64 = total_samples.saturating_mul(2);
    let data_bytes_u32 = u32::try_from(data_bytes_u64).unwrap_or(u32::MAX - 36);
    if let Ok(mut file) = bw.into_inner() {
        if file.seek(SeekFrom::Start(0)).is_ok() {
            let _ = write_wav_header(&mut file, data_bytes_u32);
            let _ = file.flush();
        }
    }

    let duration_ms = total_samples.saturating_mul(1000) / u64::from(RECORDING_SAMPLE_RATE_HZ);
    let total_bytes = data_bytes_u64.saturating_add(44);
    let wav_path = path.to_string_lossy().into_owned();
    eprintln!(
        "[pstn-bridge][rec] finalized wav={} duration={}ms bytes={}",
        wav_path, duration_ms, total_bytes
    );
    Some(FinishedRecording {
        wav_path,
        duration_ms,
        bytes: total_bytes,
    })
}

impl CallAudioRecorder {
    pub fn start(call_id: &str) -> Self {
        Self::start_in_dir(call_id, &recording_tmp_dir())
    }

    pub fn start_in_dir(call_id: &str, dir: &Path) -> Self {
        let safe_id = sanitize_call_id(call_id);
        let path = dir.join(format!("{safe_id}.wav"));
        let (tx, rx) = mpsc::sync_channel::<Vec<i16>>(CHANNEL_CAPACITY_FRAMES);
        let join = std::thread::Builder::new()
            .name(format!("pstn-rec-{safe_id}"))
            .spawn(move || run_writer_thread(path, rx))
            .ok();
        Self {
            inner: Arc::new(Mutex::new(RecorderInner {
                tx: if join.is_some() { Some(tx) } else { None },
                join,
            })),
        }
    }

    /// Non-blocking enqueue of a 16kHz mono mixed frame; drops gracefully if disk stalls.
    pub fn push_mono_frame(&self, pcm_16k: &[i16]) {
        if pcm_16k.is_empty() {
            return;
        }
        if let Ok(g) = self.inner.lock() {
            if let Some(ref tx) = g.tx {
                let _ = tx.try_send(pcm_16k.to_vec());
            }
        }
    }

    /// Close channel, flush WAV header on a blocking thread, and return metadata if audio was recorded.
    pub async fn finish(&self) -> Option<FinishedRecording> {
        let join_opt = {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            g.tx = None;
            g.join.take()
        };
        let handle = join_opt?;
        tokio::task::spawn_blocking(move || handle.join().ok().flatten())
            .await
            .ok()
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unanswered_call_produces_no_wav_file() {
        let dir = std::env::temp_dir().join("pstn_rec_test_empty");
        let _ = fs::remove_dir_all(&dir);
        let rec = CallAudioRecorder::start_in_dir("call_empty_1", &dir);
        let res = rec.finish().await;
        assert!(res.is_none());
        assert!(!dir.join("call_empty_1.wav").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn writes_valid_16khz_mono_wav_and_patches_header() {
        let dir = std::env::temp_dir().join("pstn_rec_test_valid");
        let _ = fs::remove_dir_all(&dir);
        let rec = CallAudioRecorder::start_in_dir("call_ok_42", &dir);
        let frame = vec![1000i16; 320]; // 20ms @ 16kHz
        for _ in 0..50 {
            rec.push_mono_frame(&frame);
        }
        let finished = rec.finish().await.expect("expected finished recording");
        assert_eq!(finished.duration_ms, 1000);
        assert_eq!(finished.bytes, 44 + 50 * 320 * 2);

        let raw = fs::read(&finished.wav_path).expect("read wav");
        assert_eq!(&raw[0..4], b"RIFF");
        assert_eq!(&raw[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes([raw[24], raw[25], raw[26], raw[27]]), 16_000);
        assert_eq!(u16::from_le_bytes([raw[22], raw[23]]), 1);
        let data_sz = u32::from_le_bytes([raw[40], raw[41], raw[42], raw[43]]);
        assert_eq!(data_sz, 50 * 320 * 2);
        let _ = fs::remove_dir_all(&dir);
    }
}

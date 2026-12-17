//! TTS streaming synthesis pipeline and playout drain helpers for `turn_executor`.

use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::playback::PlaybackBuffer;
use crate::rtc::registry::VoiceEngine;
use crate::tts_client::{clean_text_for_tts, resolve_voice_route, TtsVoiceRoute};

pub(super) struct TtsTaskPipeline {
    pub clause_tx: Option<mpsc::Sender<String>>,
    pub bistream_tx: Option<mpsc::Sender<String>>,
    pub tts_cancel: CancellationToken,
    /// Resolves to `true` when TTS finished synthesizing the entire turn cleanly
    /// without cancellation or synthesis errors.
    pub tts_task: tokio::task::JoinHandle<bool>,
}

pub(super) async fn drain_playback_until_done(
    playback: &PlaybackBuffer,
    cancel: &CancellationToken,
) {
    while !cancel.is_cancelled() && playback.pending_samples() > 0 {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_millis(25)) => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_tts_synthesis_task(
    engine: &VoiceEngine,
    voice_id: &str,
    speed: f32,
    turn_id: &str,
    playback: Arc<PlaybackBuffer>,
    cancel: &CancellationToken,
    turn_start: Instant,
    first_audio_ms: Arc<AtomicU64>,
) -> TtsTaskPipeline {
    let is_local_bistream = matches!(
        resolve_voice_route(voice_id),
        TtsVoiceRoute::CosyVoice2 { .. }
    );

    let (clause_tx, clause_rx) = if is_local_bistream {
        (None, None)
    } else {
        let (tx, rx) = mpsc::channel::<String>(32);
        (Some(tx), Some(rx))
    };
    let (bistream_tx, bistream_rx) = if is_local_bistream {
        let (tx, rx) = mpsc::channel::<String>(128);
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };

    let tts_client = engine.tts_client.clone();
    let tts_voice = voice_id.to_string();
    let tts_cancel = cancel.child_token();
    let tts_cancel_task = tts_cancel.clone();
    let tts_turn_id = turn_id.to_string();

    let tts_task = tokio::spawn(async move {
        if let Some(text_rx) = bistream_rx {
            if let Err(err) = tts_client
                .stream_bistream(
                    &tts_voice,
                    speed,
                    text_rx,
                    playback.as_ref(),
                    &tts_cancel_task,
                    turn_start,
                    &first_audio_ms,
                )
                .await
            {
                if !tts_cancel_task.is_cancelled() {
                    eprintln!(
                        "[voice-media] turn={} local bistream tts failed: {}",
                        tts_turn_id, err
                    );
                }
                return false;
            }
            return !tts_cancel_task.is_cancelled();
        }
        let Some(mut clause_rx) = clause_rx else {
            return false;
        };
        let mut ok = true;
        while let Some(clause) = tokio::select! {
            _ = tts_cancel_task.cancelled() => None,
            c = clause_rx.recv() => c,
        } {
            let spoken = clean_text_for_tts(&clause);
            if spoken.is_empty() {
                continue;
            }
            if let Err(err) = tts_client
                .stream_clause(
                    &tts_voice,
                    speed,
                    &spoken,
                    playback.as_ref(),
                    &tts_cancel_task,
                    turn_start,
                    &first_audio_ms,
                )
                .await
            {
                if !tts_cancel_task.is_cancelled() {
                    eprintln!(
                        "[voice-media] turn={} tts clause failed: {}",
                        tts_turn_id, err
                    );
                }
                ok = false;
                break;
            }
        }
        ok && !tts_cancel_task.is_cancelled()
    });

    TtsTaskPipeline {
        clause_tx,
        bistream_tx,
        tts_cancel,
        tts_task,
    }
}

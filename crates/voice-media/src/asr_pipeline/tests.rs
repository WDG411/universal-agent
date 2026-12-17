use super::*;
use crate::asr_streaming::StreamingAsrStep;

struct MockVad {
    threshold: i16,
}
impl AcousticVad for MockVad {
    fn speech_probability(&mut self, pcm_16k: &[i16]) -> f32 {
        let max = pcm_16k.iter().map(|s| s.saturating_abs()).max().unwrap_or(0);
        if max >= self.threshold { 0.95 } else { 0.0 }
    }
}

struct MockZipformerSession {
    calls: usize,
}
impl StreamingAsrSession for MockZipformerSession {
    fn engine_name(&self) -> &'static str {
        "zipformer-streaming"
    }
    fn accept_pcm_16k(&mut self, _pcm_16k: &[i16]) -> StreamingAsrStep {
        self.calls += 1;
        if self.calls == 2 {
            StreamingAsrStep {
                partial: Some("你好".to_string()),
                final_text: None,
            }
        } else {
            StreamingAsrStep::default()
        }
    }
    fn flush_final(&mut self) -> Option<String> {
        Some("你好啊".to_string())
    }
    fn reset(&mut self) {
        self.calls = 0;
    }
}

struct MockSenseVoice {
    out: OfflineAsrResult,
}
impl OfflineAsrEngine for MockSenseVoice {
    fn name(&self) -> &'static str {
        "sensevoice-small"
    }
    fn transcribe_pcm_16k(&self, _pcm_16k: &[i16]) -> Result<OfflineAsrResult, String> {
        Ok(self.out.clone())
    }
}

#[test]
fn dual_pass_streams_zipformer_partial_and_refines_final_with_sensevoice() {
    let mut pipe = TurnAsrPipeline::from_parts(
        AsrMode::Dual,
        Box::new(MockVad { threshold: 500 }),
        Some(Box::new(MockZipformerSession { calls: 0 })),
        Some(Arc::new(MockSenseVoice {
            out: OfflineAsrResult {
                text: "你好啊！".to_string(),
                lang: "zh".to_string(),
                emotion: "HAPPY".to_string(),
                event: "Speech".to_string(),
            },
        })),
    );

    let speech = vec![1200i16; 320]; // 20ms
    let silence = vec![0i16; 320];

    let mut saw_partial = false;
    for _ in 0..8 {
        let r = pipe.push_frame(&speech, 20);
        assert!(r.is_speech);
        if r.partial.as_deref() == Some("你好") {
            saw_partial = true;
        }
    }
    assert!(saw_partial, "Dual mode must emit Zipformer streaming partial");

    let mut final_utt = None;
    for _ in 0..30 {
        let r = pipe.push_frame(&silence, 20);
        if let Some(f) = r.final_utterance {
            final_utt = Some(f);
            break;
        }
    }
    let u = final_utt.expect("Dual mode must commit final utterance after trailing silence");
    assert_eq!(u.text, "你好啊！");
    assert_eq!(u.emotion, "HAPPY");
    assert_eq!(u.engine, "dual(zipformer+sensevoice)");
}

#[test]
fn zipformer_only_mode_preserves_pure_streaming_pipeline() {
    let mut pipe = TurnAsrPipeline::from_parts(
        AsrMode::Zipformer,
        Box::new(MockVad { threshold: 500 }),
        Some(Box::new(MockZipformerSession { calls: 0 })),
        None,
    );
    let speech = vec![1200i16; 320];
    let silence = vec![0i16; 320];
    for _ in 0..8 {
        pipe.push_frame(&speech, 20);
    }
    let mut final_utt = None;
    for _ in 0..30 {
        if let Some(f) = pipe.push_frame(&silence, 20).final_utterance {
            final_utt = Some(f);
            break;
        }
    }
    let u = final_utt.expect("Zipformer mode must commit final");
    assert_eq!(u.text, "你好啊");
    assert_eq!(u.engine, "zipformer-streaming");
}

#[test]
fn sensevoice_only_mode_works_without_zipformer() {
    let mut pipe = TurnAsrPipeline::from_parts(
        AsrMode::SenseVoice,
        Box::new(MockVad { threshold: 500 }),
        None,
        Some(Arc::new(MockSenseVoice {
            out: OfflineAsrResult {
                text: "测试 SenseVoice。".to_string(),
                lang: "zh".to_string(),
                emotion: "NEUTRAL".to_string(),
                event: "Speech".to_string(),
            },
        })),
    );
    let speech = vec![1200i16; 320];
    let silence = vec![0i16; 320];
    for _ in 0..8 {
        let r = pipe.push_frame(&speech, 20);
        assert!(r.partial.is_none());
    }
    let mut final_utt = None;
    for _ in 0..30 {
        if let Some(f) = pipe.push_frame(&silence, 20).final_utterance {
            final_utt = Some(f);
            break;
        }
    }
    let u = final_utt.expect("SenseVoice mode must commit final");
    assert_eq!(u.text, "测试 SenseVoice。");
    assert_eq!(u.engine, "sensevoice-small");
}

#[test]
fn turn_active_holds_across_pauses_and_discards_short_noise() {
    let mut pipe = TurnAsrPipeline::from_parts(
        AsrMode::Dual,
        Box::new(MockVad { threshold: 500 }),
        None,
        None,
    );
    let speech = vec![1200i16; 320];
    let silence = vec![0i16; 320];

    // 1. Short 40ms noise burst (< ONSET_CONFIRM_MS and < MIN_SPEECH_MS) never activates UI
    //    and cleanly resets `in_speech` after SHORT_NOISE_DISCARD_MS of silence.
    pipe.push_frame(&speech, 20);
    pipe.push_frame(&speech, 20);
    assert!(pipe.in_speech());
    assert!(!pipe.is_turn_active());
    for _ in 0..15 {
        pipe.push_frame(&silence, 20);
    }
    assert!(!pipe.in_speech());
    assert!(!pipe.is_turn_active());

    // 2. Real speech (>= 60ms) activates `is_turn_active()` and stays steadily true
    //    across a 200ms mid-sentence breath pause without flickering.
    for _ in 0..4 {
        pipe.push_frame(&speech, 20);
    }
    assert!(pipe.is_turn_active());
    for _ in 0..10 {
        pipe.push_frame(&silence, 20);
        assert!(pipe.is_turn_active());
    }
}

#[test]
fn utterance_filter_rejects_punctuation_single_char_noise_and_non_speech_events() {
    assert!(!UtteranceFilter::is_valid(".", "Speech"));
    assert!(!UtteranceFilter::is_valid("。", "Speech"));
    assert!(!UtteranceFilter::is_valid("...？！", ""));
    assert!(!UtteranceFilter::is_valid("W。", "Speech"));
    assert!(!UtteranceFilter::is_valid("a", ""));
    assert!(!UtteranceFilter::is_valid("啊", "Speech"));
    assert!(!UtteranceFilter::is_valid("嗯。", "Speech"));
    assert!(!UtteranceFilter::is_valid("你好", "BGM"));
    assert!(!UtteranceFilter::is_valid("你好", "<|Cough|>"));
    assert!(!UtteranceFilter::is_valid("哈哈哈", "Laughter"));

    assert!(UtteranceFilter::is_valid("你好", "Speech"));
    assert!(UtteranceFilter::is_valid("你好", "<|Speech|>"));
    assert!(UtteranceFilter::is_valid("你好", ""));
    assert!(UtteranceFilter::is_valid("今天天气怎么样？", "Speech"));
    assert!(UtteranceFilter::is_valid("hi", "Speech"));
    // PSTN mode preserves natural single-character backchannels while still rejecting non-speech events.
    assert!(UtteranceFilter::is_valid_with_mode("嗯。", "Speech", true));
    assert!(!UtteranceFilter::is_valid_with_mode("咳", "Cough", true));
}

#[test]
fn sensevoice_non_speech_event_blocks_streaming_fallback() {
    let mut pipe = TurnAsrPipeline::from_parts(
        AsrMode::Dual,
        Box::new(MockVad { threshold: 500 }),
        Some(Box::new(MockZipformerSession { calls: 0 })),
        Some(Arc::new(MockSenseVoice {
            out: OfflineAsrResult {
                text: "咳".to_string(),
                lang: "zh".to_string(),
                emotion: "NEUTRAL".to_string(),
                event: "Cough".to_string(),
            },
        })),
    );
    let speech = vec![1200i16; 320];
    let silence = vec![0i16; 320];
    for _ in 0..8 {
        pipe.push_frame(&speech, 20);
    }
    let mut final_utt = None;
    for _ in 0..30 {
        if let Some(f) = pipe.push_frame(&silence, 20).final_utterance {
            final_utt = Some(f);
            break;
        }
    }
    assert!(
        final_utt.is_none(),
        "non-speech event from SenseVoice must suppress noisy streaming fallback"
    );
}

struct MockAttenuatingDenoiser {
    /// Replaces incoming samples with `output_level` so tests can verify whether
    /// VAD and/or ASR received raw vs denoised PCM.
    output_level: i16,
}

impl OnlineAudioDenoiser for MockAttenuatingDenoiser {
    fn name(&self) -> &'static str {
        "mock-gtcrn"
    }
    fn denoise_pcm_16k(&mut self, pcm_16k: &[i16]) -> Vec<i16> {
        vec![self.output_level; pcm_16k.len()]
    }
    fn reset(&mut self) {}
}

struct CapturingOfflineAsr {
    last_max_abs: std::sync::Mutex<i16>,
}

impl OfflineAsrEngine for CapturingOfflineAsr {
    fn name(&self) -> &'static str {
        "capturing-sensevoice"
    }
    fn transcribe_pcm_16k(&self, pcm_16k: &[i16]) -> Result<OfflineAsrResult, String> {
        let peak = pcm_16k.iter().map(|s| s.saturating_abs()).max().unwrap_or(0);
        *self.last_max_abs.lock().unwrap() = peak;
        Ok(OfflineAsrResult {
            text: "测试结果".to_string(),
            lang: "zh".to_string(),
            emotion: "NEUTRAL".to_string(),
            event: "Speech".to_string(),
        })
    }
}

#[test]
fn denoiser_scope_vad_only_suppresses_vad_noise_while_keeping_raw_audio_for_asr() {
    // Raw noisy frame has amplitude 1200; denoiser cleans it down to 100 (below VAD threshold 500)
    // so noisy background never falsely triggers VAD.
    let mut pipe_noise = TurnAsrPipeline::from_parts(
        AsrMode::SenseVoice,
        Box::new(MockVad { threshold: 500 }),
        None,
        None,
    )
    .with_denoiser(
        Some(Box::new(MockAttenuatingDenoiser { output_level: 100 })),
        DenoiserScope::VadOnly,
    );
    let noisy = vec![1200i16; 320];
    assert!(
        !pipe_noise.push_frame(&noisy, 20).is_speech,
        "VadOnly denoiser must attenuate background noise before VAD"
    );

    // When speech passes VAD (denoised output=800 >= 500), VadOnly must still feed raw PCM (2400)
    // into SenseVoice/utterance_pcm, whereas VadAndAsr feeds the denoised PCM (800).
    let cap_vad_only = Arc::new(CapturingOfflineAsr {
        last_max_abs: std::sync::Mutex::new(0),
    });
    let mut pipe_vad_only = TurnAsrPipeline::from_parts(
        AsrMode::SenseVoice,
        Box::new(MockVad { threshold: 500 }),
        None,
        Some(cap_vad_only.clone()),
    )
    .with_denoiser(
        Some(Box::new(MockAttenuatingDenoiser { output_level: 800 })),
        DenoiserScope::VadOnly,
    );
    let raw_speech = vec![2400i16; 320];
    let silence = vec![0i16; 320];
    for _ in 0..8 {
        assert!(pipe_vad_only.push_frame(&raw_speech, 20).is_speech);
    }
    let _ = pipe_vad_only.commit_now().expect("commit VadOnly");
    assert_eq!(
        *cap_vad_only.last_max_abs.lock().unwrap(),
        2400,
        "VadOnly must preserve raw PCM for SenseVoice/SmartTurn"
    );

    let cap_both = Arc::new(CapturingOfflineAsr {
        last_max_abs: std::sync::Mutex::new(0),
    });
    let mut pipe_both = TurnAsrPipeline::from_parts(
        AsrMode::SenseVoice,
        Box::new(MockVad { threshold: 500 }),
        None,
        Some(cap_both.clone()),
    )
    .with_denoiser(
        Some(Box::new(MockAttenuatingDenoiser { output_level: 800 })),
        DenoiserScope::VadAndAsr,
    );
    for _ in 0..8 {
        assert!(pipe_both.push_frame(&raw_speech, 20).is_speech);
    }
    let _ = pipe_both.push_frame(&silence, 20);
    let _ = pipe_both.commit_now().expect("commit VadAndAsr");
    assert_eq!(
        *cap_both.last_max_abs.lock().unwrap(),
        800,
        "VadAndAsr must route denoised PCM to SenseVoice/ASR"
    );
}

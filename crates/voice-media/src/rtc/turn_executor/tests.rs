use super::*;
use crate::audio::OUTPUT_SAMPLE_RATE_HZ;
use crate::playback::PlaybackTurnStats;
use crate::truncation::INTERRUPTED_SUFFIX;

fn samples_ms(ms: u64) -> u64 {
    (ms * OUTPUT_SAMPLE_RATE_HZ as u64) / 1000
}

#[test]
fn settlement_truncates_chat_reply_by_played_ratio_after_clear_and_resume_snapshot() {
    let pb = PlaybackBuffer::new();
    pb.begin_turn();
    // Synthesized 6000ms of audio, played 1950ms (effective = 1800ms = 30%)
    pb.push_pcm24k(&vec![4_000i16; samples_ms(6000) as usize]);
    let mut frame = vec![0i16; 480];
    let frames_for_1950ms = (samples_ms(1950) / 480) as usize; // 97 frames = 1940ms
    for _ in 0..frames_for_1950ms {
        assert!(pb.pop_frame_20ms(&mut frame));
    }

    // Simulate uplink HardCancel clearing buffer BEFORE turn_executor reads stats
    pb.clear_and_resume();
    let snap = pb.turn_stats();
    assert!(snap.played_samples > 0);

    let reply = "好的，今天北京天气晴朗，最高气温二十五度，非常适合出门散步。";
    let dec = resolve_turn_settlement(true, reply, snap, true, 1.0, true, None);
    assert!(dec.should_commit);
    assert_eq!(dec.barge_in_outcome, "hard_cancel_truncated");
    assert_eq!(dec.truncation_method, Some("ratio"));
    assert_eq!(
        dec.assistant_text_to_commit,
        format!("好的，今天北京天气晴朗{}", INTERRUPTED_SUFFIX)
    );
}

#[test]
fn settlement_skips_empty_assistant_commit_when_cancelled_before_audible_playout() {
    let stats = PlaybackTurnStats {
        played_samples: samples_ms(120), // <= 150ms pipeline latency -> 0 audible
        synthesized_samples: samples_ms(4000),
    };
    let dec = resolve_turn_settlement(
        true,
        "这个价格包含上门安装和两年质保。",
        stats,
        true,
        1.0,
        true,
        None,
    );
    assert!(!dec.should_commit);
    assert!(dec.assistant_text_to_commit.is_empty());
    assert_eq!(dec.barge_in_outcome, "hard_cancel_before_audio");
}

#[test]
fn settlement_handles_direct_opening_and_greeting_fast_path_interruption_consistently() {
    // 1. DirectOpening (PSTN) interrupted halfway -> commits truncated opening
    let opening = "您好，请问是张先生吗，我这边是向时的语音助手，想跟您确认一下明天下午的预约时间。";
    let stats_half = PlaybackTurnStats {
        played_samples: samples_ms(2150), // effective 2000ms / 5000ms = 40%
        synthesized_samples: samples_ms(5000),
    };
    let opening_dec =
        resolve_turn_settlement(true, opening, stats_half, true, 1.0, true, None);
    assert!(opening_dec.should_commit);
    assert_eq!(opening_dec.barge_in_outcome, "hard_cancel_truncated");
    assert!(opening_dec.assistant_text_to_commit.ends_with(INTERRUPTED_SUFFIX));
    assert!(opening_dec.assistant_text_to_commit.starts_with("您好"));

    // 2. GreetingFastPath interrupted before audio -> commits user_text only (no empty suffix)
    let stats_zero = PlaybackTurnStats {
        played_samples: samples_ms(80),
        synthesized_samples: samples_ms(2000),
    };
    let greet_dec = resolve_turn_settlement(
        true,
        "你好呀，有什么我可以帮你的？",
        stats_zero,
        true,
        1.0,
        true,
        Some("你好"),
    );
    assert!(greet_dec.should_commit);
    assert_eq!(greet_dec.user_text_to_commit.as_deref(), Some("你好"));
    assert!(greet_dec.assistant_text_to_commit.is_empty());
    assert_eq!(greet_dec.barge_in_outcome, "hard_cancel_before_audio");
}

#[test]
fn pstn_pickup_greeting_matches_short_answer_words_only() {
    assert!(is_pstn_pickup_greeting("喂。"));
    assert!(is_pstn_pickup_greeting("喂？你好"));
    assert!(is_pstn_pickup_greeting("嗯"));
    assert!(is_pstn_pickup_greeting("Yeah."));
    assert!(is_pstn_pickup_greeting("谁啊？"));
    assert!(!is_pstn_pickup_greeting("喂，我是顺丰快递，你家有人吗？"));
    assert!(!is_pstn_pickup_greeting("为什么你的开场白是这个"));
}

use voice_media::turn::{BargeInController, TurnConfig};

fn main() {
    let cfg = TurnConfig::default();
    let _ctrl = BargeInController::new(cfg);
    println!(
        "agent-react v2 voice-media ready (soft_pause_fade={}ms, confirm={}ms, short_silence={}ms)",
        cfg.soft_pause_fade_ms, cfg.hard_cancel_confirm_ms, cfg.short_silence_ms
    );
}

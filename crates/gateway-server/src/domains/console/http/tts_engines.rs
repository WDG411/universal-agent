//! Console admin HTTP handlers for pluggable local TTS engine inspection & hot-switching.
//!
//! Reads externalized `~/.config/agent-tts/config.json` (zero hardcoded engine names)
//! and delegates engine switching to the zero-dependency Rust `agent-ops tts use` binary.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_opt_string, json_string, parse_json, JsonValue};

const TTS_SPEAKERS_CACHE_KEY: &str = "cache:cosyvoice:speakers";
const TTS_SYSTEMD_UNIT: &str = "cosyvoice-tts.service";
const TTS_TRANSITION_MAX_AGE: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SystemdUnitState {
    Active,
    Transitioning,
    Inactive,
}

impl SystemdUnitState {
    fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "active" => Some(Self::Active),
            "activating" | "reloading" | "deactivating" => Some(Self::Transitioning),
            "inactive" | "failed" => Some(Self::Inactive),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TtsTransitionKind {
    Switch { target: String },
    Start,
}

#[derive(Debug, Clone)]
struct TtsTransition {
    id: u64,
    kind: TtsTransitionKind,
    started_at: Instant,
}

fn tts_transition_slot() -> &'static Mutex<Option<TtsTransition>> {
    static SLOT: OnceLock<Mutex<Option<TtsTransition>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn next_transition_id() -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

fn set_tts_transition(kind: TtsTransitionKind) -> u64 {
    let id = next_transition_id();
    if let Ok(mut guard) = tts_transition_slot().lock() {
        *guard = Some(TtsTransition {
            id,
            kind,
            started_at: Instant::now(),
        });
    }
    id
}

fn clear_tts_transition() {
    if let Ok(mut guard) = tts_transition_slot().lock() {
        *guard = None;
    }
}

fn clear_tts_transition_if(expected_id: u64) {
    if let Ok(mut guard) = tts_transition_slot().lock() {
        if guard.as_ref().map(|t| t.id) == Some(expected_id) {
            *guard = None;
        }
    }
}

fn current_tts_transition() -> Option<TtsTransition> {
    let mut guard = tts_transition_slot().lock().ok()?;
    if let Some(ref tr) = *guard {
        if tr.started_at.elapsed() > TTS_TRANSITION_MAX_AGE {
            *guard = None;
            return None;
        }
        return Some(tr.clone());
    }
    None
}

pub(crate) fn is_tts_transition_active() -> bool {
    current_tts_transition().is_some()
}

async fn detect_tts_unit_state() -> Option<SystemdUnitState> {
    tokio::task::spawn_blocking(|| {
        let out = std::process::Command::new("/usr/bin/systemctl")
            .args(["--user", "is-active", TTS_SYSTEMD_UNIT])
            .output()
            .ok()?;
        let state = String::from_utf8_lossy(&out.stdout);
        SystemdUnitState::parse(&state)
    })
    .await
    .ok()
    .flatten()
}

fn home_dir() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}

fn expand_home(raw: &str) -> PathBuf {
    if let Some(stripped) = raw.strip_prefix("~/") {
        home_dir().join(stripped)
    } else if raw == "~" {
        home_dir()
    } else {
        PathBuf::from(raw)
    }
}

fn resolve_tts_config_path() -> PathBuf {
    if let Ok(p) = std::env::var("TTS_CONFIG_PATH") {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            return expand_home(trimmed);
        }
    }
    home_dir().join(".config").join("agent-tts").join("config.json")
}

fn resolve_agent_ops_bin() -> PathBuf {
    if let Ok(p) = std::env::var("AGENT_OPS_BIN") {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            return expand_home(trimmed);
        }
    }
    home_dir().join(".local").join("bin").join("agent-ops")
}

struct ConfiguredEngine {
    id: String,
    class_name: String,
    available: bool,
}

fn read_configured_engines(cfg_path: &Path) -> Result<(String, Vec<ConfiguredEngine>), String> {
    let raw = std::fs::read_to_string(cfg_path)
        .map_err(|e| format!("无法读取 TTS 配置文件 {}: {}", cfg_path.display(), e))?;
    let val = parse_json(&raw)
        .map_err(|e| format!("解析 TTS 配置文件失败: {}", e))?;
    let active = val
        .get_str("active_engine")
        .unwrap_or("")
        .trim()
        .to_string();

    let mut list = Vec::new();
    if let Some(JsonValue::Object(map)) = val.get("engines") {
        for (id, spec) in map {
            let class_name = spec.get_str("class").unwrap_or("").to_string();
            let available = spec
                .get_str("python_bin")
                .map(|p| expand_home(p).is_file())
                .unwrap_or(true);
            list.push(ConfiguredEngine {
                id: id.clone(),
                class_name,
                available,
            });
        }
    }
    Ok((active, list))
}

fn format_engine_label(id: &str, class_name: &str) -> String {
    if class_name.is_empty() {
        id.to_string()
    } else {
        format!("{} ({})", id, class_name)
    }
}

impl GatewayApp {
    pub(crate) async fn handle_console_list_tts_engines(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "system:settings:write").await {
            return resp;
        }

        let cfg_path = resolve_tts_config_path();
        let (configured_active_engine, engines) = match read_configured_engines(&cfg_path) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(500, "TTS_CONFIG_ERROR", &e),
        };

        let transition = current_tts_transition();
        let active_engine = match transition.as_ref().map(|t| &t.kind) {
            Some(TtsTransitionKind::Switch { target }) => target.clone(),
            _ => configured_active_engine,
        };

        let unit_state = detect_tts_unit_state().await;
        let mut service_active = if transition.is_some() {
            true
        } else {
            !matches!(unit_state, Some(SystemdUnitState::Inactive))
        };
        let mut live_status = if !service_active {
            "stopped".to_string()
        } else if transition.is_some() || matches!(unit_state, Some(SystemdUnitState::Transitioning))
        {
            "loading".to_string()
        } else {
            "offline".to_string()
        };
        let mut live_loaded = false;
        let mut live_engine: Option<String> = None;
        let mut live_model: Option<String> = None;
        let mut live_sample_rate: i64 = 24_000;
        let mut live_native_sample_rate: i64 = 24_000;
        let mut live_speakers: Vec<String> = Vec::new();
        let mut live_error: Option<String> = None;
        let mut transition_settled = false;

        let should_probe_health =
            service_active && !matches!(unit_state, Some(SystemdUnitState::Transitioning));
        if should_probe_health {
            if let Some(base) = self
                .config
                .cosyvoice_endpoint
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                let health_url = format!("{}/health", base.trim_end_matches('/'));
                match crate::infra::internal_http::get_bytes(&health_url, &[], Duration::from_secs(2))
                    .await
                {
                    Ok(resp) if resp.is_success() => {
                        service_active = true;
                        let body = resp.text_lossy();
                        if let Ok(val) = parse_json(&body) {
                            let probed_status = val
                                .get_str("status")
                                .unwrap_or("ok")
                                .to_string();
                            let probed_loaded = val.get_bool("loaded").unwrap_or(false);
                            let probed_engine = val.get_str("engine").map(ToOwned::to_owned);
                            let probed_model = val.get_str("model").map(ToOwned::to_owned);
                            let probed_error = val.get_str("error").map(ToOwned::to_owned);

                            // Suppress stale `/health` from the previous engine process while an
                            // async switch is in flight so UI never flashes a false "running" state.
                            let matches_transition = match transition.as_ref() {
                                Some(tr) => match &tr.kind {
                                    TtsTransitionKind::Switch { target } => {
                                        probed_loaded
                                            && probed_engine.as_deref() == Some(target.as_str())
                                    }
                                    TtsTransitionKind::Start => probed_loaded,
                                },
                                None => true,
                            };

                            if matches_transition {
                                if let Some(ref tr) = transition {
                                    clear_tts_transition_if(tr.id);
                                    transition_settled = true;
                                }
                                live_status = probed_status;
                                live_loaded = probed_loaded;
                                live_engine = probed_engine;
                                live_model = probed_model;
                                if let Some(sr) = val.get_i64("sample_rate") {
                                    live_sample_rate = sr;
                                }
                                if let Some(nsr) = val.get_i64("native_sample_rate") {
                                    live_native_sample_rate = nsr;
                                } else {
                                    live_native_sample_rate = live_sample_rate;
                                }
                                if let Some(JsonValue::Array(arr)) = val.get("speakers") {
                                    for item in arr {
                                        if let Some(s) = item.as_str() {
                                            live_speakers.push(s.to_string());
                                        }
                                    }
                                }
                                live_error = probed_error;
                            } else {
                                live_status = "loading".to_string();
                                live_loaded = false;
                            }
                        }
                    }
                    Ok(resp) => {
                        live_status = "loading".to_string();
                        live_error = Some(format!("HTTP {}", resp.status));
                    }
                    Err(_) => {
                        if transition.is_some() {
                            service_active = true;
                            live_status = "loading".to_string();
                        } else if matches!(detect_tts_unit_state().await, Some(SystemdUnitState::Inactive)) {
                            service_active = false;
                            live_status = "stopped".to_string();
                        } else {
                            live_status = "loading".to_string();
                        }
                    }
                }
            }
        }

        if transition_settled {
            self.redis_cache.invalidate(TTS_SPEAKERS_CACHE_KEY).await;
        }

        let engines_json: Vec<String> = engines
            .iter()
            .map(|e| {
                format!(
                    r#"{{"id":{},"label":{},"available":{}}}"#,
                    json_string(&e.id),
                    json_string(&format_engine_label(&e.id, &e.class_name)),
                    e.available,
                )
            })
            .collect();
        let speakers_json: Vec<String> = live_speakers.iter().map(|s| json_string(s)).collect();

        HttpResponse::json(
            200,
            format!(
                r#"{{"active_engine":{},"service_active":{},"engines":[{}],"live":{{"status":{},"loaded":{},"engine":{},"model":{},"sample_rate":{},"native_sample_rate":{},"speakers":[{}],"error":{}}}}}"#,
                json_string(&active_engine),
                service_active,
                engines_json.join(","),
                json_string(&live_status),
                live_loaded,
                json_opt_string(live_engine.as_deref()),
                json_opt_string(live_model.as_deref()),
                live_sample_rate,
                live_native_sample_rate,
                speakers_json.join(","),
                json_opt_string(live_error.as_deref()),
            ),
        )
    }

    pub(crate) async fn handle_console_switch_tts_engine(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "system:settings:write").await {
            return resp;
        }

        let body = match parse_json(&req.body) {
            Ok(v) => v,
            Err(_) => return HttpResponse::error(400, "INVALID_JSON", "invalid request body"),
        };
        let target = body.get_str("engine").unwrap_or("").trim().to_string();
        if target.is_empty() {
            return HttpResponse::error(400, "INVALID_ENGINE", "engine is required");
        }

        let cfg_path = resolve_tts_config_path();
        let (_, engines) = match read_configured_engines(&cfg_path) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(500, "TTS_CONFIG_ERROR", &e),
        };
        let Some(matched) = engines.iter().find(|e| e.id == target) else {
            return HttpResponse::error(400, "UNKNOWN_ENGINE", "未知的本地语音引擎");
        };
        if !matched.available {
            return HttpResponse::error(
                400,
                "ENGINE_UNAVAILABLE",
                "目标引擎对应的 Python 运行环境尚未就绪",
            );
        }

        let ops_bin = resolve_agent_ops_bin();
        if !ops_bin.is_file() {
            return HttpResponse::error(
                500,
                "OPS_BIN_MISSING",
                "本机未找到 agent-ops 运维二进制，无法执行切换",
            );
        }

        // Mark transition BEFORE returning 202 so immediate follow-up polls cannot read stale
        // `/health` from the previous engine and falsely report "running".
        let transition_id = set_tts_transition(TtsTransitionKind::Switch {
            target: target.clone(),
        });
        self.redis_cache.invalidate(TTS_SPEAKERS_CACHE_KEY).await;

        let cfg_arg = cfg_path.to_string_lossy().to_string();
        let target_clone = target.clone();
        let redis_cache = self.redis_cache.clone();
        tokio::spawn(async move {
            let target_for_cmd = target_clone.clone();
            let res = tokio::task::spawn_blocking(move || {
                let mut cmd = std::process::Command::new(&ops_bin);
                cmd.args(["tts", "--config", &cfg_arg, "use", &target_for_cmd, "--wait-sec", "180"]);
                cmd.output()
            })
            .await;
            match res {
                Ok(Ok(out)) if out.status.success() => {
                    eprintln!("[gateway-tts] switched local TTS engine to {}", target_clone);
                }
                Ok(Ok(out)) => {
                    eprintln!(
                        "[gateway-tts] switch to {} failed (status={}): {}",
                        target_clone,
                        out.status,
                        String::from_utf8_lossy(&out.stderr).trim()
                    );
                }
                Ok(Err(err)) => {
                    eprintln!("[gateway-tts] failed to spawn agent-ops: {}", err);
                }
                Err(err) => {
                    eprintln!("[gateway-tts] switch worker join error: {}", err);
                }
            }
            clear_tts_transition_if(transition_id);
            // Re-invalidate speakers cache AFTER the new engine is loaded so `/voice/config`
            // reflects the new model label immediately.
            redis_cache.invalidate(TTS_SPEAKERS_CACHE_KEY).await;
        });

        HttpResponse::json(
            202,
            format!(
                r#"{{"accepted":true,"engine":{},"message":{}}}"#,
                json_string(&target),
                json_string(&format!("已触发切换至 {}，预计 20-45 秒完成加载", target)),
            ),
        )
    }

    pub(crate) async fn handle_console_power_tts_engine(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "system:settings:write").await {
            return resp;
        }

        let body = match parse_json(&req.body) {
            Ok(v) => v,
            Err(_) => return HttpResponse::error(400, "INVALID_JSON", "invalid request body"),
        };
        let action = body.get_str("action").unwrap_or("").trim().to_ascii_lowercase();
        if action != "stop" && action != "start" {
            return HttpResponse::error(400, "INVALID_ACTION", "action must be 'start' or 'stop'");
        }

        self.redis_cache.invalidate(TTS_SPEAKERS_CACHE_KEY).await;

        if action == "stop" {
            clear_tts_transition();
            let out = tokio::task::spawn_blocking(|| {
                std::process::Command::new("/usr/bin/systemctl")
                    .args(["--user", "stop", TTS_SYSTEMD_UNIT])
                    .output()
            })
            .await
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
            .and_then(|r| r);
            self.redis_cache.invalidate(TTS_SPEAKERS_CACHE_KEY).await;
            return match out {
                Ok(res) if res.status.success() => {
                    eprintln!("[gateway-tts] stopped {}", TTS_SYSTEMD_UNIT);
                    HttpResponse::json(
                        200,
                        format!(
                            r#"{{"accepted":true,"action":"stop","service_active":false,"message":{}}}"#,
                            json_string("已停止本地语音引擎，显卡显存已释放"),
                        ),
                    )
                }
                Ok(res) => {
                    let stderr = String::from_utf8_lossy(&res.stderr).trim().to_string();
                    HttpResponse::error(
                        500,
                        "TTS_STOP_FAILED",
                        &format!("停止本地语音引擎失败: {}", stderr),
                    )
                }
                Err(err) => HttpResponse::error(
                    500,
                    "TTS_STOP_FAILED",
                    &format!("无法执行 systemctl 停止服务: {}", err),
                ),
            };
        }

        let transition_id = set_tts_transition(TtsTransitionKind::Start);
        let redis_cache = self.redis_cache.clone();
        tokio::spawn(async move {
            let res = tokio::task::spawn_blocking(|| {
                std::process::Command::new("/usr/bin/systemctl")
                    .args(["--user", "start", TTS_SYSTEMD_UNIT])
                    .output()
            })
            .await;
            match res {
                Ok(Ok(out)) if out.status.success() => {
                    eprintln!("[gateway-tts] started {}", TTS_SYSTEMD_UNIT);
                }
                Ok(Ok(out)) => {
                    eprintln!(
                        "[gateway-tts] start {} failed (status={}): {}",
                        TTS_SYSTEMD_UNIT,
                        out.status,
                        String::from_utf8_lossy(&out.stderr).trim()
                    );
                    clear_tts_transition_if(transition_id);
                }
                Ok(Err(err)) => {
                    eprintln!("[gateway-tts] failed to spawn systemctl start: {}", err);
                    clear_tts_transition_if(transition_id);
                }
                Err(err) => {
                    eprintln!("[gateway-tts] start worker join error: {}", err);
                    clear_tts_transition_if(transition_id);
                }
            }
            redis_cache.invalidate(TTS_SPEAKERS_CACHE_KEY).await;
        });

        HttpResponse::json(
            202,
            format!(
                r#"{{"accepted":true,"action":"start","service_active":true,"message":{}}}"#,
                json_string("已触发启动本地语音引擎，预计 20-45 秒完成加载"),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn systemd_unit_state_treats_deactivating_as_transitioning_not_stopped() {
        assert_eq!(SystemdUnitState::parse("active\n"), Some(SystemdUnitState::Active));
        assert_eq!(
            SystemdUnitState::parse("activating"),
            Some(SystemdUnitState::Transitioning)
        );
        assert_eq!(
            SystemdUnitState::parse("deactivating"),
            Some(SystemdUnitState::Transitioning)
        );
        assert_eq!(
            SystemdUnitState::parse("reloading"),
            Some(SystemdUnitState::Transitioning)
        );
        assert_eq!(
            SystemdUnitState::parse("inactive"),
            Some(SystemdUnitState::Inactive)
        );
        assert_eq!(
            SystemdUnitState::parse("failed"),
            Some(SystemdUnitState::Inactive)
        );
    }

    #[test]
    fn tts_transition_generation_guard_prevents_stale_worker_clearing_newer_switch() {
        let id1 = set_tts_transition(TtsTransitionKind::Switch {
            target: "cosyvoice3".to_string(),
        });
        assert!(is_tts_transition_active());
        let id2 = set_tts_transition(TtsTransitionKind::Switch {
            target: "qwen3_tts".to_string(),
        });
        clear_tts_transition_if(id1);
        let cur = current_tts_transition().expect("newer transition must remain active");
        assert_eq!(cur.id, id2);
        assert_eq!(
            cur.kind,
            TtsTransitionKind::Switch {
                target: "qwen3_tts".to_string()
            }
        );
        clear_tts_transition_if(id2);
        assert!(!is_tts_transition_active());
    }
}

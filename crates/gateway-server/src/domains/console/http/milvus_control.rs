//! Local Milvus container lifecycle control for the console knowledge-base entry switch.
//!
//! Uses env-configurable container name (`MILVUS_CONTAINER_NAME`, default `agent-react-milvus`)
//! and auto-detects `podman` / `docker` (with fallback to `$HOME/agent-react-deploy/start-infra`).

use std::path::{Path, PathBuf};
use std::process::Command;

const DEFAULT_MILVUS_CONTAINER: &str = "agent-react-milvus";
const DEFAULT_STOP_TIMEOUT_SECS: &str = "30";

fn milvus_container_name() -> String {
    std::env::var("MILVUS_CONTAINER_NAME")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_MILVUS_CONTAINER.to_string())
}

fn resolve_container_cli() -> Option<String> {
    if let Ok(explicit) = std::env::var("MILVUS_CONTAINER_CLI") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    for candidate in ["/usr/bin/podman", "/usr/local/bin/podman", "/usr/bin/docker", "/usr/local/bin/docker"] {
        if Path::new(candidate).is_file() {
            return Some(candidate.to_string());
        }
    }
    Some("podman".to_string())
}

fn start_infra_script_path() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    let path = PathBuf::from(home).join("agent-react-deploy").join("start-infra");
    if path.is_file() {
        Some(path)
    } else {
        None
    }
}

fn is_already_stopped_stderr(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("no such container")
        || lower.contains("not running")
        || lower.contains("already stopped")
        || lower.contains("is not running")
        || lower.contains("container state improper")
}

fn is_already_running_stderr(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("already running") || lower.contains("is already running")
}

fn stop_milvus_blocking() -> Result<String, String> {
    let container = milvus_container_name();
    let mut last_err = String::new();

    if let Some(cli) = resolve_container_cli() {
        match Command::new(&cli)
            .args(["stop", "-t", DEFAULT_STOP_TIMEOUT_SECS, &container])
            .output()
        {
            Ok(out) if out.status.success() => {
                return Ok(format!("stopped container {container}"));
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                if is_already_stopped_stderr(&stderr) {
                    return Ok(format!("container {container} already stopped"));
                }
                last_err = format!("{cli} stop failed (status={}): {stderr}", out.status);
            }
            Err(err) => {
                last_err = format!("failed to spawn {cli} stop: {err}");
            }
        }
    }

    if let Some(script) = start_infra_script_path() {
        match Command::new(&script).args(["stop", "milvus"]).output() {
            Ok(out) if out.status.success() => {
                return Ok("stopped milvus via start-infra".to_string());
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                if is_already_stopped_stderr(&stderr) {
                    return Ok("milvus already stopped".to_string());
                }
                last_err = format!("start-infra stop milvus failed (status={}): {stderr}", out.status);
            }
            Err(err) => {
                last_err = format!("failed to spawn start-infra stop milvus: {err}");
            }
        }
    }

    Err(if last_err.is_empty() {
        "no container runtime found to stop Milvus".to_string()
    } else {
        last_err
    })
}

fn start_milvus_blocking() -> Result<String, String> {
    let container = milvus_container_name();
    let mut last_err = String::new();

    if let Some(cli) = resolve_container_cli() {
        match Command::new(&cli).args(["start", &container]).output() {
            Ok(out) if out.status.success() => {
                return Ok(format!("started container {container}"));
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                if is_already_running_stderr(&stderr) {
                    return Ok(format!("container {container} already running"));
                }
                last_err = format!("{cli} start failed (status={}): {stderr}", out.status);
            }
            Err(err) => {
                last_err = format!("failed to spawn {cli} start: {err}");
            }
        }
    }

    if let Some(script) = start_infra_script_path() {
        match Command::new(&script)
            .args(["up", "-d", "--no-deps", "--pull", "never", "milvus"])
            .output()
        {
            Ok(out) if out.status.success() => {
                return Ok("started milvus via start-infra".to_string());
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                last_err = format!("start-infra up milvus failed (status={}): {stderr}", out.status);
            }
            Err(err) => {
                last_err = format!("failed to spawn start-infra up milvus: {err}");
            }
        }
    }

    Err(if last_err.is_empty() {
        "no container runtime found to start Milvus".to_string()
    } else {
        last_err
    })
}

pub(crate) async fn stop_milvus_service() -> Result<String, String> {
    tokio::task::spawn_blocking(stop_milvus_blocking)
        .await
        .map_err(|e| format!("milvus stop worker join error: {e}"))?
}

pub(crate) async fn start_milvus_service() -> Result<String, String> {
    tokio::task::spawn_blocking(start_milvus_blocking)
        .await
        .map_err(|e| format!("milvus start worker join error: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_already_stopped_and_running_container_messages() {
        assert!(is_already_stopped_stderr("Error: no container with name or ID \"agent-react-milvus\" found: no such container"));
        assert!(is_already_stopped_stderr("container is not running"));
        assert!(!is_already_stopped_stderr("permission denied"));

        assert!(is_already_running_stderr("container is already running"));
        assert!(!is_already_running_stderr("no such container"));
    }
}

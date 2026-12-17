//! Real-time analytics metric recorders (`system.daily_metrics`) and DB-backed SMTP mail pool
//! dispatcher (`system.mail_accounts` with priority failover and env fallback).

use std::sync::atomic::{AtomicI64, Ordering};

use crate::config::GatewayConfig;
use crate::crypto::CipherEngine;
use crate::http_wire::send_smtp_verification_email;
use crate::modules::console_pg;
use crate::pg::PgClient;

static PENDING_API_REQUESTS: AtomicI64 = AtomicI64::new(0);

/// Records an incoming `/api/*` request in memory and periodically flushes deltas to
/// `system.daily_metrics.api_requests` (zero per-request DB latency).
pub(crate) fn record_api_request(pg: Option<PgClient>) {
    let prev = PENDING_API_REQUESTS.fetch_add(1, Ordering::Relaxed) + 1;
    if prev >= 20 {
        if let Some(pg) = pg {
            let delta = PENDING_API_REQUESTS.swap(0, Ordering::AcqRel);
            if delta > 0 {
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    handle.spawn(async move {
                        inc_daily_metric(&pg, "api_requests", delta).await;
                    });
                }
            }
        }
    }
}

/// Flushes any buffered `api_requests` count into `system.daily_metrics` immediately (called
/// right before reading analytics overview so the dashboard always reflects live traffic).
pub(crate) async fn flush_pending_api_requests(pg: &PgClient) {
    let delta = PENDING_API_REQUESTS.swap(0, Ordering::AcqRel);
    if delta > 0 {
        inc_daily_metric(pg, "api_requests", delta).await;
    }
}

/// Atomically increments a whitelisted counter column on today's `system.daily_metrics` row.
pub(crate) async fn inc_daily_metric(pg: &PgClient, column: &'static str, delta: i64) {
    if delta <= 0 {
        return;
    }
    let sql = match column {
        "active_users" => "INSERT INTO system.daily_metrics (metric_date, active_users) VALUES (CURRENT_DATE, $1) ON CONFLICT (metric_date) DO UPDATE SET active_users = GREATEST(system.daily_metrics.active_users, $1)",
        "new_users" => "INSERT INTO system.daily_metrics (metric_date, new_users) VALUES (CURRENT_DATE, $1) ON CONFLICT (metric_date) DO UPDATE SET new_users = system.daily_metrics.new_users + $1",
        "chat_runs" => "INSERT INTO system.daily_metrics (metric_date, chat_runs) VALUES (CURRENT_DATE, $1) ON CONFLICT (metric_date) DO UPDATE SET chat_runs = system.daily_metrics.chat_runs + $1",
        "chat_runs_completed" => "INSERT INTO system.daily_metrics (metric_date, chat_runs_completed) VALUES (CURRENT_DATE, $1) ON CONFLICT (metric_date) DO UPDATE SET chat_runs_completed = system.daily_metrics.chat_runs_completed + $1",
        "chat_runs_failed" => "INSERT INTO system.daily_metrics (metric_date, chat_runs_failed) VALUES (CURRENT_DATE, $1) ON CONFLICT (metric_date) DO UPDATE SET chat_runs_failed = system.daily_metrics.chat_runs_failed + $1",
        "documents_uploaded" => "INSERT INTO system.daily_metrics (metric_date, documents_uploaded) VALUES (CURRENT_DATE, $1) ON CONFLICT (metric_date) DO UPDATE SET documents_uploaded = system.daily_metrics.documents_uploaded + $1",
        "mail_sent" => "INSERT INTO system.daily_metrics (metric_date, mail_sent) VALUES (CURRENT_DATE, $1) ON CONFLICT (metric_date) DO UPDATE SET mail_sent = system.daily_metrics.mail_sent + $1",
        "mail_failed" => "INSERT INTO system.daily_metrics (metric_date, mail_failed) VALUES (CURRENT_DATE, $1) ON CONFLICT (metric_date) DO UPDATE SET mail_failed = system.daily_metrics.mail_failed + $1",
        "api_requests" => "INSERT INTO system.daily_metrics (metric_date, api_requests) VALUES (CURRENT_DATE, $1) ON CONFLICT (metric_date) DO UPDATE SET api_requests = system.daily_metrics.api_requests + $1",
        _ => return,
    };
    let _ = pg.execute_params(sql, &[&delta]).await;
}

/// Checks whether at least one enabled SMTP mail pool account OR env `SMTP_HOST` is configured.
pub(crate) async fn has_active_smtp_sender(pg: Option<&PgClient>, cfg: &GatewayConfig) -> bool {
    let env_enabled = cfg
        .smtp_host
        .as_deref()
        .map(|h| !h.trim().is_empty())
        .unwrap_or(false);
    if env_enabled {
        return true;
    }
    let Some(pg) = pg else {
        return false;
    };
    pg.query_params(
        "SELECT 1 FROM system.mail_accounts WHERE enabled = true LIMIT 1",
        &[],
    )
    .await
    .map(|rows| !rows.is_empty())
    .unwrap_or(false)
}

/// Dispatches a registration verification email using the enabled `system.mail_accounts` pool
/// (ordered by `priority ASC, last_used_at ASC NULLS FIRST`) with automatic failover and
/// `last_used_at` / `last_error` bookkeeping; falls back to env `SMTP_*` when the pool is empty.
pub(crate) async fn send_verification_email_via_pool(
    pg: Option<&PgClient>,
    cipher: &dyn CipherEngine,
    cfg: &GatewayConfig,
    to_email: &str,
    code: &str,
) -> Result<(), String> {
    let body = format!(
        "Your verification code is: {code}\nValid for 10 minutes. If you did not request this, please ignore."
    );
    if let Some(pg) = pg {
        if let Ok(accounts) = console_pg::list_mail_accounts(pg).await {
            let enabled: Vec<_> = accounts.into_iter().filter(|a| a.enabled).collect();
            if !enabled.is_empty() {
                let mut last_err = String::from("all enabled mail accounts failed");
                for acc in enabled {
                    let port_u16 = match u16::try_from(acc.smtp_port) {
                        Ok(p) if p > 0 => p,
                        _ => {
                            last_err = format!("invalid SMTP port {} on account {}", acc.smtp_port, acc.name);
                            continue;
                        }
                    };
                    let password = match console_pg::decrypt_mail_account_password(cipher, &acc) {
                        Ok(p) if !p.is_empty() => p,
                        Ok(_) => {
                            last_err = format!("empty SMTP password on account {}", acc.name);
                            continue;
                        }
                        Err(err) => {
                            last_err = format!("decrypt password failed on account {}: {}", acc.name, err);
                            continue;
                        }
                    };
                    let from_name = if acc.from_name.trim().is_empty() {
                        "Universal Agent"
                    } else {
                        acc.from_name.trim()
                    };
                    let from_email = if acc.from_email.trim().is_empty() {
                        acc.username.trim()
                    } else {
                        acc.from_email.trim()
                    };
                    let res = crate::infra::smtp::send_email(
                        &crate::infra::smtp::SmtpConfig {
                            host: acc.smtp_host.trim(),
                            port: port_u16,
                            use_tls: acc.use_tls,
                            username: acc.username.trim(),
                            password: &password,
                        },
                        &crate::infra::smtp::SmtpMessage {
                            from_name,
                            from_email,
                            to_email,
                            subject: "Universal Agent Registration Verification Code",
                            body: &body,
                        },
                    )
                    .await;
                    match res {
                        Ok(()) => {
                            let _ = pg
                                .execute_params(
                                    "UPDATE system.mail_accounts SET last_used_at = NOW(), last_error = NULL WHERE id::text = $1",
                                    &[&acc.id],
                                )
                                .await;
                            inc_daily_metric(pg, "mail_sent", 1).await;
                            return Ok(());
                        }
                        Err(err) => {
                            let truncated: String = err.chars().take(480).collect();
                            let _ = pg
                                .execute_params(
                                    "UPDATE system.mail_accounts SET last_error = $1 WHERE id::text = $2",
                                    &[&truncated, &acc.id],
                                )
                                .await;
                            last_err = err;
                        }
                    }
                }
                inc_daily_metric(pg, "mail_failed", 1).await;
                return Err(last_err);
            }
        }
    }

    let env_res = send_smtp_verification_email(cfg, to_email, code).await;
    if let Some(pg) = pg {
        if env_res.is_ok() {
            inc_daily_metric(pg, "mail_sent", 1).await;
        } else {
            inc_daily_metric(pg, "mail_failed", 1).await;
        }
    }
    env_res
}

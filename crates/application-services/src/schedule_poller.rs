use crate::AppState;
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use cron::Schedule;
use serde_json::json;
use std::str::FromStr;
use std::sync::Arc;
use tracing::{info, warn};

/// Compute the next fire time after `from` for a 5- or 6-field cron expression.
pub fn next_run_after(cron_expr: &str, from: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let expr = cron_expr.trim();
    if expr.is_empty() {
        return Some(from + Duration::minutes(5));
    }
    // Support interval shorthand: every N minutes as `*/N * * * *`
    let normalized = if expr.starts_with("every:") {
        let mins: i64 = expr.trim_start_matches("every:").trim().parse().unwrap_or(5);
        return Some(from + Duration::minutes(mins.max(1)));
    } else {
        expr.to_string()
    };
    // cron crate expects 6 fields (with seconds) by default in 0.12
    let with_seconds = if normalized.split_whitespace().count() == 5 {
        format!("0 {normalized}")
    } else {
        normalized
    };
    let schedule = Schedule::from_str(&with_seconds).ok()?;
    schedule.after(&from).next()
}

/// Build a ScheduleDoc next_run_at from cron (or default 5 min).
pub fn compute_next_run(cron_expr: &str) -> DateTime<Utc> {
    next_run_after(cron_expr, Utc::now()).unwrap_or_else(|| Utc::now() + Duration::minutes(5))
}

/// Extract cron from a workflow's schedule trigger node, falling back to `fallback`.
pub fn cron_from_workflow(wf: &botflow_workflow_model::WorkflowDoc, fallback: &str) -> String {
    for node in &wf.nodes {
        if node.node_type != "schedule" && node.node_type != "interval" {
            continue;
        }
        if let Some(c) = node
            .parameters
            .get("cron")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return c.to_string();
        }
        if let Some(mins) = node
            .parameters
            .get("intervalMinutes")
            .and_then(|v| v.as_u64())
            .filter(|&m| m > 0)
        {
            return format!("every:{mins}");
        }
    }
    fallback.to_string()
}

/// Background loop: fire due schedules and advance next_run_at.
pub fn spawn_schedule_poller(state: Arc<AppState>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(15));
        loop {
            ticker.tick().await;
            if let Err(e) = poll_once(&state).await {
                warn!(error = %e, "schedule poller tick failed");
            }
        }
    });
    info!("schedule poller started");
}

async fn poll_once(state: &AppState) -> Result<()> {
    let now = Utc::now();
    let schedules = botflow_storage::list_schedules(&state.db).await?;
    for mut sched in schedules {
        if !sched.enabled {
            continue;
        }
        let due = match sched.next_run_at {
            Some(at) if at <= now => true,
            None => {
                // First tick after upsert without next_run — schedule soon
                sched.next_run_at = Some(compute_next_run(&sched.cron));
                let _ = botflow_storage::upsert_schedule(&state.db, sched.clone()).await;
                false
            }
            Some(_) => false,
        };
        if !due {
            continue;
        }

        // Skip if workflow disabled
        let wf = match state.get_workflow(&sched.workflow_id).await? {
            Some(w) => w,
            None => {
                warn!(workflow_id = %sched.workflow_id, "schedule references missing workflow");
                continue;
            }
        };
        if !wf.enabled {
            sched.next_run_at = Some(compute_next_run(&sched.cron));
            let _ = botflow_storage::upsert_schedule(&state.db, sched).await;
            continue;
        }

        let input = json!({
            "trigger": "schedule",
            "cron": sched.cron,
            "firedAt": now.to_rfc3339(),
        });
        match state.run_workflow(&sched.workflow_id, input).await {
            Ok(run) => {
                info!(
                    workflow_id = %sched.workflow_id,
                    run_id = ?run.id,
                    "schedule fired workflow"
                );
            }
            Err(e) => {
                warn!(
                    workflow_id = %sched.workflow_id,
                    error = %e,
                    "schedule run failed"
                );
            }
        }

        sched.next_run_at = Some(compute_next_run(&sched.cron));
        let _ = botflow_storage::upsert_schedule(&state.db, sched).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_five_field_cron() {
        let from = DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let next = next_run_after("*/5 * * * *", from).expect("cron");
        assert!(next > from);
    }

    #[test]
    fn every_shorthand() {
        let from = Utc::now();
        let next = next_run_after("every:10", from).unwrap();
        assert!(next >= from + Duration::minutes(10));
    }
}

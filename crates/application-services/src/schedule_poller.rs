use crate::AppState;
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use cron::Schedule;
use serde_json::{json, Value};
use std::str::FromStr;
use std::sync::Arc;
use tracing::{info, warn};

/// Compute the next fire time after `from` for a 5- or 6-field cron expression.
pub fn next_run_after(cron_expr: &str, from: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let expr = cron_expr.trim();
    if expr.is_empty() {
        return Some(from + Duration::minutes(5));
    }
    // Support interval shorthand: every N minutes as `every:N`
    let normalized = if expr.starts_with("every:") {
        let mins: i64 = expr
            .trim_start_matches("every:")
            .trim()
            .parse()
            .unwrap_or(5);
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

/// Earliest next fire across multiple cron / every: expressions.
pub fn next_run_after_many(exprs: &[String], from: DateTime<Utc>) -> Option<DateTime<Utc>> {
    exprs.iter().filter_map(|e| next_run_after(e, from)).min()
}

/// Build a ScheduleDoc next_run_at from cron (or default 5 min).
pub fn compute_next_run(cron_expr: &str) -> DateTime<Utc> {
    next_run_after(cron_expr, Utc::now()).unwrap_or_else(|| Utc::now() + Duration::minutes(5))
}

pub fn compute_next_run_many(exprs: &[String]) -> DateTime<Utc> {
    next_run_after_many(exprs, Utc::now()).unwrap_or_else(|| Utc::now() + Duration::minutes(5))
}

fn num_field(item: &Value, key: &str, default: i64) -> i64 {
    item.get(key)
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or(default)
}

fn str_field<'a>(item: &'a Value, key: &str, default: &'a str) -> &'a str {
    item.get(key).and_then(|v| v.as_str()).unwrap_or(default)
}

/// Compile one n8n-style trigger time item to a 5-field cron or `every:N` shorthand.
pub fn trigger_time_to_cron(item: &Value) -> Option<String> {
    let mode = str_field(item, "mode", "everyDay");
    let hour = num_field(item, "hour", 9).clamp(0, 23);
    let minute = num_field(item, "minute", 0).clamp(0, 59);
    let day_of_month = num_field(item, "dayOfMonth", 1).clamp(1, 31);
    let weekday = str_field(item, "weekday", "1");
    let value = num_field(item, "value", 15).max(1);
    let unit = str_field(item, "unit", "minutes");

    let expr = match mode {
        "everyMinute" => "* * * * *".to_string(),
        "everyHour" => format!("{minute} * * * *"),
        "everyDay" => format!("{minute} {hour} * * *"),
        "everyWeek" => format!("{minute} {hour} * * {weekday}"),
        "everyMonth" => format!("{minute} {hour} {day_of_month} * *"),
        "everyX" => {
            if unit == "hours" {
                format!("0 */{value} * * *")
            } else {
                // Prefer elapsed-time shorthand so non-divisors of 60 stay even.
                format!("every:{value}")
            }
        }
        "custom" => {
            let c = str_field(item, "cronExpression", "").trim();
            if c.is_empty() {
                return None;
            }
            c.to_string()
        }
        _ => format!("{minute} {hour} * * *"),
    };
    Some(expr)
}

/// All cron expressions from schedule-node parameters (triggerTimes → legacy cron/interval).
pub fn crons_from_parameters(params: &Value) -> Vec<String> {
    if let Some(arr) = params.get("triggerTimes").and_then(|v| v.as_array()) {
        let compiled: Vec<String> = arr.iter().filter_map(trigger_time_to_cron).collect();
        if !compiled.is_empty() {
            return compiled;
        }
    }
    if let Some(c) = params
        .get("cron")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return vec![c.to_string()];
    }
    if let Some(mins) = params
        .get("intervalMinutes")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)))
        .filter(|&m| m > 0)
    {
        return vec![format!("every:{mins}")];
    }
    Vec::new()
}

/// Extract cron expressions from a workflow's schedule trigger node.
pub fn crons_from_workflow(wf: &botflow_workflow_model::WorkflowDoc) -> Vec<String> {
    for node in &wf.nodes {
        if node.node_type != "schedule" && node.node_type != "interval" {
            continue;
        }
        let crons = crons_from_parameters(&node.parameters);
        if !crons.is_empty() {
            return crons;
        }
    }
    Vec::new()
}

/// Extract a single cron from a workflow's schedule trigger node, falling back to `fallback`.
pub fn cron_from_workflow(wf: &botflow_workflow_model::WorkflowDoc, fallback: &str) -> String {
    crons_from_workflow(wf)
        .into_iter()
        .next()
        .unwrap_or_else(|| fallback.to_string())
}

fn schedule_exprs(sched: &botflow_storage::ScheduleDoc) -> Vec<String> {
    if !sched.crons.is_empty() {
        sched.crons.clone()
    } else if !sched.cron.trim().is_empty() {
        vec![sched.cron.clone()]
    } else {
        vec!["every:5".into()]
    }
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
        let exprs = schedule_exprs(&sched);
        let due = match sched.next_run_at {
            Some(at) if at <= now => true,
            None => {
                // First tick after upsert without next_run — schedule soon
                sched.next_run_at = Some(compute_next_run_many(&exprs));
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
            sched.next_run_at = Some(compute_next_run_many(&exprs));
            let _ = botflow_storage::upsert_schedule(&state.db, sched).await;
            continue;
        }

        // Prefer live workflow params so edits apply without re-activate.
        let live = crons_from_workflow(&wf);
        let fire_exprs = if live.is_empty() { exprs } else { live };

        let input = json!({
            "trigger": "schedule",
            "cron": fire_exprs.first().cloned().unwrap_or_default(),
            "crons": fire_exprs,
            "firedAt": now.to_rfc3339(),
        });
        match state
            .enqueue_or_run_workflow(&sched.workflow_id, input)
            .await
        {
            Ok(result) => {
                info!(
                    workflow_id = %sched.workflow_id,
                    queued = result.get("queued").and_then(|v| v.as_bool()).unwrap_or(false),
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

        sched.crons = fire_exprs.clone();
        if let Some(first) = fire_exprs.first() {
            sched.cron = first.clone();
        }
        sched.next_run_at = Some(compute_next_run_many(&fire_exprs));
        let _ = botflow_storage::upsert_schedule(&state.db, sched).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Timelike;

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

    #[test]
    fn every_day_compiles() {
        let item = json!({"mode": "everyDay", "hour": 12, "minute": 23});
        assert_eq!(
            trigger_time_to_cron(&item).as_deref(),
            Some("23 12 * * *")
        );
    }

    #[test]
    fn every_x_minutes_uses_shorthand() {
        let item = json!({"mode": "everyX", "value": 15, "unit": "minutes"});
        assert_eq!(trigger_time_to_cron(&item).as_deref(), Some("every:15"));
    }

    #[test]
    fn custom_compiles() {
        let item = json!({"mode": "custom", "cronExpression": "*/2 7-17 * * *"});
        assert_eq!(
            trigger_time_to_cron(&item).as_deref(),
            Some("*/2 7-17 * * *")
        );
    }

    #[test]
    fn next_run_picks_earliest() {
        let from = DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let exprs = vec!["0 12 * * *".into(), "0 9 * * *".into()];
        let next = next_run_after_many(&exprs, from).expect("next");
        // 09:00 comes before 12:00
        assert_eq!(next.hour(), 9);
    }

    #[test]
    fn crons_from_trigger_times() {
        let params = json!({
            "triggerTimes": [
                {"mode": "everyDay", "hour": 12, "minute": 23},
                {"mode": "everyDay", "hour": 12, "minute": 25},
            ]
        });
        let crons = crons_from_parameters(&params);
        assert_eq!(crons, vec!["23 12 * * *", "25 12 * * *"]);
    }
}

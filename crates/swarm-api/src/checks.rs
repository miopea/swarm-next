//! Follow-up checks as agents and the board read them (ADR 0324): what is
//! left to read, and the answer of whoever read it.

use std::{collections::HashMap, str::FromStr, sync::Arc};

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use swarm_domain::{CheckAnswer, CheckReport, EarlyPass, TaskCheck, WorkerId, WorkerProfile};

use crate::{ApiError, AppState, auth::authorize, task_store, task_store_error};

/// What `swarm_record_check_result` takes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CheckResultInput {
    pub(crate) check_id: String,
    result: CheckWord,
    read: String,
    pass_when: Option<String>,
    early: Option<String>,
    again_in_hours: Option<i64>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CheckWord {
    Pass,
    Fail,
    Later,
    NeedsWork,
    Dropped,
}

impl CheckResultInput {
    /// The answer, or why its parts do not make one.
    pub(crate) fn report(self, now: i64) -> Result<CheckReport, String> {
        let early = self
            .early
            .as_deref()
            .map(|early| {
                EarlyPass::parse(early).ok_or_else(|| {
                    "early is \"at once\", for a bar that is a count read at one moment, or \
                     \"decision <the card's full id>\"."
                        .to_owned()
                })
            })
            .transpose()?;
        if early.is_some() && !matches!(self.result, CheckWord::Pass) {
            return Err("early belongs to a pass. Leave it out of any other result.".to_owned());
        }
        let answer = match (self.result, self.again_in_hours) {
            (CheckWord::Later, Some(hours)) => CheckAnswer::Later {
                again_at: now.saturating_add(hours.saturating_mul(3600)),
            },
            (CheckWord::Later, None) => {
                return Err(
                    "Say when it can be read with again_in_hours, from 1 to 720.".to_owned(),
                );
            }
            (_, Some(_)) => {
                return Err("again_in_hours belongs to the result \"later\".".to_owned());
            }
            (CheckWord::Pass, None) => CheckAnswer::Pass { early },
            (CheckWord::Fail, None) => CheckAnswer::Fail,
            (CheckWord::NeedsWork, None) => CheckAnswer::NeedsWork,
            (CheckWord::Dropped, None) => CheckAnswer::Dropped,
        };
        Ok(CheckReport {
            answer,
            read: self.read,
            pass_when: self.pass_when,
        })
    }
}

/// What an answer came to, for whoever gave it.
pub(crate) fn answered(check: &TaskCheck) -> Value {
    let came_to = match (check.result, check.follow_up_task_id) {
        (None, _) => "It comes back at due_at, to whoever is free then.".to_owned(),
        (Some(_), Some(task)) => format!(
            "Filed task {task} for its repository's workers. Do not start it yourself: Swarm \
             hands it out."
        ),
        (Some(_), None) => "Nothing else comes of it.".to_owned(),
    };
    json!({
        "check_id": check.id,
        "result": check.result,
        "due_at": check.result.is_none().then(|| check.due_at.map(utc)).flatten(),
        "follow_up_task_id": check.follow_up_task_id,
        "recorded": format!(
            "Written on task {}, which stays closed. {came_to} Your own work goes on: \
             swarm_list_tasks has it.",
            check.checks_task_id
        ),
    })
}

fn utc(at: i64) -> String {
    swarm_domain::format_rfc3339_seconds(at)
}

/// One check, as an agent's listing names it.
pub(crate) fn listed(check: &TaskCheck, names: &HashMap<WorkerId, String>, now: i64) -> Value {
    let name = |worker: Option<WorkerId>| worker.and_then(|worker| names.get(&worker));
    let stands = match check.due_at {
        None => format!("waits for its {} deployment", check.environment.as_str()),
        Some(due) if due <= now => "due".to_owned(),
        Some(_) => "later".to_owned(),
    };
    json!({
        "check_id": check.id,
        "stands": stands,
        "due_at": check.due_at.map(utc),
        "reads": check.what,
        "pass_when": check.pass_when,
        "checks_task_id": check.checks_task_id,
        "checks_task_title": check.checks_task_title,
        "given_to": name(check.with_worker),
        "only_for": name(check.stays_with),
        "last_said": check.reading,
    })
}

/// Names for the workers a listing mentions.
pub(crate) fn names(workers: &[WorkerProfile]) -> HashMap<WorkerId, String> {
    workers
        .iter()
        .map(|worker| (worker.id, worker.name.clone()))
        .collect()
}

/// How many checks are still to be read, and how many of them now. Apart from
/// the open tasks: a check is a short read somebody is given, not work to
/// pick up.
pub(crate) fn counted(open: &[TaskCheck], now: i64) -> Value {
    json!({
        "open": open.len(),
        "due": open
            .iter()
            .filter(|check| check.due_at.is_some_and(|due| due <= now))
            .count(),
    })
}

/// Reads a check's id from a tool's argument.
pub(crate) fn check_id(value: &str) -> Option<swarm_domain::CheckId> {
    swarm_domain::CheckId::from_str(value.trim()).ok()
}

/// The open checks for the board, soonest due first. Each names the finished
/// task it is kept with, which the board's polled list no longer holds.
pub(super) async fn list_open_checks(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let checks = task_store(&state)?
        .open_checks(None)
        .map_err(|error| task_store_error(&error))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(checks)).into_response())
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use swarm_domain::{CheckAnswer, EarlyPass};

    use super::CheckResultInput;

    fn read(extra: &serde_json::Value) -> Result<CheckAnswer, String> {
        let mut input = json!({ "check_id": "any", "read": "3 an hour" });
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value::<CheckResultInput>(input)
            .map_err(|error| error.to_string())?
            .report(1_000)
            .map(|report| report.answer)
    }

    #[test]
    fn an_answer_takes_only_the_parts_that_belong_to_it() {
        assert_eq!(
            read(&json!({ "result": "pass" })),
            Ok(CheckAnswer::Pass { early: None })
        );
        assert_eq!(
            read(&json!({ "result": "pass", "early": "at once" })),
            Ok(CheckAnswer::Pass {
                early: Some(EarlyPass::Count)
            })
        );
        assert_eq!(
            read(&json!({ "result": "later", "again_in_hours": 2 })),
            Ok(CheckAnswer::Later { again_at: 8_200 })
        );
        assert_eq!(
            read(&json!({ "result": "needs_work" })),
            Ok(CheckAnswer::NeedsWork)
        );
        for wrong in [
            json!({ "result": "later" }),
            json!({ "result": "pass", "again_in_hours": 2 }),
            json!({ "result": "fail", "early": "at once" }),
            json!({ "result": "pass", "early": "soon" }),
            json!({ "result": "good" }),
        ] {
            assert!(read(&wrong).is_err(), "{wrong}");
        }
    }
}

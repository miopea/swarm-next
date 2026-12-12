//! Gives Queen her procedures once in a conversation, and again after each
//! compaction (ADR 0279).
//!
//! Every review carried all of them, so a conversation held the same text ten
//! times over. A conversation keeps what it was told until it is compacted, so
//! Swarm reads her own conversation file and leaves them out only where an
//! earlier review there still holds them. Anything it cannot read or tell puts
//! them in: a repeat costs some text, and a gap costs her the rules.
use std::path::Path;

use swarm_domain::ProviderKind;
use swarm_persistence::{QueenAutomationDelivery, TaskStore};

use crate::{
    agent::QUEEN_PROCEDURES,
    queen_compaction::{conversation_file, tail, whole_lines},
};

/// Where Queen has her procedures when a review reaches her.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ProceduresAt {
    /// The review's own text carries them.
    ThisReview,
    /// An earlier review carried them, in the conversation as it stands now.
    EarlierReview,
}

#[derive(Debug, serde::Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(default, rename = "isSidechain")]
    sidechain: bool,
    message: Option<Message>,
}

#[derive(Debug, serde::Deserialize)]
struct Message {
    content: serde_json::Value,
}

/// The text of a review typed into her own conversation, or `None`. A tool's
/// answer and a message taken in mid-turn are not typed text, so procedures
/// she read in a file never pass for ones a review gave her.
fn review_text(line: &str) -> Option<String> {
    if !line.contains("[Swarm automation ") {
        return None;
    }
    let line: Line = serde_json::from_str(line).ok()?;
    if line.sidechain || line.kind.as_deref() != Some("user") {
        return None;
    }
    match line.message?.content {
        serde_json::Value::String(text) => Some(text),
        _ => None,
    }
}

/// Reads the end of her conversation from its newest line back.
///
/// `last_run` is the newest review she finished. Its text has to be here too:
/// a file that stopped growing, because she went on in another conversation,
/// says nothing about the one she is in.
fn place_in(bytes: &[u8], starts_mid_line: bool, last_run: &str) -> ProceduresAt {
    let last_run = format!("[Swarm automation {last_run}]");
    let mut current = false;
    for line in whole_lines(bytes, starts_mid_line).rsplit(|byte| *byte == b'\n') {
        let Ok(line) = std::str::from_utf8(line) else {
            continue;
        };
        // Everything older is no longer in her context.
        if line.contains("\"compact_boundary\"") {
            break;
        }
        let Some(text) = review_text(line) else {
            continue;
        };
        current |= text.contains(&last_run);
        // Word for word, so a conversation from before they changed gets the
        // new text.
        if current
            && QUEEN_PROCEDURES
                .iter()
                .all(|procedure| text.contains(procedure))
        {
            return ProceduresAt::EarlierReview;
        }
    }
    ProceduresAt::ThisReview
}

/// Where the procedures are for the review about to be delivered.
pub(super) async fn place(
    store: &TaskStore,
    delivery: &QueenAutomationDelivery,
    provider: ProviderKind,
) -> ProceduresAt {
    place_under(
        store,
        delivery,
        provider,
        crate::provider_usage::claude_projects_root().as_deref(),
    )
    .await
}

/// `place`, with Claude's projects folder given.
async fn place_under(
    store: &TaskStore,
    delivery: &QueenAutomationDelivery,
    provider: ProviderKind,
    projects: Option<&Path>,
) -> ProceduresAt {
    // Only Claude's conversation file is one Swarm reads.
    if provider != ProviderKind::ClaudeCode {
        return ProceduresAt::ThisReview;
    }
    let (Ok(profile), Ok(Some(last))) = (
        store.get_worker_profile(delivery.worker_id),
        store.latest_queen_run(),
    ) else {
        return ProceduresAt::ThisReview;
    };
    // A compaction Swarm asked for is not in her file until it ends, and a
    // review typed meanwhile reaches her after it.
    if last
        .compaction
        .is_some_and(|sent| sent.compacted_at.is_none())
    {
        return ProceduresAt::ThisReview;
    }
    let Ok(path) = conversation_file(
        projects,
        &profile.workspace,
        profile.provider_conversation_id.as_ref(),
    ) else {
        return ProceduresAt::ThisReview;
    };
    tokio::task::spawn_blocking(move || {
        tail(&path).map_or(ProceduresAt::ThisReview, |tail| {
            place_in(&tail.bytes, tail.starts_mid_line, &last.run_id)
        })
    })
    .await
    .unwrap_or(ProceduresAt::ThisReview)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: &str, sidechain: bool, content: &serde_json::Value) -> String {
        serde_json::json!({
            "type": kind, "isSidechain": sidechain,
            "message": { "role": kind, "content": content },
        })
        .to_string()
    }

    fn review(run: &str, procedures: &str) -> String {
        let text =
            format!("{procedures} [Swarm automation {run}] Review 3 records.\n\nMore of it.");
        line("user", false, &text.into())
    }

    fn all() -> String {
        QUEEN_PROCEDURES.join(" ")
    }

    const COMPACTED: &str =
        r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"trigger":"auto"}}"#;

    fn place_of(lines: &[String], last_run: &str) -> ProceduresAt {
        place_in(
            format!("{}\n", lines.join("\n")).as_bytes(),
            false,
            last_run,
        )
    }

    #[test]
    fn a_conversation_that_holds_them_is_not_given_them_again() {
        let reply = line("assistant", false, &"Done.".into());
        let conversation = [
            COMPACTED.to_owned(),
            review("run-1", &all()),
            reply.clone(),
            review("run-2", "YOUR PROCEDURES."),
            reply,
        ];
        assert_eq!(
            place_of(&conversation, "run-2"),
            ProceduresAt::EarlierReview
        );
        assert_eq!(
            place_of(&conversation[..2], "run-1"),
            ProceduresAt::EarlierReview,
            "the review that carried them may be the last one"
        );
    }

    #[test]
    fn a_compaction_or_a_new_conversation_gives_them_again() {
        let compacted = [review("run-1", &all()), COMPACTED.to_owned()];
        assert_eq!(place_of(&compacted, "run-1"), ProceduresAt::ThisReview);
        assert_eq!(place_of(&[], "run-1"), ProceduresAt::ThisReview);
    }

    #[test]
    fn changed_procedures_are_given_again() {
        let older = all().replacen("JUDGMENT AND DELEGATION", "JUDGMENT", 1);
        assert_eq!(
            place_of(&[review("run-1", &older)], "run-1"),
            ProceduresAt::ThisReview
        );
        // One of them missing is as good as all of them.
        let most = QUEEN_PROCEDURES[1..].join(" ");
        assert_eq!(
            place_of(&[review("run-1", &most)], "run-1"),
            ProceduresAt::ThisReview
        );
    }

    /// The pin can name a conversation she has left. Its file still ends with
    /// a review that carried them, and the last one she finished is not in it.
    #[test]
    fn a_file_she_stopped_writing_says_nothing_about_this_conversation() {
        let left = [review("run-1", &all())];
        assert_eq!(place_of(&left, "run-2"), ProceduresAt::ThisReview);
    }

    /// Her own reading of them is a tool's answer, and a subagent's is not in
    /// her context at all.
    #[test]
    fn only_a_review_typed_to_her_counts() {
        let text = format!("{} [Swarm automation run-1] Review.", all());
        let typed = line("user", false, &text.clone().into());
        assert_eq!(place_of(&[typed], "run-1"), ProceduresAt::EarlierReview);
        for other in [
            line("user", true, &text.clone().into()),
            line("assistant", false, &text.clone().into()),
            line(
                "user",
                false,
                &serde_json::json!([{ "type": "tool_result", "content": text }]),
            ),
        ] {
            assert_eq!(place_of(&[other], "run-1"), ProceduresAt::ThisReview);
        }
    }

    /// A tail starts inside a line, and the newest line may be half written.
    #[test]
    fn a_line_cut_off_at_either_end_is_not_read() {
        let whole = review("run-1", &all());
        let cut = format!("{whole}\n{{\"type\":\"user\"");
        assert_eq!(
            place_in(cut.as_bytes(), false, "run-1"),
            ProceduresAt::EarlierReview
        );
        assert_eq!(
            place_in(cut.as_bytes(), true, "run-1"),
            ProceduresAt::ThisReview
        );
        assert_eq!(
            place_in(whole.as_bytes(), false, "run-1"),
            ProceduresAt::ThisReview
        );
    }

    /// The whole path on a real file: her pinned conversation, read from where
    /// Claude keeps it, for the run she finished last.
    #[tokio::test]
    async fn her_pinned_conversation_decides_and_a_missing_one_gives_them() {
        let projects = tempfile::tempdir().unwrap();
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .create_task("A draft to triage", "/workspace/demo")
            .unwrap();
        let session = swarm_domain::WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        let next = |at: i64| {
            store.request_queen_automation_run(at).unwrap();
            store.claim_queen_automation(at).unwrap().unwrap()
        };
        let first = next(100);
        // She has finished no review yet.
        assert_eq!(
            place_under(
                &store,
                &first,
                ProviderKind::ClaudeCode,
                Some(projects.path())
            )
            .await,
            ProceduresAt::ThisReview
        );
        store
            .complete_queen_automation_delivery(&first.run_id, 101)
            .unwrap();
        store
            .finish_queen_automation_run(
                &first.run_id,
                swarm_domain::QueenAutomationOutcome::NoAction,
                102,
            )
            .unwrap();

        let conversation = store
            .get_worker_profile(queen.id)
            .unwrap()
            .provider_conversation_id
            .expect("a Claude worker has a pinned conversation");
        let [folder, _] = swarm_domain::claude_project_slugs("/workspace/queen");
        let folder = projects.path().join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        let second = next(10_000);
        for (provider, root) in [
            // The file is not there yet.
            (ProviderKind::ClaudeCode, Some(projects.path())),
            (ProviderKind::ClaudeCode, None),
        ] {
            assert_eq!(
                place_under(&store, &second, provider, root).await,
                ProceduresAt::ThisReview
            );
        }
        std::fs::write(
            folder.join(format!("{conversation}.jsonl")),
            format!("{}\n", review(&first.run_id, &all())),
        )
        .unwrap();
        assert_eq!(
            place_under(
                &store,
                &second,
                ProviderKind::ClaudeCode,
                Some(projects.path())
            )
            .await,
            ProceduresAt::EarlierReview
        );
        assert_eq!(
            place_under(&store, &second, ProviderKind::Codex, Some(projects.path())).await,
            ProceduresAt::ThisReview
        );

        // Asked to compact, and her file does not show it yet.
        store
            .record_queen_compaction_sent(&first.run_id, 400_000, 103)
            .unwrap();
        assert_eq!(
            place_under(
                &store,
                &second,
                ProviderKind::ClaudeCode,
                Some(projects.path())
            )
            .await,
            ProceduresAt::ThisReview
        );
    }
}

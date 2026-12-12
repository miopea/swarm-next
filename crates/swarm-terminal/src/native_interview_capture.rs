//! Engine-owned ordering of native invocations and generation-checked input.
use std::collections::{HashMap, VecDeque};

use swarm_engine_types::{OperatorSubmissionId, PresenceDeviceId, WorkerSessionId};

use crate::{
    NativeInterviewObservation, NativeInterviewPhase, TerminalInputKind, TerminalWriteActor,
    TerminalWriteAuditEntry, TerminalWriteResult,
};

const MAX_PENDING: usize = 32;
const MAX_READY: usize = swarm_engine_types::MAX_NATIVE_INTERVIEW_BATCH;
const MAX_DEVICES: usize = 4;

pub use swarm_engine_types::NativeInterviewEvidence;

struct Pending {
    admission_ticket: Option<OperatorSubmissionId>,
    selection_revision: u64,
    observation: NativeInterviewObservation,
    devices: Vec<PresenceDeviceId>,
    first_write_sequence: Option<u64>,
    last_write_sequence: Option<u64>,
    submit_sequence: Option<u64>,
    tainted: bool,
}

struct Prepared {
    ticket: OperatorSubmissionId,
    selection_revision: u64,
    observation: NativeInterviewObservation,
    input_changed: bool,
}

/// The registry owns this under the same ordering lock as its PTY write audit.
/// At most 32 prepared/pending/provisional entries plus 32 final sources exist.
/// Each source uses the domain payload bound; provisional entries additionally
/// retain one bounded parsed observation. No timer or keystroke text store.
#[derive(Default)]
pub(super) struct NativeInterviewCapture {
    prepared: HashMap<WorkerSessionId, Prepared>,
    pending: HashMap<WorkerSessionId, Pending>,
    awaiting_final: HashMap<WorkerSessionId, (NativeInterviewEvidence, NativeInterviewObservation)>,
    ready: VecDeque<NativeInterviewEvidence>,
}

impl std::fmt::Debug for NativeInterviewCapture {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NativeInterviewCapture")
            .field("pending_count", &self.pending.len())
            .field("prepared_count", &self.prepared.len())
            .field("awaiting_final_count", &self.awaiting_final.len())
            .field("retained_count", &self.ready.len())
            .finish()
    }
}

impl NativeInterviewCapture {
    /// The helper must receive this ticket before it can request admission.
    /// Any intervening input invalidates a not-yet-admitted preparation. This
    /// closes late-callback races without assuming a timeout proves no effect.
    pub fn prepare(
        &mut self,
        session: WorkerSessionId,
        revision: u64,
        observation: NativeInterviewObservation,
    ) -> Option<OperatorSubmissionId> {
        if observation.phase != NativeInterviewPhase::Requested {
            return None;
        }
        if let Some(pending) = self.pending.get(&session)
            && pending.selection_revision == revision
            && pending.observation == observation
        {
            return pending.admission_ticket;
        }
        if let Some(prepared) = self.prepared.get(&session)
            && prepared.selection_revision == revision
            && prepared.observation == observation
        {
            return Some(prepared.ticket);
        }
        if self.ready.len() == MAX_READY
            || (!self.prepared.contains_key(&session)
                && self.prepared.len() + self.pending.len() + self.awaiting_final.len()
                    >= MAX_PENDING)
        {
            return None;
        }
        let ticket = OperatorSubmissionId::new();
        self.prepared.insert(
            session,
            Prepared {
                ticket,
                selection_revision: revision,
                observation,
                input_changed: false,
            },
        );
        Some(ticket)
    }

    pub fn begin_prepared(
        &mut self,
        session: WorkerSessionId,
        revision: u64,
        ticket: OperatorSubmissionId,
        observation: NativeInterviewObservation,
    ) -> bool {
        if let Some(pending) = self.pending.get(&session)
            && pending.admission_ticket == Some(ticket)
            && pending.selection_revision == revision
            && pending.observation == observation
        {
            return true;
        }
        let Some(prepared) = self.prepared.get(&session) else {
            return false;
        };
        if prepared.ticket != ticket {
            return false;
        }
        let prepared = self
            .prepared
            .remove(&session)
            .expect("prepared ticket exists");
        if prepared.input_changed
            || prepared.selection_revision != revision
            || prepared.observation != observation
        {
            return false;
        }
        if !self.observe_at_revision(session, revision, observation) {
            return false;
        }
        let Some(pending) = self.pending.get_mut(&session) else {
            return false;
        };
        pending.admission_ticket = Some(ticket);
        true
    }

    /// Caller has authenticated the live process and current conversation.
    pub fn observe_at_revision(
        &mut self,
        session_id: WorkerSessionId,
        selection_revision: u64,
        observation: NativeInterviewObservation,
    ) -> bool {
        if let Some((source, earlier)) = self.awaiting_final.get(&session_id) {
            if observation.phase == NativeInterviewPhase::Completed {
                return source.selection_revision == selection_revision && earlier == &observation;
            }
            self.hand_on_unconfirmed(session_id);
        }
        if let Some(existing) = self.ready.iter().find(|entry| {
            entry.session_id == session_id
                && entry.conversation == observation.conversation
                && entry.tool_use_id == observation.tool_use_id
        }) {
            return observation.phase == NativeInterviewPhase::Completed
                && existing.selection_revision == selection_revision
                && existing.questions == observation.questions()
                && existing.answers == observation.recorded_answers()
                && existing.notes == observation.recorded_notes();
        }
        match observation.phase {
            NativeInterviewPhase::Requested => {
                if let Some(pending) = self.pending.get_mut(&session_id)
                    && pending.observation.conversation == observation.conversation
                    && pending.observation.tool_use_id == observation.tool_use_id
                    && pending.selection_revision == selection_revision
                {
                    // The same invocation cannot change its question and then
                    // retry the original shape to erase contaminated input.
                    // Keep this window refused until a genuinely new invocation.
                    if pending.observation != observation {
                        pending.tainted = true;
                        return false;
                    }
                    return true;
                }
                if self.ready.len() == MAX_READY
                    || (!self.pending.contains_key(&session_id)
                        && self.prepared.len() + self.pending.len() + self.awaiting_final.len()
                            >= MAX_PENDING)
                {
                    return false;
                }
                self.pending.insert(
                    session_id,
                    Pending {
                        admission_ticket: None,
                        selection_revision,
                        observation,
                        devices: Vec::new(),
                        first_write_sequence: None,
                        last_write_sequence: None,
                        submit_sequence: None,
                        tainted: false,
                    },
                );
                true
            }
            NativeInterviewPhase::Completed => {
                self.complete(session_id, selection_revision, &observation)
            }
        }
    }

    fn complete(
        &mut self,
        session_id: WorkerSessionId,
        selection_revision: u64,
        observation: &NativeInterviewObservation,
    ) -> bool {
        // ⚠️ NAMES ITS REFUSAL, for the same reason every layer above it now
        // does. These are the PROVENANCE conditions — the evidence that a
        // person, on a real device, typed and submitted this answer — so a
        // silent false here is indistinguishable from the feature being
        // unwired, which is precisely how 2026-09-12 was spent.
        let Some(pending) = self.pending.get_mut(&session_id) else {
            tracing::warn!(%session_id, "interview completion refused: no pending request for this session");
            return false;
        };
        // An old invocation's result must not consume a newer question.
        if pending.observation.tool_use_id != observation.tool_use_id
            || pending.observation.conversation != observation.conversation
        {
            tracing::warn!(%session_id, "interview completion refused: answers a different invocation than the pending request");
            return false;
        }
        // ⚠️ A REFUSED ANSWER LEAVES ITS REQUEST IN PLACE, TAINTED, so it can
        // never complete and its final batch reports it as never completed.
        // Removing the request here left that batch nothing to report, and the
        // card lit and silent.
        let (Some(first_write_sequence), Some(submit_sequence)) =
            (pending.first_write_sequence, pending.submit_sequence)
        else {
            tracing::warn!(
                %session_id,
                first_write = ?pending.first_write_sequence,
                submit = ?pending.submit_sequence,
                devices = pending.devices.len(),
                "interview completion refused: no recorded typing — a device must have written to the terminal and submitted"
            );
            pending.tainted = true;
            return false;
        };
        let refusal = if pending.selection_revision != selection_revision {
            Some("the terminal selection moved between request and answer")
        } else if pending.tainted {
            Some(
                "the pending request was tainted: a changed question, uncertain input, or an earlier refusal",
            )
        } else if pending.devices.is_empty() {
            Some("no device is recorded as having written the answer")
        } else if pending.last_write_sequence != Some(submit_sequence) {
            Some(
                "something was written after the submit, so the answer is not the last thing typed",
            )
        } else if !observation.completes(&pending.observation) {
            Some("the answer does not match the question that was asked")
        } else if self.ready.len() == MAX_READY {
            Some("the retained evidence queue is full")
        } else {
            None
        };
        if let Some(reason) = refusal {
            tracing::warn!(%session_id, reason, "interview completion refused");
            pending.tainted = true;
            return false;
        }
        let pending = self
            .pending
            .remove(&session_id)
            .expect("pending invocation exists");
        let source = NativeInterviewEvidence {
            final_result: None,
            id: OperatorSubmissionId::new(),
            session_id,
            conversation: observation.conversation,
            selection_revision,
            tool_use_id: observation.tool_use_id.clone(),
            devices: pending.devices,
            first_write_sequence,
            submit_sequence,
            questions: observation.questions().to_vec(),
            answers: observation.recorded_answers(),
            notes: observation.recorded_notes(),
        };
        self.awaiting_final
            .insert(session_id, (source, observation.clone()));
        true
    }

    /// Final provider output may differ from `PostToolUse`. Only an exact final
    /// match releases the provisional result to durable intake. Never replays input.
    pub fn finalize(&mut self, session: WorkerSessionId, revision: u64, payload: &[u8]) -> bool {
        let Some((mut source, observation)) = self.awaiting_final.remove(&session) else {
            // ⚠️ ASKED AND NEVER COMPLETED — THE ONE CASE THAT USED TO BE SILENT.
            //
            // Claude Code 2.1.270 emits no `PostToolUse` for an AskUserQuestion
            // answered with typed free text. Measured with every refusal gate
            // instrumented: nothing arrived at all. So the operator answers,
            // nothing is captured, the item stays up and says nothing — the
            // complaint this whole bridge exists to end, in the input mode a
            // person reaches for when the offered options do not fit.
            //
            // The trace is exact: a pending REQUEST for this session whose
            // invocation matches the batch now being finalised, with no
            // completion ever recorded between them. Anything else is left
            // alone.
            //
            // ⚠️ A CANCELLED INTERVIEW MAY LEAVE THE SAME TRACE, so the
            // evidence says only that nothing completed. It carries the
            // questions, so the operator can be told WHICH item is affected,
            // and no answers, because none exist. It can never resolve
            // anything: only ExactBatch does.
            self.report_never_completed(session, revision, payload);
            return false;
        };
        if self.ready.len() == MAX_READY {
            return false;
        }
        // ⚠️ AN ANSWER THE FINAL BATCH DOES NOT CONFIRM IS HANDED ON
        // UNCONFIRMED, NOT DROPPED. Dropping it was silent: the operator had
        // answered, and the card neither closed nor said why. Without
        // ExactBatch it can never resolve anything. It lets the card say an
        // answer was seen and could not be confirmed.
        let confirmed =
            source.selection_revision == revision && observation.matches_final_batch(payload);
        if confirmed {
            source.final_result = Some(swarm_engine_types::NativeInterviewFinalResult::ExactBatch);
        }
        self.ready.push_back(source);
        confirmed
    }

    /// Retains evidence that an interview was asked and never answered.
    ///
    /// Only when the batch being finalised is the SAME invocation as a pending
    /// request for this session. A batch for anything else is ordinary traffic
    /// — `PostToolBatch` carries no tool matcher and fires after every tool call
    /// — and must produce nothing.
    fn report_never_completed(&mut self, session: WorkerSessionId, revision: u64, payload: &[u8]) {
        let Some(pending) = self.pending.get(&session) else {
            return;
        };
        if !crate::provider_interview::final_batch_answers_invocation(
            payload,
            pending.observation.conversation,
            &pending.observation.tool_use_id,
        ) {
            return;
        }
        // Its batch has arrived, so the request is over whether or not it can
        // be reported. Kept, a refused request outlived its interview.
        let pending = self
            .pending
            .remove(&session)
            .expect("pending invocation exists");
        if pending.selection_revision != revision || self.ready.len() == MAX_READY {
            return;
        }
        self.ready.push_back(NativeInterviewEvidence {
            final_result: Some(swarm_engine_types::NativeInterviewFinalResult::NeverCompleted),
            id: OperatorSubmissionId::new(),
            session_id: session,
            conversation: pending.observation.conversation,
            selection_revision: revision,
            tool_use_id: pending.observation.tool_use_id.clone(),
            devices: pending.devices,
            first_write_sequence: pending.first_write_sequence.unwrap_or_default(),
            submit_sequence: pending.submit_sequence.unwrap_or_default(),
            questions: pending.observation.questions().to_vec(),
            answers: std::collections::BTreeMap::new(),
            notes: std::collections::BTreeMap::new(),
        });
    }

    #[cfg(test)]
    fn observe(
        &mut self,
        session_id: WorkerSessionId,
        observation: NativeInterviewObservation,
    ) -> bool {
        let final_batch = tests::final_batch(&observation);
        let completed = observation.phase == NativeInterviewPhase::Completed;
        let accepted = self.observe_at_revision(session_id, 1, observation);
        if accepted && completed && self.awaiting_final.contains_key(&session_id) {
            self.finalize(session_id, 1, &final_batch)
        } else {
            accepted
        }
    }

    /// `controlled` is supplied only by the registry's successful v4 input path,
    /// never from wire provenance or an agent-provided actor label.
    pub fn record_write(&mut self, entry: &TerminalWriteAuditEntry, controlled: bool) {
        self.hand_on_unconfirmed(entry.session_id);
        if let Some(prepared) = self.prepared.get_mut(&entry.session_id) {
            prepared.input_changed = true;
        }
        let Some(pending) = self.pending.get_mut(&entry.session_id) else {
            return;
        };
        if pending.tainted {
            return;
        }
        let TerminalWriteActor::Operator {
            device_id: Some(device),
        } = entry.actor
        else {
            pending.tainted = true;
            return;
        };
        if !controlled
            || entry.result != TerminalWriteResult::Acknowledged
            || entry.input_kind == TerminalInputKind::Interrupt
            || entry.sequence == u64::MAX
            || pending
                .last_write_sequence
                .is_some_and(|last| entry.sequence <= last)
        {
            pending.tainted = true;
            return;
        }
        if !pending.devices.contains(&device) {
            if pending.devices.len() == MAX_DEVICES {
                pending.tainted = true;
                return;
            }
            pending.devices.push(device);
        }
        pending.first_write_sequence.get_or_insert(entry.sequence);
        pending.last_write_sequence = Some(entry.sequence);
        if entry.input_kind == TerminalInputKind::Submit {
            pending.submit_sequence = Some(entry.sequence);
        }
    }

    pub fn invalidate_pending(&mut self, session: WorkerSessionId) {
        self.hand_on_unconfirmed(session);
        self.prepared.remove(&session);
        self.pending.remove(&session);
    }

    /// A payload for this session could not be read as an interview.
    ///
    /// ⚠️ THE ANSWER TO THE PENDING REQUEST IS TAINTED, NOT FORGOTTEN. Tainted,
    /// it can never complete, which is all forgetting it achieved. Kept, the
    /// final batch for the same invocation reports it as never completed, so
    /// the card says Swarm captured nothing. Forgotten, an answer Swarm could
    /// not read left the card lit and silent.
    ///
    /// Only that answer. Anything else unreadable, such as a subagent's batch,
    /// says nothing about the request, so it is invalidated as before rather
    /// than reported as an answer that failed.
    pub fn refuse_unreadable(&mut self, session: WorkerSessionId, payload: &[u8]) {
        let answers_pending = self.pending.get(&session).is_some_and(|pending| {
            crate::provider_interview::completion_names_invocation(
                payload,
                pending.observation.conversation,
                &pending.observation.tool_use_id,
            )
        });
        if !answers_pending {
            self.invalidate_pending(session);
            return;
        }
        self.prepared.remove(&session);
        if let Some(pending) = self.pending.get_mut(&session) {
            pending.tainted = true;
        }
    }

    /// An answer cut off from its final batch is passed on unconfirmed.
    ///
    /// Without `ExactBatch` it can never resolve anything. It lets the card say
    /// an answer was seen and could not be confirmed, where dropping it left
    /// the card lit and silent.
    fn hand_on_unconfirmed(&mut self, session: WorkerSessionId) {
        if let Some((source, _)) = self.awaiting_final.remove(&session)
            && self.ready.len() < MAX_READY
        {
            self.ready.push_back(source);
        }
    }

    pub fn retained(&self) -> Vec<NativeInterviewEvidence> {
        self.ready.iter().cloned().collect()
    }

    pub fn acknowledge(&mut self, id: OperatorSubmissionId) {
        self.ready.retain(|entry| entry.id != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read_claude_interview;
    use serde_json::json;

    pub(super) fn final_batch(observation: &NativeInterviewObservation) -> Vec<u8> {
        let clauses = observation
            .questions()
            .iter()
            .map(|q| {
                format!(
                    "\"{}\"=\"{}\"",
                    q.question,
                    observation
                        .answers()
                        .get(&q.question)
                        .map_or("", String::as_str)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        serde_json::to_vec(&json!({"hook_event_name":"PostToolBatch", "session_id":observation.conversation,
            "tool_calls":[{"tool_name":"AskUserQuestion", "tool_use_id":observation.tool_use_id,
            "tool_input":{"questions":observation.questions()},
            "tool_response":format!("Your questions have been answered: {clauses}. You can now continue with these answers in mind.")}]})).unwrap()
    }

    /// An interview asked and never answered is REPORTED, not forgotten.
    ///
    /// ⚠️ THE ONE CASE THAT USED TO BE SILENT. Claude Code 2.1.270 emits no
    /// `PostToolUse` for an `AskUserQuestion` answered with typed free text —
    /// measured on the operator's Hive with every refusal gate instrumented,
    /// and nothing arrived at all. So they answered, nothing was captured, and
    /// the item stayed up saying nothing: the complaint this bridge exists to
    /// end, in the input mode a person reaches for when the options do not fit.
    ///
    /// It carries the QUESTIONS so the operator can be told which item is
    /// affected, and NO ANSWERS because none exist. It can never resolve
    /// anything: only `ExactBatch` does.
    #[test]
    fn an_interview_asked_and_never_answered_is_reported_with_no_answer() {
        let mut capture = NativeInterviewCapture::default();
        let session = WorkerSessionId::new();
        let requested = observation(false, "toolu_one");
        capture.observe_at_revision(session, 1, requested.clone());
        capture.record_write(&input(session, 1), true);

        // The completion never arrives. The batch for that same invocation does.
        let batch = final_batch(&observation(true, "toolu_one"));
        assert!(!capture.finalize(session, 1, &batch), "nothing may resolve");

        let retained = capture.retained();
        assert_eq!(retained.len(), 1, "the operator must be told");
        assert_eq!(
            retained[0].final_result,
            Some(swarm_engine_types::NativeInterviewFinalResult::NeverCompleted)
        );
        assert!(retained[0].answers.is_empty(), "no answer was captured");
        // Compared, never printed: NativeInterviewQuestion withholds Debug on
        // purpose because it carries the operator's own words.
        assert!(
            retained[0].questions == requested.questions(),
            "the questions name which item is affected"
        );
    }

    /// ⚠️ AND ORDINARY TRAFFIC MUST PRODUCE NOTHING.
    ///
    /// `PostToolBatch` carries no tool matcher — a batch is not one tool — so it
    /// fires after EVERY tool call. If a batch for some unrelated invocation
    /// counted as "the interview never completed", every worker would generate
    /// a stream of false notices, which is worse than the silence it replaces.
    #[test]
    fn a_batch_for_another_invocation_reports_nothing() {
        let mut capture = NativeInterviewCapture::default();
        let session = WorkerSessionId::new();
        capture.observe_at_revision(session, 1, observation(false, "toolu_one"));
        capture.record_write(&input(session, 1), true);

        // A batch for a DIFFERENT invocation: ordinary traffic.
        let unrelated = final_batch(&observation(true, "toolu_other"));
        assert!(!capture.finalize(session, 1, &unrelated));
        assert!(
            capture.retained().is_empty(),
            "an unrelated batch must not be read as an abandoned interview"
        );

        // And a batch at a revision the request did not belong to.
        let batch = final_batch(&observation(true, "toolu_one"));
        assert!(!capture.finalize(session, 2, &batch));
        assert!(
            capture.retained().is_empty(),
            "a moved selection must not report"
        );
    }

    /// Only the exact final batch confirms an answer. Every other ending hands
    /// it on unconfirmed, so the card can say so; none of them resolves anything.
    #[test]
    fn an_answer_is_confirmed_only_by_its_exact_final_output() {
        for mode in 0..6 {
            let mut capture = NativeInterviewCapture::default();
            let session = WorkerSessionId::new();
            capture.observe_at_revision(session, 1, observation(false, "toolu_one"));
            capture.record_write(&input(session, 1), true);
            let completed = observation(true, "toolu_one");
            let mut batch = final_batch(&completed);
            assert!(capture.observe_at_revision(session, 1, completed));
            assert!(capture.retained().is_empty());
            match mode {
                // The batch disagrees with the answer.
                1 => {
                    batch = String::from_utf8(batch)
                        .unwrap()
                        .replace("Amber", "Blue")
                        .into_bytes();
                }
                // Input, a lost session, a payload it cannot read, or the next
                // question arrives before the batch does.
                2 => capture.record_write(&input(session, 2), true),
                3 => capture.invalidate_pending(session),
                4 => capture.refuse_unreadable(session, b"unsupported"),
                5 => {
                    capture.observe_at_revision(session, 1, observation(false, "toolu_two"));
                }
                _ => {}
            }
            assert_eq!(capture.finalize(session, 1, &batch), mode == 0);
            let retained = capture.retained();
            assert_eq!(retained.len(), 1, "mode {mode}");
            assert_eq!(
                retained[0].final_result,
                (mode == 0).then_some(swarm_engine_types::NativeInterviewFinalResult::ExactBatch),
                "mode {mode}"
            );
            assert_eq!(retained[0].answers["Which fictional jar?"], "Amber");
        }
    }

    /// A refused answer still reaches its card. Its request stays, tainted, so
    /// it can never complete, and the batch for the same invocation reports it
    /// as never completed.
    #[test]
    fn a_refused_answer_is_reported_by_its_final_batch() {
        for mode in 0..3 {
            let mut capture = NativeInterviewCapture::default();
            let session = WorkerSessionId::new();
            capture.observe_at_revision(session, 1, observation(false, "toolu_one"));
            match mode {
                // Nothing typed.
                0 => {}
                // Typed after the submit.
                1 => {
                    capture.record_write(&input(session, 1), true);
                    let mut navigation = input(session, 2);
                    navigation.input_kind = TerminalInputKind::Navigation;
                    capture.record_write(&navigation, true);
                }
                // A completion that could not be read.
                _ => {
                    capture.record_write(&input(session, 1), true);
                    capture.refuse_unreadable(session, &unreadable_answer("toolu_one"));
                }
            }
            let completed = observation(true, "toolu_one");
            let batch = final_batch(&completed);
            assert!(!capture.observe_at_revision(session, 1, completed.clone()));
            // Typing afterwards cannot make a retry of it complete.
            capture.record_write(&input(session, 9), true);
            assert!(
                !capture.observe_at_revision(session, 1, completed),
                "mode {mode}: a retry cannot complete it"
            );

            assert!(!capture.finalize(session, 1, &batch));
            let retained = capture.retained();
            assert_eq!(retained.len(), 1, "mode {mode}");
            assert_eq!(
                retained[0].final_result,
                Some(swarm_engine_types::NativeInterviewFinalResult::NeverCompleted)
            );
            assert!(retained[0].answers.is_empty());
            assert!(retained[0].is_valid(), "mode {mode}: intake must admit it");
        }
    }

    /// ⚠️ ONLY THE ANSWER ITSELF COUNTS AS A REFUSED ANSWER. A subagent's batch
    /// reaches the same hook and cannot be read as an interview; taken for a
    /// refusal, it would tell the operator an answer failed when none had.
    #[test]
    fn other_traffic_it_cannot_read_reports_no_failed_answer() {
        for other in [
            br#"{"hook_event_name":"PostToolBatch","session_id":"00000000-0000-0000-0000-000000000001","agent_id":"agent_1","tool_calls":[]}"#.to_vec(),
            unreadable_answer("toolu_other"),
        ] {
            let mut capture = NativeInterviewCapture::default();
            let session = WorkerSessionId::new();
            capture.observe_at_revision(session, 1, observation(false, "toolu_one"));
            capture.record_write(&input(session, 1), true);
            capture.refuse_unreadable(session, &other);

            let batch = final_batch(&observation(true, "toolu_one"));
            assert!(!capture.finalize(session, 1, &batch));
            assert!(capture.retained().is_empty());
        }
    }

    /// Its batch ends a request even when it cannot be reported, so a refused
    /// request never outlives its interview.
    #[test]
    fn a_batch_ends_its_request_even_when_it_cannot_report_it() {
        let mut capture = NativeInterviewCapture::default();
        let session = WorkerSessionId::new();
        capture.observe_at_revision(session, 1, observation(false, "toolu_one"));
        assert!(!capture.observe_at_revision(session, 1, observation(true, "toolu_one")));
        let batch = final_batch(&observation(true, "toolu_one"));
        assert!(!capture.finalize(session, 2, &batch));
        assert!(
            capture.retained().is_empty(),
            "a moved selection must not report"
        );
        assert!(capture.pending.is_empty());
    }

    /// An answer to `id` carrying an annotation the parser refuses.
    fn unreadable_answer(id: &str) -> Vec<u8> {
        let mut event = interview_event(true, id, "Jar");
        event["tool_response"]["annotations"] = json!({"Which fictional jar?":{"notes":"  "}});
        let bytes = serde_json::to_vec(&event).unwrap();
        assert!(read_claude_interview(&bytes).is_none());
        bytes
    }

    fn observation(completed: bool, id: &str) -> NativeInterviewObservation {
        observation_with_header(completed, id, "Jar")
    }

    fn observation_with_header(
        completed: bool,
        id: &str,
        header: &str,
    ) -> NativeInterviewObservation {
        let event = interview_event(completed, id, header);
        read_claude_interview(&serde_json::to_vec(&event).unwrap()).unwrap()
    }

    fn interview_event(completed: bool, id: &str, header: &str) -> serde_json::Value {
        let questions = json!([{"question":"Which fictional jar?","header":header,
            "options":[{"label":"Amber"},{"label":"Blue"}]}]);
        let mut event = json!({"session_id":"00000000-0000-0000-0000-000000000001",
            "tool_use_id":id, "tool_name":"AskUserQuestion", "tool_input":{"questions":questions},
            "hook_event_name":if completed {"PostToolUse"} else {"PreToolUse"}});
        if completed {
            event["tool_response"] = json!({"questions":questions,
            "answers":{"Which fictional jar?":"Amber"}});
        }
        event
    }

    fn input(session_id: WorkerSessionId, sequence: u64) -> TerminalWriteAuditEntry {
        TerminalWriteAuditEntry {
            sequence,
            session_id,
            actor: TerminalWriteActor::Operator {
                device_id: Some(PresenceDeviceId::new()),
            },
            input_kind: TerminalInputKind::Submit,
            byte_count: 1,
            result: TerminalWriteResult::Acknowledged,
            occurred_at: 0,
        }
    }

    #[test]
    fn captured_result_survives_reads_until_exact_id_acknowledgement() {
        let mut capture = NativeInterviewCapture::default();
        let session = WorkerSessionId::new();
        assert!(capture.observe(session, observation(false, "toolu_one")));
        capture.record_write(&input(session, 1), true);
        assert!(capture.observe(session, observation(true, "toolu_one")));
        let first = capture.retained();
        assert_eq!(first.len(), 1);
        assert_eq!(capture.retained()[0].id, first[0].id);
        assert!(capture.observe(session, observation(true, "toolu_one")));
        assert_eq!(capture.retained().len(), 1);
        capture.invalidate_pending(session);
        assert_eq!(capture.retained().len(), 1);
        capture.acknowledge(OperatorSubmissionId::new());
        assert_eq!(capture.retained().len(), 1);
        capture.acknowledge(first[0].id);
        capture.acknowledge(first[0].id);
        assert!(capture.retained().is_empty());
        assert!(!capture.observe(session, observation(true, "toolu_one")));
        assert!(!format!("{:?}", first[0]).contains("Amber"));
    }

    #[test]
    fn no_input_uncontrolled_labels_automation_and_uncertainty_cannot_become_answers() {
        for mode in 0..6 {
            let mut capture = NativeInterviewCapture::default();
            let session = WorkerSessionId::new();
            capture.observe(session, observation(false, "toolu_one"));
            let mut write = input(session, 1);
            match mode {
                2 => write.actor = TerminalWriteActor::SwarmCoordination,
                3 => write.result = TerminalWriteResult::Rejected,
                4 => write.input_kind = TerminalInputKind::Interrupt,
                5 => write.input_kind = TerminalInputKind::Navigation,
                _ => {}
            }
            if mode != 0 {
                capture.record_write(&write, mode != 1);
            }
            assert!(
                !capture.observe(session, observation(true, "toolu_one")),
                "mode {mode}"
            );
            assert!(capture.retained().is_empty());
        }
    }

    #[test]
    fn duplicate_request_cannot_erase_mixed_input_and_old_result_cannot_take_new_input() {
        let mut capture = NativeInterviewCapture::default();
        let session = WorkerSessionId::new();
        capture.observe(session, observation(false, "toolu_one"));
        capture.record_write(&input(session, 1), false);
        capture.observe(session, observation(false, "toolu_one"));
        capture.record_write(&input(session, 2), true);
        assert!(!capture.observe(session, observation(true, "toolu_one")));
        capture.observe(session, observation(false, "toolu_two"));
        capture.record_write(&input(session, 3), true);
        assert!(!capture.observe(session, observation(true, "toolu_one")));
        assert!(capture.observe(session, observation(true, "toolu_two")));
    }

    #[test]
    fn changed_request_retry_cannot_reset_the_same_invocation_input_evidence() {
        for contaminated in [false, true] {
            let mut capture = NativeInterviewCapture::default();
            let session = WorkerSessionId::new();
            let original = observation(false, "toolu_one");
            let ticket = capture.prepare(session, 1, original.clone()).unwrap();
            assert!(capture.begin_prepared(session, 1, ticket, original.clone()));
            capture.record_write(&input(session, 1), !contaminated);

            let changed = observation_with_header(false, "toolu_one", "Changed");
            let changed_ticket = capture.prepare(session, 1, changed.clone()).unwrap();
            assert!(!capture.begin_prepared(session, 1, changed_ticket, changed));
            let retry = capture.prepare(session, 1, original.clone()).unwrap();
            assert!(capture.begin_prepared(session, 1, retry, original));
            capture.record_write(&input(session, 2), true);
            assert!(!capture.observe(session, observation(true, "toolu_one")));
            assert!(capture.retained().is_empty());

            // A new invocation is independent; recovery never replays old input.
            let next = observation(false, "toolu_two");
            let ticket = capture.prepare(session, 1, next.clone()).unwrap();
            assert!(capture.begin_prepared(session, 1, ticket, next));
            capture.record_write(&input(session, 3), true);
            assert!(capture.observe(session, observation(true, "toolu_two")));
            assert_eq!(capture.retained().len(), 1);
        }
    }

    #[test]
    fn bounded_device_handoff_is_allowed_but_input_after_submit_is_not_a_receipt() {
        let mut capture = NativeInterviewCapture::default();
        let session = WorkerSessionId::new();
        capture.observe(session, observation(false, "toolu_one"));
        let mut navigation = input(session, 1);
        navigation.input_kind = TerminalInputKind::Navigation;
        capture.record_write(&navigation, true);
        capture.record_write(&input(session, 2), true);
        assert!(capture.observe(session, observation(true, "toolu_one")));
        assert_eq!(capture.retained()[0].devices.len(), 2);
        capture.observe(session, observation(false, "toolu_two"));
        capture.record_write(&input(session, 3), true);
        navigation.sequence = 4;
        capture.record_write(&navigation, true);
        assert!(!capture.observe(session, observation(true, "toolu_two")));
    }

    #[test]
    fn capacity_refuses_capture_without_evicting_unacknowledged_evidence() {
        let mut capture = NativeInterviewCapture::default();
        for index in 0..MAX_READY {
            let session = WorkerSessionId::new();
            let id = format!("toolu_{index}");
            assert!(capture.observe(session, observation(false, &id)));
            capture.record_write(&input(session, 1), true);
            assert!(capture.observe(session, observation(true, &id)));
        }
        assert!(!capture.observe(WorkerSessionId::new(), observation(false, "toolu_full")));
        assert_eq!(capture.retained().len(), MAX_READY);
        let mut pending = NativeInterviewCapture::default();
        for _ in 0..MAX_PENDING {
            assert!(pending.observe(WorkerSessionId::new(), observation(false, "toolu_pending")));
        }
        assert!(!pending.observe(WorkerSessionId::new(), observation(false, "toolu_full")));
    }

    #[test]
    fn delayed_begin_cannot_claim_input_after_the_preparation_receipt() {
        let mut capture = NativeInterviewCapture::default();
        let session = WorkerSessionId::new();
        let request = observation(false, "toolu_one");
        let ticket = capture.prepare(session, 1, request.clone()).unwrap();
        capture.record_write(&input(session, 1), true);
        assert!(!capture.begin_prepared(session, 1, ticket, request));
        assert!(!capture.observe(session, observation(true, "toolu_one")));
        assert!(capture.retained().is_empty());
    }

    #[test]
    fn ticket_is_exact_and_retries_do_not_reset_admitted_or_prepared_input() {
        let mut capture = NativeInterviewCapture::default();
        let session = WorkerSessionId::new();
        let request = observation(false, "toolu_one");
        let ticket = capture.prepare(session, 1, request.clone()).unwrap();
        assert!(!capture.begin_prepared(session, 1, OperatorSubmissionId::new(), request.clone()));
        assert!(capture.begin_prepared(session, 1, ticket, request.clone()));
        capture.record_write(&input(session, 1), false);
        assert_eq!(capture.prepare(session, 1, request.clone()), Some(ticket));
        assert!(capture.begin_prepared(session, 1, ticket, request));
        capture.record_write(&input(session, 2), true);
        assert!(!capture.observe(session, observation(true, "toolu_one")));
    }
}

//! One engine-owned startup capability. No worker-level identity is sufficient.
use swarm_engine_types::{ProviderSessionStartKind, WorkerSessionId};

use crate::ProviderSessionStartObservation;

/// A secret minted by the engine for one process incarnation, never serialized
/// as part of public session summaries or included in debug output.
pub struct ProviderLifecycleGate {
    session: WorkerSessionId,
    capability: [u8; 32],
    revoked: bool,
    observation: Option<ProviderSessionStartObservation>,
    selection: Option<swarm_engine_types::ConversationSelection>,
    /// The conversation this process was launched to fork into (ADR 0160).
    expected_fork: Option<swarm_engine_types::ProviderConversationId>,
}

impl std::fmt::Debug for ProviderLifecycleGate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProviderLifecycleGate")
            .field("session", &self.session)
            .field("revoked", &self.revoked)
            .field("observed", &self.observation.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProviderLifecycleAcceptance {
    Accepted,
    Duplicate,
    IgnoredLifecycle,
    Denied,
    ConflictingStartup,
    ConversationChanged,
}

impl ProviderLifecycleGate {
    /// The owner must obtain this capability from secure OS entropy, not a
    /// conversation ID, timestamp, worker credential, or caller-supplied value.
    #[must_use]
    pub const fn new(session: WorkerSessionId, capability: [u8; 32]) -> Self {
        Self {
            session,
            capability,
            revoked: false,
            observation: None,
            selection: None,
            expected_fork: None,
        }
    }

    /// A process launched as a fork reports its startup as a fork, under the
    /// new conversation's id. Set when the process is created, from the
    /// arguments it was given, so it cannot race the report.
    #[must_use]
    pub const fn expecting_fork(
        mut self,
        conversation: swarm_engine_types::ProviderConversationId,
    ) -> Self {
        self.expected_fork = Some(conversation);
        self
    }

    /// Caller holds the engine session lifecycle lock and confirms it is live.
    /// One startup may settle; a retry cannot overwrite it with different facts.
    pub fn observe(
        &mut self,
        session: WorkerSessionId,
        capability: &[u8; 32],
        observation: ProviderSessionStartObservation,
    ) -> ProviderLifecycleAcceptance {
        if self.revoked
            || session != self.session
            || !matches_capability(&self.capability, capability)
        {
            return ProviderLifecycleAcceptance::Denied;
        }
        /*
          A FORK OR A COMPACT IS A CONVERSATION CHANGE, NOT NOISE.

          These two were dropped here as uninteresting lifecycle chatter. They
          are the opposite: both mint a NEW conversation id, and Claude reports
          it over this same authenticated capability. Discarding them left
          Swarm's saved marker pointing at the conversation the worker had
          ABANDONED, so every later start would resume the wrong thread and the
          drift card reported the worker's own work as a newer stranger.

          Measured on two workers: one resumed its pinned conversation, forked
          three seconds later, and did the next two hours of work in a
          conversation Swarm never recorded.

          They are handled as a SELECTION CHANGE rather than a startup. A
          startup settles identity once and a retry must not overwrite it with
          different facts — that rule is untouched below. A fork is the live
          session telling us where it went, which is what `ConversationChanged`
          already exists to carry.

          ⚠️ RESET (`/clear`) IS HERE TOO, ON THE OPERATOR'S ANSWER of
          2026-09-19, decision 01a0b8dc-3a73. It was excluded at first and that
          was wrong for the very case that produced the report: BOTH workers the
          operator saw had been CLEARED, not forked — `provider_lifecycle.rs:47`
          maps "clear" to Reset — so the fork fix alone left the symptom intact
          and the marker was only moved by hand.

          ⚠️ AND THE COST IS REAL, NOT HIDDEN: immediately after a clear the new
          conversation is EMPTY, so the marker briefly points at nothing and a
          resume taken right then starts blank. That is what clearing asked for.
          The alternative considered and rejected was advancing only once the new
          conversation has content, which this gate cannot see — SessionStart is
          always empty — and which would mean Swarm choosing a conversation on
          the operator's behalf, the thing ADR 0101 declines to do.
        */
        if matches!(
            observation.kind,
            ProviderSessionStartKind::Forked
                | ProviderSessionStartKind::Compacted
                | ProviderSessionStartKind::Reset
        ) {
            return match self.selection.as_mut() {
                // ⚠️ THE ONE FORK THAT IS A STARTUP (ADR 0160): the one this
                // process was launched as, into the id Swarm chose for it.
                // Claude reports such a start as source "fork", not "startup"
                // or "resume", and it is the only startup that process will
                // ever report. Any other fork before startup settles still
                // establishes nothing.
                None if observation.kind == ProviderSessionStartKind::Forked
                    && self.expected_fork == Some(observation.conversation) =>
                {
                    self.settle(observation)
                }
                // Before any startup has settled there is nothing to move, and
                // a fork cannot establish identity on its own.
                None => ProviderLifecycleAcceptance::IgnoredLifecycle,
                Some(selection) => {
                    if selection.switch(observation.conversation).is_some() {
                        ProviderLifecycleAcceptance::ConversationChanged
                    } else {
                        // Already there. Reporting it twice changes nothing.
                        ProviderLifecycleAcceptance::Duplicate
                    }
                }
            };
        }
        if !matches!(
            observation.kind,
            ProviderSessionStartKind::New | ProviderSessionStartKind::Resumed
        ) {
            return ProviderLifecycleAcceptance::IgnoredLifecycle;
        }
        if observation.kind == ProviderSessionStartKind::Resumed
            && let Some(selection) = self.selection.as_mut()
            && selection
                .complete_resume(observation.conversation)
                .is_some()
        {
            return ProviderLifecycleAcceptance::ConversationChanged;
        }
        match self.observation {
            Some(_)
                if self.selection.as_ref().is_some_and(|selection| {
                    selection.current().conversation == observation.conversation
                }) =>
            {
                ProviderLifecycleAcceptance::Duplicate
            }
            Some(_) => ProviderLifecycleAcceptance::ConflictingStartup,
            None => self.settle(observation),
        }
    }

    fn settle(
        &mut self,
        observation: ProviderSessionStartObservation,
    ) -> ProviderLifecycleAcceptance {
        self.observation = Some(observation);
        self.selection = Some(swarm_engine_types::ConversationSelection::new(
            observation.conversation,
        ));
        ProviderLifecycleAcceptance::Accepted
    }

    /// Called only for an authenticated provider SessionEnd(reason=resume).
    /// The process owner must apply the same live-child check as startup reports.
    pub fn begin_resume(
        &mut self,
        session: WorkerSessionId,
        capability: &[u8; 32],
        previous: swarm_engine_types::ProviderConversationId,
    ) -> bool {
        if self.revoked
            || session != self.session
            || !matches_capability(&self.capability, capability)
        {
            return false;
        }
        self.selection
            .as_mut()
            .is_some_and(|selection| selection.begin_resume(previous))
    }

    #[must_use]
    pub fn selection(&self) -> Option<swarm_engine_types::ProviderConversationSelection> {
        self.selection
            .as_ref()
            .map(swarm_engine_types::ConversationSelection::current)
    }

    /// The trusted engine owner orders an explicit operator default choice.
    /// Before initial evidence, revision zero fences no interactive transitions.
    pub fn fence_selection(&mut self) -> Option<u64> {
        if self.revoked {
            return None;
        }
        self.selection
            .as_mut()
            .map_or(Some(0), swarm_engine_types::ConversationSelection::fence)
    }

    pub fn revoke(&mut self) {
        self.revoked = true;
        self.capability.fill(0);
    }

    /// Authenticates one provider incarnation, never a durable worker token.
    #[must_use]
    pub fn authenticates(&self, session: WorkerSessionId, capability: &[u8; 32]) -> bool {
        !self.revoked && session == self.session && matches_capability(&self.capability, capability)
    }

    #[must_use]
    pub fn is_current_conversation(
        &self,
        conversation: swarm_engine_types::ProviderConversationId,
    ) -> bool {
        !self.revoked
            && self.selection.as_ref().is_some_and(|selection| {
                !selection.resume_pending() && selection.current().conversation == conversation
            })
    }

    #[must_use]
    pub const fn observation(&self) -> Option<ProviderSessionStartObservation> {
        self.observation
    }
}

fn matches_capability(expected: &[u8; 32], supplied: &[u8; 32]) -> bool {
    // Inspect every byte rather than returning the index of the first mismatch.
    // This is not a claim of compiler-guaranteed constant-time cryptography.
    expected
        .iter()
        .zip(supplied)
        .fold(0_u8, |difference, (a, b)| difference | (a ^ b))
        == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use swarm_engine_types::ProviderConversationId;

    fn forked(conversation: ProviderConversationId) -> ProviderSessionStartObservation {
        ProviderSessionStartObservation {
            conversation,
            kind: ProviderSessionStartKind::Forked,
        }
    }

    /// Claude launched with `--fork-session` reports source "fork" under the
    /// new id, and nothing else, so without this the start would never settle.
    #[test]
    fn the_fork_a_process_was_launched_as_is_its_startup() {
        let session = WorkerSessionId::new();
        let into = ProviderConversationId::new();
        let mut gate = ProviderLifecycleGate::new(session, [7; 32]).expecting_fork(into);

        assert_eq!(
            gate.observe(session, &[7; 32], forked(into)),
            ProviderLifecycleAcceptance::Accepted
        );
        assert_eq!(gate.observation(), Some(forked(into)));
        assert_eq!(gate.selection().unwrap().conversation, into);
        assert_eq!(gate.selection().unwrap().revision, 1);
        assert_eq!(
            gate.observe(session, &[7; 32], forked(into)),
            ProviderLifecycleAcceptance::Duplicate
        );
    }

    /// Only the id Swarm launched the fork into establishes anything, and only
    /// with the process's own capability.
    #[test]
    fn no_other_fork_establishes_a_startup() {
        let session = WorkerSessionId::new();
        let into = ProviderConversationId::new();

        let mut expecting = ProviderLifecycleGate::new(session, [7; 32]).expecting_fork(into);
        assert_eq!(
            expecting.observe(session, &[7; 32], forked(ProviderConversationId::new())),
            ProviderLifecycleAcceptance::IgnoredLifecycle
        );
        assert_eq!(
            expecting.observe(session, &[8; 32], forked(into)),
            ProviderLifecycleAcceptance::Denied
        );
        assert_eq!(expecting.observation(), None);

        let mut not_launched_as_a_fork = ProviderLifecycleGate::new(session, [7; 32]);
        assert_eq!(
            not_launched_as_a_fork.observe(session, &[7; 32], forked(into)),
            ProviderLifecycleAcceptance::IgnoredLifecycle
        );
        assert_eq!(not_launched_as_a_fork.observation(), None);
    }

    /// After the fork settled, a later fork moves the selection as any fork
    /// does; it does not replace the startup.
    #[test]
    fn a_later_fork_after_a_forked_startup_is_a_conversation_change() {
        let session = WorkerSessionId::new();
        let into = ProviderConversationId::new();
        let mut gate = ProviderLifecycleGate::new(session, [7; 32]).expecting_fork(into);
        gate.observe(session, &[7; 32], forked(into));

        let later = ProviderConversationId::new();
        assert_eq!(
            gate.observe(session, &[7; 32], forked(later)),
            ProviderLifecycleAcceptance::ConversationChanged
        );
        assert_eq!(gate.observation(), Some(forked(into)));
        assert_eq!(gate.selection().unwrap().conversation, later);
    }

    #[test]
    fn paired_interactive_resume_changes_selection_without_rewriting_startup() {
        let session = WorkerSessionId::new();
        let mut gate = ProviderLifecycleGate::new(session, [7; 32]);
        let first = ProviderSessionStartObservation {
            conversation: ProviderConversationId::new(),
            kind: ProviderSessionStartKind::Resumed,
        };
        assert!(!gate.begin_resume(session, &[7; 32], first.conversation));
        assert_eq!(
            gate.observe(session, &[7; 32], first),
            ProviderLifecycleAcceptance::Accepted
        );
        assert!(!gate.begin_resume(WorkerSessionId::new(), &[7; 32], first.conversation));
        assert!(!gate.begin_resume(session, &[8; 32], first.conversation));
        assert!(gate.begin_resume(session, &[7; 32], first.conversation));
        let next = ProviderSessionStartObservation {
            conversation: ProviderConversationId::new(),
            ..first
        };
        assert_eq!(
            gate.observe(session, &[7; 32], next),
            ProviderLifecycleAcceptance::ConversationChanged
        );
        assert_eq!(gate.observation(), Some(first));
        assert_eq!(gate.selection().unwrap().conversation, next.conversation);
        assert_eq!(gate.selection().unwrap().revision, 2);
        assert_eq!(
            gate.observe(session, &[7; 32], next),
            ProviderLifecycleAcceptance::Duplicate
        );
        assert_eq!(
            gate.observe(session, &[7; 32], first),
            ProviderLifecycleAcceptance::ConflictingStartup
        );
        gate.revoke();
        assert!(!gate.begin_resume(session, &[7; 32], next.conversation));
    }

    #[test]
    fn explicit_choice_fence_cancels_pending_resume_without_publishing_selection() {
        let session = WorkerSessionId::new();
        let mut gate = ProviderLifecycleGate::new(session, [7; 32]);
        assert_eq!(gate.fence_selection(), Some(0));
        let first = ProviderSessionStartObservation {
            conversation: ProviderConversationId::new(),
            kind: ProviderSessionStartKind::Resumed,
        };
        gate.observe(session, &[7; 32], first);
        assert!(gate.begin_resume(session, &[7; 32], first.conversation));
        assert_eq!(gate.fence_selection(), Some(2));
        assert_eq!(gate.selection().unwrap().revision, 1);
        let next = ProviderSessionStartObservation {
            conversation: ProviderConversationId::new(),
            ..first
        };
        assert_eq!(
            gate.observe(session, &[7; 32], next),
            ProviderLifecycleAcceptance::ConflictingStartup
        );
        assert!(gate.begin_resume(session, &[7; 32], first.conversation));
        assert_eq!(
            gate.observe(session, &[7; 32], next),
            ProviderLifecycleAcceptance::ConversationChanged
        );
        assert_eq!(gate.selection().unwrap().revision, 3);
        gate.revoke();
        assert_eq!(gate.fence_selection(), None);
    }

    #[test]
    fn only_current_capability_can_record_and_retries_cannot_rewrite_startup() {
        let session = WorkerSessionId::new();
        let mut gate = ProviderLifecycleGate::new(session, [7; 32]);
        let observation = ProviderSessionStartObservation {
            conversation: ProviderConversationId::new(),
            kind: ProviderSessionStartKind::Resumed,
        };
        assert_eq!(
            gate.observe(WorkerSessionId::new(), &[7; 32], observation),
            ProviderLifecycleAcceptance::Denied
        );
        for index in 0..32 {
            let mut wrong = [7; 32];
            wrong[index] = 8;
            assert_eq!(
                gate.observe(session, &wrong, observation),
                ProviderLifecycleAcceptance::Denied
            );
        }
        assert_eq!(gate.observation(), None);
        assert_eq!(
            gate.observe(session, &[7; 32], observation),
            ProviderLifecycleAcceptance::Accepted
        );
        assert_eq!(
            gate.observe(session, &[7; 32], observation),
            ProviderLifecycleAcceptance::Duplicate
        );
        let changed = ProviderSessionStartObservation {
            conversation: ProviderConversationId::new(),
            ..observation
        };
        assert_eq!(
            gate.observe(session, &[7; 32], changed),
            ProviderLifecycleAcceptance::ConflictingStartup
        );
        assert_eq!(gate.observation(), Some(observation));
        gate.revoke();
        assert_eq!(
            gate.observe(session, &[7; 32], observation),
            ProviderLifecycleAcceptance::Denied
        );
        assert_eq!(
            gate.observe(session, &[0; 32], observation),
            ProviderLifecycleAcceptance::Denied
        );
        assert!(!format!("{gate:?}").contains("capability"));
    }

    #[test]
    fn unrelated_events_do_not_consume_the_startup_capability() {
        let session = WorkerSessionId::new();
        let mut gate = ProviderLifecycleGate::new(session, [9; 32]);
        for kind in [
            ProviderSessionStartKind::Reset,
            ProviderSessionStartKind::Compacted,
            ProviderSessionStartKind::Forked,
            ProviderSessionStartKind::Unknown,
        ] {
            let observation = ProviderSessionStartObservation {
                conversation: ProviderConversationId::new(),
                kind,
            };
            assert_eq!(
                gate.observe(session, &[9; 32], observation),
                ProviderLifecycleAcceptance::IgnoredLifecycle
            );
            assert_eq!(gate.observation(), None);
        }
    }

    #[test]
    fn a_fork_after_startup_moves_the_selection_to_the_new_conversation() {
        // THE DEFECT THIS CLOSES. Claude forks, reports a SessionStart carrying
        // a NEW conversation id, and the gate used to drop it as uninteresting
        // lifecycle chatter. The worker then did all its work in a conversation
        // Swarm had never recorded, the saved marker stayed on the abandoned
        // one, and the drift card reported the worker's own work as newer.
        let session = WorkerSessionId::new();
        let started = ProviderConversationId::new();
        let forked = ProviderConversationId::new();
        let mut gate = ProviderLifecycleGate::new(session, [9; 32]);
        assert_eq!(
            gate.observe(
                session,
                &[9; 32],
                ProviderSessionStartObservation {
                    conversation: started,
                    kind: ProviderSessionStartKind::New,
                },
            ),
            ProviderLifecycleAcceptance::Accepted
        );
        assert_eq!(
            gate.observe(
                session,
                &[9; 32],
                ProviderSessionStartObservation {
                    conversation: forked,
                    kind: ProviderSessionStartKind::Forked,
                },
            ),
            ProviderLifecycleAcceptance::ConversationChanged
        );
        let selection = gate.selection().expect("a settled startup has a selection");
        assert_eq!(selection.conversation, forked);
        // The revision MUST exceed 1: the persistence path that advances the
        // saved marker refuses anything at revision 1 or below, so without this
        // the gate would move and the marker still would not.
        assert!(selection.revision > 1);
    }

    /// ⚠️ THE CASE THAT ACTUALLY PRODUCED THE OPERATOR'S REPORT, and the one
    /// the fork fix did NOT cover. Both workers they saw had been CLEARED, not
    /// forked: `provider_lifecycle.rs:47` maps "clear" to Reset, which this
    /// branch originally excluded. So the marker stayed on the abandoned thread
    /// and was only moved by hand.
    ///
    /// Measured: Sculpt Studio resumed its pinned conversation, cleared three
    /// seconds in, and then did 89 user and 159 assistant turns of real work in
    /// a conversation Swarm never recorded.
    ///
    /// Operator's answer, decision 01a0b8dc-3a73, 2026-09-19: the marker follows
    /// the clear immediately. The empty-conversation cost is accepted and named
    /// beside the branch.
    #[test]
    fn a_clear_after_startup_moves_the_selection_like_a_fork() {
        let session = WorkerSessionId::new();
        let started = ProviderConversationId::new();
        let cleared = ProviderConversationId::new();
        let mut gate = ProviderLifecycleGate::new(session, [9; 32]);
        assert_eq!(
            gate.observe(
                session,
                &[9; 32],
                ProviderSessionStartObservation {
                    conversation: started,
                    kind: ProviderSessionStartKind::New,
                },
            ),
            ProviderLifecycleAcceptance::Accepted
        );
        assert_eq!(
            gate.observe(
                session,
                &[9; 32],
                ProviderSessionStartObservation {
                    conversation: cleared,
                    kind: ProviderSessionStartKind::Reset,
                },
            ),
            ProviderLifecycleAcceptance::ConversationChanged
        );
        let selection = gate.selection().expect("a settled startup has a selection");
        assert_eq!(selection.conversation, cleared);
        // Same bound as the fork case: the persistence path refuses revision 1
        // or below, so the gate moving is not enough on its own.
        assert!(selection.revision > 1);
    }

    /// A clear reported twice does not advance the revision again — the same
    /// idempotence the fork case has, asserted separately because Reset reaches
    /// the branch by a different arm of the match.
    #[test]
    fn a_clear_reported_twice_does_not_advance_the_revision_again() {
        let session = WorkerSessionId::new();
        let started = ProviderConversationId::new();
        let cleared = ProviderConversationId::new();
        let mut gate = ProviderLifecycleGate::new(session, [9; 32]);
        gate.observe(
            session,
            &[9; 32],
            ProviderSessionStartObservation {
                conversation: started,
                kind: ProviderSessionStartKind::New,
            },
        );
        gate.observe(
            session,
            &[9; 32],
            ProviderSessionStartObservation {
                conversation: cleared,
                kind: ProviderSessionStartKind::Reset,
            },
        );
        let first = gate.selection().expect("settled").revision;
        assert_eq!(
            gate.observe(
                session,
                &[9; 32],
                ProviderSessionStartObservation {
                    conversation: cleared,
                    kind: ProviderSessionStartKind::Reset,
                },
            ),
            ProviderLifecycleAcceptance::Duplicate
        );
        assert_eq!(
            gate.selection().expect("settled").revision,
            first,
            "reporting the same clear twice must not move the revision"
        );
    }

    #[test]
    fn a_compact_moves_the_selection_the_same_way_a_fork_does() {
        // Compacting also mints a new conversation id. It was dropped by the
        // same filter and for the same wrong reason.
        let session = WorkerSessionId::new();
        let started = ProviderConversationId::new();
        let compacted = ProviderConversationId::new();
        let mut gate = ProviderLifecycleGate::new(session, [9; 32]);
        gate.observe(
            session,
            &[9; 32],
            ProviderSessionStartObservation {
                conversation: started,
                kind: ProviderSessionStartKind::New,
            },
        );
        assert_eq!(
            gate.observe(
                session,
                &[9; 32],
                ProviderSessionStartObservation {
                    conversation: compacted,
                    kind: ProviderSessionStartKind::Compacted,
                },
            ),
            ProviderLifecycleAcceptance::ConversationChanged
        );
        assert_eq!(gate.selection().unwrap().conversation, compacted);
    }

    #[test]
    fn a_fork_reported_twice_does_not_advance_the_revision_again() {
        // The revision is what downstream reads as "something moved". A repeat
        // report must not manufacture a second move.
        let session = WorkerSessionId::new();
        let started = ProviderConversationId::new();
        let forked = ProviderConversationId::new();
        let mut gate = ProviderLifecycleGate::new(session, [9; 32]);
        gate.observe(
            session,
            &[9; 32],
            ProviderSessionStartObservation {
                conversation: started,
                kind: ProviderSessionStartKind::New,
            },
        );
        let fork = ProviderSessionStartObservation {
            conversation: forked,
            kind: ProviderSessionStartKind::Forked,
        };
        assert_eq!(
            gate.observe(session, &[9; 32], fork),
            ProviderLifecycleAcceptance::ConversationChanged
        );
        let after_first = gate.selection().unwrap().revision;
        assert_eq!(
            gate.observe(session, &[9; 32], fork),
            ProviderLifecycleAcceptance::Duplicate
        );
        assert_eq!(gate.selection().unwrap().revision, after_first);
    }

    #[test]
    fn a_fork_from_a_wrong_capability_is_still_denied() {
        // Accepting a new KIND must not widen who may report it.
        let session = WorkerSessionId::new();
        let mut gate = ProviderLifecycleGate::new(session, [9; 32]);
        gate.observe(
            session,
            &[9; 32],
            ProviderSessionStartObservation {
                conversation: ProviderConversationId::new(),
                kind: ProviderSessionStartKind::New,
            },
        );
        let before = gate.selection().unwrap().conversation;
        assert_eq!(
            gate.observe(
                session,
                &[1; 32],
                ProviderSessionStartObservation {
                    conversation: ProviderConversationId::new(),
                    kind: ProviderSessionStartKind::Forked,
                },
            ),
            ProviderLifecycleAcceptance::Denied
        );
        assert_eq!(gate.selection().unwrap().conversation, before);
    }
}

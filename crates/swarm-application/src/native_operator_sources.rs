//! Durable source acknowledgement is separate from operator authority.
use crate::TaskService;
use swarm_domain::{MAX_NATIVE_INTERVIEW_BATCH, NativeInterviewEvidence, OperatorSubmissionId};
use swarm_persistence::NativeInterviewStoreError;

/// Only successful durable admission can create an acknowledgement receipt.
/// This proves storage, not provider consumption or permission to act.
#[derive(Debug)]
pub struct NativeSourceReceipt {
    id: OperatorSubmissionId,
}

impl NativeSourceReceipt {
    #[must_use]
    pub fn id(&self) -> OperatorSubmissionId {
        self.id
    }
}

#[derive(Debug, Default)]
pub struct NativeSourceAdmission {
    pub receipts: Vec<NativeSourceReceipt>,
    pub newly_stored: usize,
    pub refused: usize,
    pub storage_unavailable: bool,
}

impl TaskService {
    /// The caller must obtain these sources from the trusted local engine, never
    /// an agent or browser payload. Exact retries produce the same acknowledgement
    /// identity without manufacturing a statement, decision or another delivery.
    /// A rejected source cannot starve valid siblings; storage failure stops this
    /// pass and leaves every unsaved source in the engine for subsequent recovery.
    #[must_use]
    pub fn retain_native_sources(
        &self,
        entries: &[NativeInterviewEvidence],
        now: i64,
    ) -> NativeSourceAdmission {
        let mut result = NativeSourceAdmission::default();
        if entries.len() > MAX_NATIVE_INTERVIEW_BATCH {
            result.refused = entries.len();
            return result;
        }
        for source in entries {
            match self.store.record_native_interview(source, now) {
                Ok(created) => {
                    result.newly_stored += usize::from(created);
                    result.receipts.push(NativeSourceReceipt { id: source.id });
                }
                Err(NativeInterviewStoreError::Invalid | NativeInterviewStoreError::Conflict) => {
                    result.refused += 1;
                }
                Err(_) => {
                    result.storage_unavailable = true;
                    break;
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swarm_domain::{
        NativeInterviewOption, NativeInterviewQuestion, PresenceDeviceId, ProviderConversationId,
        WorkerSessionId,
    };
    use swarm_persistence::TaskStore;

    fn fixture(store: &TaskStore) -> NativeInterviewEvidence {
        let worker = store.ensure_queen("/fictional").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        NativeInterviewEvidence {
            final_result: None,
            id: OperatorSubmissionId::new(),
            session_id: session,
            conversation: ProviderConversationId::new(),
            selection_revision: 1,
            tool_use_id: "toolu_fictional".into(),
            devices: vec![PresenceDeviceId::new()],
            first_write_sequence: 1,
            submit_sequence: 2,
            questions: vec![NativeInterviewQuestion {
                header: "Jar".into(),
                question: "Which jar?".into(),
                options: vec![
                    NativeInterviewOption {
                        label: "Amber".into(),
                        description: "Keep closed".into(),
                    },
                    NativeInterviewOption {
                        label: "Blue".into(),
                        description: "Do not move".into(),
                    },
                ],
                multi_select: false,
            }],
            answers: [("Which jar?".into(), "Amber".into())].into(),
            notes: std::collections::BTreeMap::new(),
        }
    }

    /// Builds a pending decision whose questions match the captured source
    /// exactly, which is the only shape the bridge will act on.
    fn pending_decision(
        store: &TaskStore,
        source: &NativeInterviewEvidence,
    ) -> swarm_domain::DecisionRequestId {
        let _ = source;
        pending_decision_asking(
            store,
            &swarm_domain::DecisionQuestion {
                header: "Jar".into(),
                question: "Which jar?".into(),
                options: vec!["Amber".into(), "Blue".into()],
                option_descriptions: [
                    ("Amber".to_owned(), "Keep closed".to_owned()),
                    ("Blue".to_owned(), "Do not move".to_owned()),
                ]
                .into(),
                multi_select: false,
            },
        )
    }

    /// A pending decision asking `question`, by the fixture's worker.
    fn pending_decision_asking(
        store: &TaskStore,
        question: &swarm_domain::DecisionQuestion,
    ) -> swarm_domain::DecisionRequestId {
        // ensure_queen is idempotent, so this is the same worker the fixture
        // bound the session to.
        let worker = store.ensure_queen("/fictional").unwrap().id;
        store
            .create_decision_request(&swarm_persistence::NewDecisionRequest {
                requesting_worker_id: worker,
                task_id: None,
                kind: swarm_domain::DecisionRequestKind::Input,
                urgency: swarm_domain::DecisionUrgency::Normal,
                title: "Jar",
                summary: "Choose a jar",
                reason: "Need a jar",
                risk: "",
                evidence: "",
                suggested_action: "Choose",
                allowed_actions: &[],
                operator_actions: &[],
                questions: std::slice::from_ref(question),
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap()
            .id
    }

    const PARCEL: &str = "May I send the fictional parcel to the depot?";

    /// A confirmed capture of a worker's own question offering `labels`,
    /// answered `answer`, as a worker words an approval card's ask (ADR 0307).
    fn terminal_choice(
        store: &TaskStore,
        labels: &[&str],
        answer: &str,
    ) -> NativeInterviewEvidence {
        asked_again(&fixture(store), labels, answer)
    }

    /// Another confirmed capture in `earlier`'s session, offering `labels`.
    fn asked_again(
        earlier: &NativeInterviewEvidence,
        labels: &[&str],
        answer: &str,
    ) -> NativeInterviewEvidence {
        let mut source = earlier.clone();
        source.id = OperatorSubmissionId::new();
        source.tool_use_id = format!("toolu_fictional_{}", source.id).replace('-', "");
        source.final_result = Some(swarm_domain::NativeInterviewFinalResult::ExactBatch);
        source.questions = vec![NativeInterviewQuestion {
            header: "Send".into(),
            question: PARCEL.into(),
            options: labels
                .iter()
                .map(|label| NativeInterviewOption {
                    label: (*label).into(),
                    description: "Worded in the terminal only.".into(),
                })
                .collect(),
            multi_select: false,
        }];
        source.answers = [(PARCEL.to_owned(), answer.to_owned())].into();
        source
    }

    /// A pending approval card with these buttons and no questions, by the
    /// fixture's worker.
    fn approval_card(store: &TaskStore, buttons: &[String]) -> swarm_domain::DecisionRequestId {
        let worker = store.ensure_queen("/fictional").unwrap().id;
        store
            .create_decision_request(&swarm_persistence::NewDecisionRequest {
                requesting_worker_id: worker,
                task_id: None,
                kind: swarm_domain::DecisionRequestKind::Approval,
                urgency: swarm_domain::DecisionUrgency::Normal,
                title: "Step 4 of 5: send the fictional parcel",
                summary: "One send.",
                reason: "The step needs it.",
                risk: "",
                evidence: "",
                suggested_action: "",
                allowed_actions: buttons,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap()
            .id
    }

    /// ADR 0307: a worker that files an approval card and asks it again in its
    /// terminal offers the card's buttons as the options. Choosing one there
    /// resolves the card with that button, and the worker, which already holds
    /// the answer, is not sent it again.
    #[test]
    fn a_button_chosen_at_an_approval_cards_own_terminal_question_resolves_it() {
        let store = TaskStore::in_memory().unwrap();
        let buttons = vec![
            "Yes: send the fictional parcel".to_owned(),
            "Not now".to_owned(),
        ];
        let source = terminal_choice(
            &store,
            &["Yes: send the fictional parcel", "Not now"],
            "Not now",
        );
        let service = TaskService::new(store.clone());
        let _ = service.retain_native_sources(std::slice::from_ref(&source), 100);
        let card = approval_card(&store, &buttons);

        assert_eq!(
            service
                .resolve_decision_from_native_answer(source.id, 101)
                .unwrap(),
            NativeAnswerLink::Resolved
        );
        let resolved = store.get_decision_request(card).unwrap();
        assert_eq!(resolved.state, swarm_domain::DecisionRequestState::Resolved);
        assert_eq!(resolved.resolution_action.as_deref(), Some("Not now"));
        assert_eq!(resolved.resolution_surface, "verified_terminal");
        assert_eq!(
            resolved.delivery_state,
            Some(swarm_domain::DecisionDeliveryState::Delivered)
        );
        assert!(store.claim_decision_deliveries(102).unwrap().is_empty());
        assert_eq!(
            service.link_native_answer(source.id, card, 103).unwrap(),
            NativeAnswerLink::AlreadyLinked
        );
    }

    /// Every doubt leaves the card for the operator: other buttons, and an
    /// answer typed in place of a choice.
    #[test]
    fn a_terminal_answer_that_is_not_one_of_the_cards_buttons_resolves_nothing() {
        let store = TaskStore::in_memory().unwrap();
        let service = TaskService::new(store.clone());
        let buttons = vec![
            "Yes: send the fictional parcel".to_owned(),
            "Not now".to_owned(),
        ];
        let pending = |card| {
            store.get_decision_request(card).unwrap().state
                == swarm_domain::DecisionRequestState::Pending
        };

        let card = approval_card(&store, &buttons);
        let more = terminal_choice(
            &store,
            &["Yes: send the fictional parcel", "Not now", "Later"],
            "Later",
        );
        let _ = service.retain_native_sources(std::slice::from_ref(&more), 100);
        assert_eq!(
            service
                .resolve_decision_from_native_answer(more.id, 101)
                .unwrap(),
            NativeAnswerLink::NoLongerApplicable
        );
        assert!(pending(card));

        let typed = asked_again(
            &more,
            &["Yes: send the fictional parcel", "Not now"],
            "Send it on Tuesday",
        );
        let _ = service.retain_native_sources(std::slice::from_ref(&typed), 102);
        assert_eq!(
            service
                .resolve_decision_from_native_answer(typed.id, 103)
                .unwrap(),
            NativeAnswerLink::NeverCompleted
        );
        assert!(pending(card));
        assert!(
            store
                .get_decision_request(card)
                .unwrap()
                .refused_native_answer
                .is_some()
        );
    }

    /// An answer the engine confirmed resolves the decision, and a replay of the
    /// same source does not resolve it a second time.
    #[test]
    fn a_confirmed_native_answer_resolves_once_and_a_replay_does_not_resolve_again() {
        let store = TaskStore::in_memory().unwrap();
        let mut source = fixture(&store);
        source.final_result = Some(swarm_domain::NativeInterviewFinalResult::ExactBatch);
        let service = TaskService::new(store.clone());
        assert_eq!(
            service
                .retain_native_sources(std::slice::from_ref(&source), 100)
                .newly_stored,
            1
        );
        let decision = pending_decision(&store, &source);

        assert_eq!(
            service
                .link_native_answer(source.id, decision, 101)
                .unwrap(),
            NativeAnswerLink::Resolved
        );
        // THE REPLAY. Statement IDs are random, so this is the case that would
        // mint a second set and resolve twice if the pass were not resumable.
        assert_eq!(
            service
                .link_native_answer(source.id, decision, 102)
                .unwrap(),
            NativeAnswerLink::AlreadyLinked
        );
    }

    /// A note longer than a resolution holds still resolves, cut on a character
    /// and saying so. Uncut, the store refuses it and the card stays lit.
    #[test]
    fn a_note_too_long_for_the_card_is_cut_and_still_resolves() {
        let store = TaskStore::in_memory().unwrap();
        let mut source = fixture(&store);
        source.final_result = Some(swarm_domain::NativeInterviewFinalResult::ExactBatch);
        source.notes.insert("Which jar?".into(), "é".repeat(3_000));
        let service = TaskService::new(store.clone());
        let _ = service.retain_native_sources(std::slice::from_ref(&source), 100);
        let decision = pending_decision(&store, &source);

        assert_eq!(
            service
                .resolve_decision_from_native_answer(source.id, 101)
                .unwrap(),
            NativeAnswerLink::Resolved
        );
        let note = store
            .get_decision_request(decision)
            .unwrap()
            .resolution_note;
        assert!(note.len() <= swarm_persistence::MAX_RESOLUTION_NOTE_BYTES);
        assert!(note.starts_with("éé"));
        assert!(note.ends_with("(cut to fit; the worker received all of it)"));
    }

    /// Notes written beside a terminal answer reach the decision as its note,
    /// and the answer stays the option chosen, which is what its readers compare.
    #[test]
    fn notes_written_in_the_terminal_reach_the_decision_beside_its_answer() {
        let store = TaskStore::in_memory().unwrap();
        let mut source = fixture(&store);
        source.final_result = Some(swarm_domain::NativeInterviewFinalResult::ExactBatch);
        source
            .notes
            .insert("Which jar?".into(), "only after lunch".into());
        let service = TaskService::new(store.clone());
        let _ = service.retain_native_sources(std::slice::from_ref(&source), 100);
        let decision = pending_decision(&store, &source);

        assert_eq!(
            service
                .resolve_decision_from_native_answer(source.id, 101)
                .unwrap(),
            NativeAnswerLink::Resolved
        );
        let resolved = store.get_decision_request(decision).unwrap();
        assert_eq!(resolved.resolution_answers["Jar"], vec!["Amber".to_owned()]);
        assert_eq!(resolved.resolution_note, "only after lunch");
        assert_eq!(resolved.resolution_surface, "verified_terminal");
    }

    /// An interview asked and never answered reaches the card it was about.
    ///
    /// The engine built these from 2026-09-13, and intake refused every one:
    /// it carries no answer and may carry no typing, and validity demanded
    /// both. So the notice it exists for was never shown.
    #[test]
    fn an_interview_never_answered_reaches_its_card() {
        let store = TaskStore::in_memory().unwrap();
        let mut source = fixture(&store);
        source.final_result = Some(swarm_domain::NativeInterviewFinalResult::NeverCompleted);
        source.answers.clear();
        source.devices.clear();
        source.first_write_sequence = 0;
        source.submit_sequence = 0;
        let service = TaskService::new(store.clone());
        assert_eq!(
            service
                .retain_native_sources(std::slice::from_ref(&source), 100)
                .newly_stored,
            1
        );
        let decision = pending_decision(&store, &source);

        assert_eq!(
            service
                .resolve_decision_from_native_answer(source.id, 101)
                .unwrap(),
            NativeAnswerLink::NeverCompleted
        );
        let card = store.get_decision_request(decision).unwrap();
        assert_eq!(card.state, swarm_domain::DecisionRequestState::Pending);
        assert_eq!(
            card.refused_native_answer.map(|refused| refused.reason),
            Some(swarm_domain::NativeAnswerRefusal::NeverCompleted)
        );
    }

    /// TWO PENDING DECISIONS WITH THE SAME QUESTIONS RESOLVE NEITHER.
    ///
    /// ADR 0065: "Ambiguous applicability remains open." The same question
    /// template asked twice is an ordinary shape, and the capture carries
    /// nothing saying which was answered — so picking one would be a coin toss
    /// recorded as the operator's word.
    #[test]
    fn two_identical_pending_decisions_resolve_neither() {
        let store = TaskStore::in_memory().unwrap();
        let mut source = fixture(&store);
        source.final_result = Some(swarm_domain::NativeInterviewFinalResult::ExactBatch);
        let service = TaskService::new(store.clone());
        let _ = service.retain_native_sources(std::slice::from_ref(&source), 100);

        let first = pending_decision(&store, &source);
        let second = pending_decision(&store, &source);
        assert_ne!(first, second);

        assert_eq!(
            service
                .resolve_decision_from_native_answer(source.id, 101)
                .unwrap(),
            NativeAnswerLink::Ambiguous
        );
        for decision in [first, second] {
            assert_eq!(
                store.get_decision_request(decision).unwrap().state,
                swarm_domain::DecisionRequestState::Pending,
                "neither may be resolved on a guess"
            );
        }
    }

    /// ADR 0134: the card wrote nothing under its options, or wrote something
    /// else, while the question in the terminal explained each one. Measured
    /// 2026-10-27: a card stayed lit 42 minutes after the operator answered in
    /// the terminal. Wording and options match, so the answer settles the
    /// card.
    #[test]
    fn a_terminal_answer_settles_a_card_whose_option_descriptions_differ() {
        let card = |descriptions: &[(&str, &str)]| swarm_domain::DecisionQuestion {
            header: "Jar".into(),
            question: "Which jar?".into(),
            options: vec!["Amber".into(), "Blue".into()],
            option_descriptions: descriptions
                .iter()
                .map(|(label, text)| ((*label).to_owned(), (*text).to_owned()))
                .collect(),
            multi_select: false,
        };
        for descriptions in [vec![], vec![("Amber", "Only on Tuesdays")]] {
            let store = TaskStore::in_memory().unwrap();
            let mut source = fixture(&store);
            source.final_result = Some(swarm_domain::NativeInterviewFinalResult::ExactBatch);
            let service = TaskService::new(store.clone());
            let _ = service.retain_native_sources(std::slice::from_ref(&source), 100);
            let decision = pending_decision_asking(&store, &card(&descriptions));

            assert_eq!(
                service
                    .resolve_decision_from_native_answer(source.id, 101)
                    .unwrap(),
                NativeAnswerLink::Resolved,
                "card descriptions {descriptions:?}"
            );
            let resolved = store.get_decision_request(decision).unwrap();
            assert_eq!(resolved.state, swarm_domain::DecisionRequestState::Resolved);
            assert_eq!(resolved.resolution_answers["Jar"], vec!["Amber".to_owned()]);
        }

        // Different wording or options is a different question, as before.
        for changed in [
            swarm_domain::DecisionQuestion {
                question: "Which jar today?".into(),
                ..card(&[])
            },
            swarm_domain::DecisionQuestion {
                options: vec!["Amber".into(), "Green".into()],
                ..card(&[])
            },
            swarm_domain::DecisionQuestion {
                multi_select: true,
                ..card(&[])
            },
        ] {
            let store = TaskStore::in_memory().unwrap();
            let mut source = fixture(&store);
            source.final_result = Some(swarm_domain::NativeInterviewFinalResult::ExactBatch);
            let service = TaskService::new(store.clone());
            let _ = service.retain_native_sources(std::slice::from_ref(&source), 100);
            let decision = pending_decision_asking(&store, &changed);

            assert_ne!(
                service
                    .resolve_decision_from_native_answer(source.id, 101)
                    .unwrap(),
                NativeAnswerLink::Resolved
            );
            assert_eq!(
                store.get_decision_request(decision).unwrap().state,
                swarm_domain::DecisionRequestState::Pending
            );
        }
    }

    /// With exactly one candidate, the retain pass can find it without being
    /// told which decision the answer belongs to.
    #[test]
    fn the_one_matching_pending_decision_is_found_from_the_source_alone() {
        let store = TaskStore::in_memory().unwrap();
        let mut source = fixture(&store);
        source.final_result = Some(swarm_domain::NativeInterviewFinalResult::ExactBatch);
        let service = TaskService::new(store.clone());
        let _ = service.retain_native_sources(std::slice::from_ref(&source), 100);
        let decision = pending_decision(&store, &source);

        assert_eq!(
            service
                .resolve_decision_from_native_answer(source.id, 101)
                .unwrap(),
            NativeAnswerLink::Resolved
        );
        assert_eq!(
            store.get_decision_request(decision).unwrap().state,
            swarm_domain::DecisionRequestState::Resolved
        );
        // A REPLAY RESOLVES NOTHING, which is the property that matters.
        //
        // It reports NoLongerApplicable rather than AlreadyLinked because this
        // entry point searches PENDING decisions and there is no longer one --
        // AlreadyLinked belongs to link_native_answer, which is told which
        // decision to look at. Both refuse; only the wording differs, and the
        // retain pass offers each source once in any case.
        let replay = service
            .resolve_decision_from_native_answer(source.id, 102)
            .unwrap();
        assert_ne!(
            replay,
            NativeAnswerLink::Resolved,
            "a replay must not resolve again"
        );
        assert_eq!(
            store.get_decision_request(decision).unwrap().state,
            swarm_domain::DecisionRequestState::Resolved,
            "and the first resolution stands"
        );
    }

    /// ⚠️ WHY THERE ARE TWO `ExactBatch` GATES, and why the earlier one is not
    /// redundant. Filed as 01a09b7c after I found that removing it broke no
    /// test — which is what an untested reachable guard looks like as well as
    /// what dead code looks like, and the two have opposite fixes.
    ///
    /// The ANNOUNCEMENT is genuinely duplicated: `link_native_answer` returns
    /// Unverified from its own gate, and `refusal_for` announces it after. So
    /// the ordinary one-match case is covered either way, which is exactly why
    /// the ablation looked silent.
    ///
    /// What the earlier gate uniquely decides is the case where the answer is
    /// unverified AND the match is not exactly one. Reached later, those return
    /// Ambiguous or `NoLongerApplicable` — both of which describe the QUESTION
    /// when the real problem is the ANSWER: the engine never confirmed it, so
    /// which question it was for cannot matter yet. Unverified first is the
    /// honest order, and these two tests are what hold it there.
    #[test]
    fn an_unverified_answer_is_unverified_before_it_is_ambiguous() {
        let store = TaskStore::in_memory().unwrap();
        // final_result stays None: the engine never confirmed an exact batch.
        let source = fixture(&store);
        let service = TaskService::new(store.clone());
        let _ = service.retain_native_sources(std::slice::from_ref(&source), 100);

        let first = pending_decision(&store, &source);
        let second = pending_decision(&store, &source);
        assert_ne!(first, second);

        assert_eq!(
            service
                .resolve_decision_from_native_answer(source.id, 101)
                .unwrap(),
            NativeAnswerLink::Unverified,
            "an answer the engine never confirmed is unverified, not ambiguous — \
             ambiguity is about which question, and this one is about the answer"
        );
        for decision in [first, second] {
            assert_eq!(
                store
                    .get_decision_request(decision)
                    .unwrap()
                    .refused_native_answer
                    .expect("both questions are told")
                    .reason,
                swarm_domain::NativeAnswerRefusal::Unverified,
            );
        }
    }

    #[test]
    fn an_unverified_answer_is_unverified_before_it_is_no_longer_applicable() {
        let store = TaskStore::in_memory().unwrap();
        let source = fixture(&store);
        let service = TaskService::new(store.clone());
        let _ = service.retain_native_sources(std::slice::from_ref(&source), 100);
        // No pending decision at all, so nothing matches.

        assert_eq!(
            service
                .resolve_decision_from_native_answer(source.id, 101)
                .unwrap(),
            NativeAnswerLink::Unverified,
            "with nothing to match, the reportable fact is still that the engine \
             never confirmed the answer"
        );
    }

    /// A refused answer says so on the question it was about.
    ///
    /// ⚠️ THE DIFFERENCE BETWEEN FIXING THE BUG AND APPEARING TO. The complaint
    /// is "you answer in the terminal and Needs You stays lit". A bridge that
    /// refuses silently reproduces that exactly, while the code believes it is
    /// working — so every refusal has to reach the open question.
    #[test]
    fn a_refused_answer_is_announced_on_the_question_it_was_about() {
        let store = TaskStore::in_memory().unwrap();
        let service = TaskService::new(store.clone());

        // Unverified: the engine never confirmed an exact final batch, which is
        // what every older stored source looks like.
        let unchecked = fixture(&store);
        let _ = service.retain_native_sources(std::slice::from_ref(&unchecked), 100);
        let decision = pending_decision(&store, &unchecked);
        assert_eq!(
            service
                .resolve_decision_from_native_answer(unchecked.id, 101)
                .unwrap(),
            NativeAnswerLink::Unverified
        );

        let refused = store
            .get_decision_request(decision)
            .unwrap()
            .refused_native_answer
            .expect("the refusal reached the question");
        assert_eq!(
            refused.reason,
            swarm_domain::NativeAnswerRefusal::Unverified
        );
        assert_eq!(refused.seen_at, 101);
        // And it explains itself rather than only naming a state.
        assert!(refused.reason.explanation().contains("Answer here"));
    }

    /// An ambiguous answer tells BOTH questions, because it cannot tell them apart.
    ///
    /// Announcing on one of two would be the same guess this refuses to make,
    /// wearing a quieter costume — the operator would read it as "this is the
    /// one you answered".
    #[test]
    fn an_ambiguous_answer_is_announced_on_every_question_it_could_have_meant() {
        let store = TaskStore::in_memory().unwrap();
        let service = TaskService::new(store.clone());
        let mut source = fixture(&store);
        source.final_result = Some(swarm_domain::NativeInterviewFinalResult::ExactBatch);
        let _ = service.retain_native_sources(std::slice::from_ref(&source), 100);
        let first = pending_decision(&store, &source);
        let second = pending_decision(&store, &source);

        assert_eq!(
            service
                .resolve_decision_from_native_answer(source.id, 101)
                .unwrap(),
            NativeAnswerLink::Ambiguous
        );

        for decision in [first, second] {
            let refused = store
                .get_decision_request(decision)
                .unwrap()
                .refused_native_answer
                .expect("both candidates were told");
            assert_eq!(refused.reason, swarm_domain::NativeAnswerRefusal::Ambiguous);
        }
    }

    /// A successful answer leaves no refusal behind.
    ///
    /// The notice is an instruction to act. On a question that resolved there is
    /// nothing to do, and one would be an alarm about finished work.
    #[test]
    fn an_accepted_answer_announces_nothing() {
        let store = TaskStore::in_memory().unwrap();
        let service = TaskService::new(store.clone());
        let mut source = fixture(&store);
        source.final_result = Some(swarm_domain::NativeInterviewFinalResult::ExactBatch);
        let _ = service.retain_native_sources(std::slice::from_ref(&source), 100);
        let decision = pending_decision(&store, &source);

        assert_eq!(
            service
                .resolve_decision_from_native_answer(source.id, 101)
                .unwrap(),
            NativeAnswerLink::Resolved
        );

        assert_eq!(
            store
                .get_decision_request(decision)
                .unwrap()
                .refused_native_answer,
            None
        );
    }

    /// THE NEGATIVES, each failing for its own reason rather than a shared one.
    ///
    /// These are the whole safety argument. An automatic trigger is only
    /// defensible because a capture that is not demonstrably the operator's
    /// submitted answer resolves nothing.
    #[test]
    fn unconfirmed_and_wrong_session_answers_resolve_nothing() {
        let store = TaskStore::in_memory().unwrap();

        // UNCHECKED IS NOT SUCCESS. final_result absent is what every older
        // stored source has, and what a capture that merely watched keystrokes
        // would have.
        let unchecked = fixture(&store);
        let service = TaskService::new(store.clone());
        let _ = service.retain_native_sources(std::slice::from_ref(&unchecked), 100);
        let decision = pending_decision(&store, &unchecked);
        assert_eq!(
            service
                .link_native_answer(unchecked.id, decision, 101)
                .unwrap(),
            NativeAnswerLink::Unverified,
            "an unconfirmed capture must never resolve a decision"
        );

        // WRONG SESSION. Confirmed, well-formed, identical questions — and a
        // real live session belonging to a DIFFERENT worker. This is the case
        // that must not be rescued by the questions happening to match.
        let stranger = store
            .create_worker(
                "Stranger",
                swarm_domain::ProviderKind::ClaudeCode,
                "/fictional-stranger",
                false,
                1,
            )
            .unwrap();
        let stranger_session = WorkerSessionId::new();
        store
            .bind_worker_session(stranger.id, stranger_session)
            .unwrap();
        let mut foreign = unchecked.clone();
        foreign.final_result = Some(swarm_domain::NativeInterviewFinalResult::ExactBatch);
        foreign.session_id = stranger_session;
        foreign.id = OperatorSubmissionId::new();
        assert_eq!(
            service
                .retain_native_sources(std::slice::from_ref(&foreign), 102)
                .newly_stored,
            1,
            "the foreign source is well-formed and IS retained; only linking must refuse"
        );
        assert_ne!(
            service
                .link_native_answer(foreign.id, decision, 103)
                .unwrap(),
            NativeAnswerLink::Resolved,
            "an answer from another session must not resolve this decision"
        );

        // And the decision is still pending after both attempts.
        assert_eq!(
            store.get_decision_request(decision).unwrap().state,
            swarm_domain::DecisionRequestState::Pending
        );
    }

    #[test]
    fn acknowledgement_identity_requires_saved_source_and_survives_service_replacement() {
        let store = TaskStore::in_memory().unwrap();
        let source = fixture(&store);
        let admitted = TaskService::new(store.clone())
            .retain_native_sources(std::slice::from_ref(&source), 100);
        assert_eq!(admitted.newly_stored, 1);
        assert_eq!(admitted.receipts[0].id(), source.id);
        assert_eq!(
            store.native_interview(source.id).unwrap().unwrap().source,
            source
        );
        let retried = TaskService::new(store.clone()).retain_native_sources(&[source], 101);
        assert_eq!(retried.newly_stored, 0);
        assert_eq!(retried.receipts.len(), 1);
        assert!(store.list_decision_requests().unwrap().is_empty());
        assert!(store.claim_decision_deliveries(102).unwrap().is_empty());
    }

    #[test]
    fn invalid_and_conflicting_sources_cannot_gain_receipts_or_starve_valid_sources() {
        let store = TaskStore::in_memory().unwrap();
        let source = fixture(&store);
        let mut invalid = source.clone();
        invalid.session_id = WorkerSessionId::new();
        let service = TaskService::new(store.clone());
        let admitted = service.retain_native_sources(&[invalid, source.clone()], 100);
        assert_eq!(admitted.refused, 1);
        assert_eq!(admitted.receipts.len(), 1);
        let mut changed = source.clone();
        changed.answers.insert("Which jar?".into(), "Blue".into());
        let refused = service.retain_native_sources(&[changed], 101);
        assert_eq!(refused.refused, 1);
        assert!(refused.receipts.is_empty());
        assert_eq!(
            store.native_interview(source.id).unwrap().unwrap().source,
            source
        );
    }

    #[test]
    fn oversized_batch_is_refused_before_any_storage_write() {
        let store = TaskStore::in_memory().unwrap();
        let source = fixture(&store);
        let result = TaskService::new(store.clone())
            .retain_native_sources(&vec![source.clone(); MAX_NATIVE_INTERVIEW_BATCH + 1], 100);
        assert!(result.receipts.is_empty());
        assert!(store.native_interview(source.id).unwrap().is_none());
    }
}

/// What a linkage attempt did, or why it did nothing.
///
/// Every refusal is a distinct variant on purpose: the operator is told an
/// answer was seen and could not be used, and a single "refused" would make
/// that message unwriteable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeAnswerLink {
    /// Resolved the decision. The only outcome that clears a Needs You item.
    Resolved,
    /// This source already resolved it. A replay, not a second answer.
    AlreadyLinked,
    /// The engine did not confirm an exact final batch, so nothing here is
    /// known to be the operator's submitted answer.
    Unverified,
    /// Some answers are held, and the set is not complete yet.
    Incomplete,
    /// The decision moved, its questions changed, or the session ended.
    NoLongerApplicable,
    /// Bound to a different decision already, or contradicts stored evidence.
    Conflicting,
    /// More than one pending decision for this worker carries exactly these
    /// questions, so which one was answered cannot be established.
    ///
    /// ADR 0065: "Ambiguous applicability remains open." Picking one would be a
    /// guess wearing a resolution's clothing.
    Ambiguous,
    /// The interview was asked and never completed, so nothing was captured.
    ///
    /// Distinct from Unverified, which means an answer exists and could not be
    /// confirmed. Here there is no answer at all, and the remedy is different:
    /// choosing an offered option is what a terminal can report.
    NeverCompleted,
}

/// Which refusals the operator needs told about, and which are silence.
///
/// `Resolved` and `AlreadyLinked` are successes — the second is a replay of the
/// first, and the question is already gone from the inbox. `Incomplete` is a
/// partial answer still being held, which is working as designed: the set
/// resolves when the last answer lands, and a notice there would report normal
/// progress as a problem.
fn refusal_for(outcome: NativeAnswerLink) -> Option<swarm_domain::NativeAnswerRefusal> {
    match outcome {
        NativeAnswerLink::Resolved
        | NativeAnswerLink::AlreadyLinked
        | NativeAnswerLink::Incomplete => None,
        NativeAnswerLink::Unverified => Some(swarm_domain::NativeAnswerRefusal::Unverified),
        NativeAnswerLink::Ambiguous => Some(swarm_domain::NativeAnswerRefusal::Ambiguous),
        NativeAnswerLink::Conflicting => Some(swarm_domain::NativeAnswerRefusal::Conflicting),
        NativeAnswerLink::NeverCompleted => Some(swarm_domain::NativeAnswerRefusal::NeverCompleted),
        NativeAnswerLink::NoLongerApplicable => {
            Some(swarm_domain::NativeAnswerRefusal::NoLongerApplicable)
        }
    }
}

impl TaskService {
    /// Whether answering in a terminal may settle a Needs You item.
    ///
    /// ⚠️ UNREADABLE MEANS NO. Everywhere else in this file a storage failure is
    /// reported and skipped; here it must refuse, because the alternative is
    /// resolving the operator's own decisions while unable to tell whether they
    /// allow it. The cost of refusing is an item that stays open and explains
    /// itself; the cost of guessing is a decision recorded as the operator's
    /// word on a Hive where they switched this off.
    #[must_use]
    pub fn native_answer_resolution_enabled(&self) -> bool {
        self.store
            .native_answer_resolution_enabled()
            .unwrap_or(false)
    }

    /// Turns an authenticated native interview into a resolved decision.
    ///
    /// ⚠️ THE APPLICATION OWNS EXACTLY ONE CHECK HERE, and it is the first one.
    /// ADR 0065 assigns authenticating the human source to this layer, and
    /// `final_result` is the only thing that carries it: the engine sets
    /// `ExactBatch` solely after comparing the exact final batch against what
    /// it observed. Absence means UNCHECKED and must never read as success —
    /// older stored sources have it absent, and a capture that merely watched
    /// keystrokes never earns it.
    ///
    /// Every other safety property is already enforced beneath this and is
    /// deliberately not re-implemented: same worker and session, the decision
    /// still pending, the session still active, and the decision's questions
    /// matching the captured snapshot exactly.
    ///
    /// RESUMABLE RATHER THAN TRANSACTIONAL. Statement IDs are random, so a pass
    /// that recorded some answers and then died could not recognise its own
    /// work. Reading the recorded answers back makes each step replayable, which
    /// achieves what a single cross-module transaction would without reaching
    /// through three modules to get it.
    ///
    /// # Errors
    /// Propagates persistence failures. A refusal is an `Ok` variant, because
    /// "this answer cannot be used" is an outcome to report, not a fault.
    /// Finds the one pending decision a retained source answers, and links it.
    ///
    /// The retain pass knows a source, not a decision — a captured interview
    /// carries no decision id until bind writes one. So the candidate set is
    /// this worker's PENDING decisions, narrowed to those the captured
    /// questions answer: the same wording and options, in order (ADR 0134).
    ///
    /// ⚠️ EXACTLY ONE, OR NOTHING. Two pending decisions for one worker with
    /// identical questions is a real shape — the same template asked twice —
    /// and there is no evidence in the capture saying which was answered.
    /// Resolving either would be a coin toss recorded as the operator's word.
    ///
    /// # Errors
    /// Propagates persistence failures. Refusals are `Ok` variants.
    pub fn resolve_decision_from_native_answer(
        &self,
        source_id: OperatorSubmissionId,
        now: i64,
    ) -> Result<NativeAnswerLink, swarm_persistence::TaskStoreError> {
        let Some(stored) = self.store.native_interview(source_id)? else {
            return Ok(NativeAnswerLink::NoLongerApplicable);
        };
        // ⚠️ THE CANDIDATE LOOKUP NOW HAPPENS BEFORE THE VERIFICATION CHECK, and
        // it used to be the other way round so that "an unverified source never
        // even causes a decision lookup".
        //
        // Reversed deliberately, for decision 3 of the spec: a refusal has to be
        // VISIBLE on the question it was about, and an unverified answer is one
        // of the named refusals. Naming the question means finding it.
        //
        // The caution that ordering expressed is untouched. This lookup is
        // read-only and selects by worker; what it must never do is let
        // unconfirmed evidence resolve anything, and the gate that does the
        // resolving still refuses below — and again inside link_native_answer.
        // Being unable to SAY an answer was refused was the larger risk: silence
        // is indistinguishable from the bug this whole feature exists to fix.
        let matching = self.decisions_matching_native_answer(&stored)?;
        // ⚠️ BEFORE THE VERIFICATION GATE, BECAUSE IT IS A DIFFERENT FACT WITH A
        // DIFFERENT REMEDY. Unverified means an answer exists and could not be
        // confirmed. This means no answer was ever captured: the interview was
        // asked and never completed, which is what a TYPED reply looks like to
        // Swarm — Claude Code 2.1.270 reports no PostToolUse for one. Falling
        // through would tell the operator their answer could not be confirmed,
        // when the truth is that choosing an offered option is what a terminal
        // can report at all.
        if stored.source.final_result
            == Some(swarm_domain::NativeInterviewFinalResult::NeverCompleted)
        {
            self.announce_refusal(
                &matching,
                swarm_domain::NativeAnswerRefusal::NeverCompleted,
                now,
            )?;
            return Ok(NativeAnswerLink::NeverCompleted);
        }
        if stored.source.final_result != Some(swarm_domain::NativeInterviewFinalResult::ExactBatch)
        {
            self.announce_refusal(
                &matching,
                swarm_domain::NativeAnswerRefusal::Unverified,
                now,
            )?;
            return Ok(NativeAnswerLink::Unverified);
        }
        let Some(decision) = matching.first().copied() else {
            // Nothing to announce on: the question this answered is gone, so
            // there is no open item left to put a notice against.
            return Ok(NativeAnswerLink::NoLongerApplicable);
        };
        if matching.len() > 1 {
            self.announce_refusal(&matching, swarm_domain::NativeAnswerRefusal::Ambiguous, now)?;
            return Ok(NativeAnswerLink::Ambiguous);
        }
        let outcome = self.link_native_answer(source_id, decision, now)?;
        if let Some(reason) = refusal_for(outcome) {
            self.announce_refusal(&matching, reason, now)?;
        }
        Ok(outcome)
    }

    /// This worker's pending decisions the captured questions answer (ADR
    /// 0134), in the order the store returned them.
    fn decisions_matching_native_answer(
        &self,
        stored: &swarm_persistence::StoredNativeInterview,
    ) -> Result<Vec<swarm_domain::DecisionRequestId>, swarm_persistence::TaskStoreError> {
        Ok(self
            .store
            .list_worker_decision_requests(stored.worker_id)?
            .into_iter()
            .filter(|request| {
                // The conversion is shared with the inbox label; the COMPARISON
                // against this specific capture is not, and must not be, or the
                // label would ask whether an answer that does not exist matches.
                request.state == swarm_domain::DecisionRequestState::Pending
                    && ((request.questions_convert_for_a_terminal()
                        && swarm_domain::native_interview_answers_decision(
                            &stored.source.questions,
                            &request.questions,
                        ))
                        // An approval card has no question text: its own
                        // question is known by its buttons (ADR 0307).
                        || (request.takes_a_terminal_choice()
                            && swarm_domain::native_interview_offers_actions(
                                &stored.source.questions,
                                &request.allowed_actions,
                            )))
            })
            .map(|request| request.id)
            .collect())
    }

    /// Puts the refusal where the operator is already looking.
    ///
    /// EVERY MATCHING QUESTION, not just one. For an ambiguous answer the whole
    /// point is that Swarm cannot tell which question was meant, so telling one
    /// of them and not the other would be the same guess in a quieter costume.
    fn announce_refusal(
        &self,
        decisions: &[swarm_domain::DecisionRequestId],
        reason: swarm_domain::NativeAnswerRefusal,
        now: i64,
    ) -> Result<(), swarm_persistence::TaskStoreError> {
        for decision in decisions {
            self.store
                .record_refused_native_answer(*decision, reason, now)?;
        }
        Ok(())
    }

    /// # Errors
    /// Propagates persistence failures. A refusal is an `Ok` variant, because
    /// "this answer cannot be used" is an outcome to report, not a fault.
    pub fn link_native_answer(
        &self,
        source_id: OperatorSubmissionId,
        decision_id: swarm_domain::DecisionRequestId,
        now: i64,
    ) -> Result<NativeAnswerLink, swarm_persistence::TaskStoreError> {
        let Some(stored) = self.store.native_interview(source_id)? else {
            return Ok(NativeAnswerLink::NoLongerApplicable);
        };
        if stored.source.final_result != Some(swarm_domain::NativeInterviewFinalResult::ExactBatch)
        {
            return Ok(NativeAnswerLink::Unverified);
        }
        let worker = stored.worker_id;
        let session = stored.source.session_id;

        match self
            .store
            .bind_native_interview(source_id, decision_id, worker, session)
        {
            Ok(_) => {}
            Err(NativeInterviewStoreError::Conflict) => return Ok(NativeAnswerLink::Conflicting),
            Err(NativeInterviewStoreError::Invalid | NativeInterviewStoreError::Capacity) => {
                return Ok(NativeAnswerLink::NoLongerApplicable);
            }
            Err(NativeInterviewStoreError::Store(error)) => return Err(error),
            Err(NativeInterviewStoreError::Sql(error)) => {
                return Err(swarm_persistence::TaskStoreError::from(error));
            }
        }
        self.record_and_resolve(&stored, decision_id, worker, session, now)
    }

    /// Records any answer not already stored, then asks for resolution.
    ///
    /// Reuses a statement already on file for the same question and answer
    /// rather than minting a second one, so a retry after a partial pass
    /// completes the set instead of duplicating it.
    fn record_and_resolve(
        &self,
        stored: &swarm_persistence::StoredNativeInterview,
        decision_id: swarm_domain::DecisionRequestId,
        worker: swarm_domain::WorkerId,
        session: swarm_domain::WorkerSessionId,
        now: i64,
    ) -> Result<NativeAnswerLink, swarm_persistence::TaskStoreError> {
        let existing = match self
            .store
            .recorded_statement_answers(decision_id, worker, session)
        {
            Ok(rows) => rows,
            Err(swarm_persistence::OperatorStatementError::Store(error)) => return Err(error),
            Err(_) => return Ok(NativeAnswerLink::NoLongerApplicable),
        };

        // Each statement names the card's question as the card asked it. The
        // terminal may have shown different option descriptions (ADR 0134),
        // and resolution compares statements with the card, not the screen.
        let card = match self.store.get_decision_request(decision_id) {
            Ok(card) => card,
            Err(swarm_persistence::TaskStoreError::DecisionNotFound) => {
                return Ok(NativeAnswerLink::NoLongerApplicable);
            }
            Err(error) => return Err(error),
        };
        if card.questions.is_empty() {
            return self.resolve_terminal_choice(stored, &card, worker, session);
        }
        if !swarm_domain::native_interview_answers_decision(
            &stored.source.questions,
            &card.questions,
        ) {
            return Ok(NativeAnswerLink::NoLongerApplicable);
        }

        let mut ids = Vec::with_capacity(stored.source.questions.len());
        for (question, asked) in stored.source.questions.iter().zip(&card.questions) {
            let Some(answer) = stored.source.answers.get(&question.question) else {
                return Ok(NativeAnswerLink::Incomplete);
            };
            if let Some((id, _, _)) = existing.iter().find(|(_, stored_question, stored_answer)| {
                stored_question == &question.question && stored_answer == answer
            }) {
                ids.push(*id);
                continue;
            }
            let Some(evidence) = swarm_domain::OperatorAnswerEvidence::new(
                decision_target(decision_id, worker, session, asked),
                answer.clone(),
                swarm_domain::OperatorAnswerConsumption::Confirmed,
            ) else {
                return Ok(NativeAnswerLink::NoLongerApplicable);
            };
            let id = swarm_domain::OperatorStatementId::new();
            match self.store.record_operator_statement(id, &evidence, now) {
                Ok(_) => ids.push(id),
                Err(swarm_persistence::OperatorStatementError::Conflict) => {
                    return Ok(NativeAnswerLink::Conflicting);
                }
                Err(swarm_persistence::OperatorStatementError::Store(error)) => {
                    return Err(error);
                }
                Err(_) => return Ok(NativeAnswerLink::NoLongerApplicable),
            }
        }

        match self.store.resolve_operator_statement_interview(
            decision_id,
            worker,
            session,
            &ids,
            &terminal_answer_note(&stored.source),
        ) {
            Ok(true) => Ok(NativeAnswerLink::Resolved),
            Ok(false) => Ok(NativeAnswerLink::AlreadyLinked),
            Err(swarm_persistence::OperatorStatementError::Conflict) => {
                Ok(NativeAnswerLink::Conflicting)
            }
            Err(swarm_persistence::OperatorStatementError::Store(error)) => Err(error),
            // Invalid here means the decision moved, its questions changed, or
            // the set is not yet complete -- all "cannot be used", not a fault.
            Err(_) => Ok(NativeAnswerLink::Incomplete),
        }
    }
}

impl TaskService {
    /// Resolves an approval card with the button the operator chose at its own
    /// question in the worker's terminal (ADR 0307).
    ///
    /// The answer must be one of the card's buttons. Text typed in place of a
    /// choice names none, so it resolves nothing, and the card says so with
    /// the notice for an answer that was not a choice: choose an option there,
    /// or answer here.
    fn resolve_terminal_choice(
        &self,
        stored: &swarm_persistence::StoredNativeInterview,
        card: &swarm_domain::DecisionRequest,
        worker: swarm_domain::WorkerId,
        session: swarm_domain::WorkerSessionId,
    ) -> Result<NativeAnswerLink, swarm_persistence::TaskStoreError> {
        if !card.takes_a_terminal_choice()
            || !swarm_domain::native_interview_offers_actions(
                &stored.source.questions,
                &card.allowed_actions,
            )
        {
            return Ok(NativeAnswerLink::NoLongerApplicable);
        }
        let Some(chosen) = stored
            .source
            .questions
            .first()
            .and_then(|question| stored.source.answers.get(&question.question))
        else {
            return Ok(NativeAnswerLink::Incomplete);
        };
        if !card.allowed_actions.contains(chosen) {
            return Ok(NativeAnswerLink::NeverCompleted);
        }
        if card.state != swarm_domain::DecisionRequestState::Pending {
            return Ok(
                if card.resolution_surface == "verified_terminal"
                    && card.resolution_action.as_deref() == Some(chosen.as_str())
                {
                    NativeAnswerLink::AlreadyLinked
                } else {
                    NativeAnswerLink::NoLongerApplicable
                },
            );
        }
        match self.store.resolve_decision_action_from_terminal(
            card.id,
            worker,
            session,
            chosen,
            &terminal_answer_note(&stored.source),
        ) {
            Ok(_) => Ok(NativeAnswerLink::Resolved),
            Err(
                swarm_persistence::TaskStoreError::DecisionAlreadyResolved
                | swarm_persistence::TaskStoreError::InvalidDecisionResolution,
            ) => Ok(NativeAnswerLink::NoLongerApplicable),
            Err(error) => Err(error),
        }
    }
}

/// What the operator wrote beside their choices, as the decision's note.
///
/// One question needs no label; with several, each line names its question,
/// in the order asked. A note longer than a resolution holds is cut, and says
/// so: the worker already received every word in its terminal.
fn terminal_answer_note(source: &NativeInterviewEvidence) -> String {
    const CUT: &str = " … (cut to fit; the worker received all of it)";
    let note = source
        .questions
        .iter()
        .filter_map(|question| {
            let notes = source.notes.get(&question.question)?;
            Some(if source.questions.len() == 1 {
                notes.clone()
            } else {
                format!("{}: {notes}", question.header)
            })
        })
        .collect::<Vec<_>>()
        .join("\n");
    if note.len() <= swarm_persistence::MAX_RESOLUTION_NOTE_BYTES {
        return note;
    }
    let mut end = swarm_persistence::MAX_RESOLUTION_NOTE_BYTES - CUT.len();
    while !note.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{CUT}", &note[..end])
}

/// The exact target a statement must bind to: the card's question, as the card
/// asked it (ADR 0134).
///
/// Total on purpose: whether the capture answers the PENDING decision is
/// settled by bind, and checked again by the caller. Returning an Option here
/// would imply a second opinion about applicability that this function is not
/// entitled to.
fn decision_target(
    decision_id: swarm_domain::DecisionRequestId,
    worker_id: swarm_domain::WorkerId,
    session_id: swarm_domain::WorkerSessionId,
    question: &swarm_domain::DecisionQuestion,
) -> swarm_domain::OperatorAnswerTarget {
    swarm_domain::OperatorAnswerTarget {
        decision_id,
        worker_id,
        session_id,
        question: question.clone(),
    }
}

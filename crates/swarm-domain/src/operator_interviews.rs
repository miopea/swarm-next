//! How a decision's questions compare with an interview the engine captured
//! (ADR 0134). Authentication and settlement are separate.
use crate::{DecisionQuestion, NativeInterviewOption, NativeInterviewQuestion};

/// Lossless question-shape conversion, not decision identity or provenance.
/// Consumers must still bind the full decision ID and authenticated source.
#[must_use]
pub fn native_interview_question(question: &DecisionQuestion) -> Option<NativeInterviewQuestion> {
    if !crate::valid_decision_questions(std::slice::from_ref(question)) {
        return None;
    }
    Some(NativeInterviewQuestion {
        question: question.question.clone(),
        header: question.header.clone(),
        options: question
            .options
            .iter()
            .map(|label| NativeInterviewOption {
                label: label.clone(),
                description: question
                    .option_descriptions
                    .get(label)
                    .cloned()
                    .unwrap_or_default(),
            })
            .collect(),
        multi_select: question.multi_select,
    })
}

/// Whether an answer to this captured question answers the decision's
/// question (ADR 0134).
///
/// The wording, the header, the option labels in their order, and whether
/// several may be chosen must all be equal, because those are what an
/// answer names. The text under each option may differ: a worker often
/// writes it in the terminal and not on the card, and the operator who
/// answered in the terminal read the fuller one. Measured over 30 days to
/// 2026-10-31: every terminal answer that matched a card's question and
/// still left the card lit failed on that text alone.
fn answers_decision(captured: &NativeInterviewQuestion, decision: &DecisionQuestion) -> bool {
    native_interview_question(decision).is_some_and(|card| {
        card.question == captured.question
            && card.header == captured.header
            && card.multi_select == captured.multi_select
            && card
                .options
                .iter()
                .map(|option| &option.label)
                .eq(captured.options.iter().map(|option| &option.label))
    })
}

/// Whether a captured interview answers exactly the decision's questions, in
/// their order (ADR 0134). See `answers_decision`.
#[must_use]
pub fn native_interview_answers_decision(
    captured: &[NativeInterviewQuestion],
    decision: &[DecisionQuestion],
) -> bool {
    captured.len() == decision.len()
        && captured
            .iter()
            .zip(decision)
            .all(|(captured, decision)| answers_decision(captured, decision))
}

/// Whether a captured interview is an approval card's own question, asked in
/// the worker's terminal (ADR 0307): one question, one choice, offering
/// exactly the card's buttons in their order.
///
/// The wording is not compared, because an approval card has none: a worker
/// that also asks it in its terminal words it its own way and copies the
/// buttons as the options. The buttons are what an answer names.
#[must_use]
pub fn native_interview_offers_actions(
    captured: &[NativeInterviewQuestion],
    actions: &[String],
) -> bool {
    matches!(captured, [question] if !question.multi_select
        && !actions.is_empty()
        && question.options.iter().map(|option| &option.label).eq(actions))
}

#[cfg(test)]
mod action_tests {
    use super::*;

    fn asked(labels: &[&str], multi_select: bool) -> NativeInterviewQuestion {
        NativeInterviewQuestion {
            question: "May I send the fictional parcel?".into(),
            header: "Send".into(),
            options: labels
                .iter()
                .map(|label| NativeInterviewOption {
                    label: (*label).into(),
                    description: "Worded in the terminal only.".into(),
                })
                .collect(),
            multi_select,
        }
    }

    #[test]
    fn only_one_single_choice_question_offering_exactly_the_buttons_is_the_cards() {
        let buttons = vec!["Yes: send it".to_owned(), "Not now".to_owned()];
        assert!(native_interview_offers_actions(
            &[asked(&["Yes: send it", "Not now"], false)],
            &buttons
        ));
        for other in [
            vec![asked(&["Not now", "Yes: send it"], false)],
            vec![asked(&["Yes: send it", "Not now", "Maybe"], false)],
            vec![asked(&["Yes: send it"], false)],
            vec![asked(&["Yes: send it", "Not now"], true)],
            vec![
                asked(&["Yes: send it", "Not now"], false),
                asked(&["Yes: send it", "Not now"], false),
            ],
            vec![],
        ] {
            assert!(!native_interview_offers_actions(&other, &buttons));
        }
        assert!(!native_interview_offers_actions(&[asked(&[], false)], &[]));
    }
}

#[cfg(test)]
mod description_tests {
    use super::*;

    fn question() -> crate::DecisionQuestion {
        serde_json::from_str(
            r#"{"header":"Scope","question":"Which scope?","options":["Narrow","Broad"]}"#,
        )
        .unwrap()
    }

    #[test]
    fn old_questions_remain_readable_and_description_conversion_is_lossless() {
        let mut question = question();
        assert!(question.option_descriptions.is_empty());
        assert!(
            serde_json::to_value(&question)
                .unwrap()
                .get("option_descriptions")
                .is_none()
        );
        question
            .option_descriptions
            .insert("Narrow".into(), " Only this repo.\nNo deployment. ".into());
        let native = native_interview_question(&question).unwrap();
        assert_eq!(
            native.options[0].description,
            " Only this repo.\nNo deployment. "
        );
        assert!(native.options[1].description.is_empty());
        let roundtrip = serde_json::from_str(&serde_json::to_string(&question).unwrap()).unwrap();
        assert_eq!(question, roundtrip);
    }

    #[test]
    fn descriptions_cannot_change_or_disappear_in_an_exact_match() {
        let mut question = question();
        let bare = native_interview_question(&question).unwrap();
        question
            .option_descriptions
            .insert("Narrow".into(), "Only after approval".into());
        assert!(bare != native_interview_question(&question).unwrap());
        question
            .option_descriptions
            .insert("Unknown".into(), "Condition".into());
        assert!(native_interview_question(&question).is_none());
        question.option_descriptions.remove("Unknown");
        question.option_descriptions.insert(
            "Narrow".into(),
            "é".repeat(crate::MAX_DECISION_OPTION_DESCRIPTION_BYTES / 2 + 1),
        );
        assert!(native_interview_question(&question).is_none());
    }

    #[test]
    fn rendered_snapshots_reject_changed_conditions_and_preserve_plain_legacy_questions() {
        let mut unsupported = serde_json::to_value(question()).unwrap();
        unsupported["unrepresented_condition"] = serde_json::json!("Only after backup");
        assert!(serde_json::from_value::<crate::DecisionQuestion>(unsupported).is_err());
        let mut questions = vec![question()];
        assert!(crate::displayed_decision_questions_match(&questions, None));
        questions[0]
            .option_descriptions
            .insert("Narrow".into(), "No deployment.".into());
        assert!(!crate::displayed_decision_questions_match(&questions, None));
        assert!(crate::displayed_decision_questions_match(
            &questions,
            Some(&questions)
        ));
        assert!(!crate::displayed_decision_questions_match(
            &questions,
            Some(&[])
        ));
        for change in 0..6 {
            let mut stale = questions.clone();
            match change {
                0 => stale[0].option_descriptions.clear(),
                1 => {
                    stale[0]
                        .option_descriptions
                        .insert("Narrow".into(), "Deploy now.".into());
                }
                2 => stale[0].question = "Different?".into(),
                3 => stale[0].header = "Other".into(),
                4 => stale[0].options.reverse(),
                _ => stale[0].multi_select = true,
            }
            assert!(!crate::displayed_decision_questions_match(
                &questions,
                Some(&stale)
            ));
        }
        questions[0].options = vec!["Same".into(), "Same".into()];
        assert!(!crate::displayed_decision_questions_match(
            &questions,
            Some(&questions)
        ));
    }
}

//! Replay-only cases seeded with the native fixture's actual review wait.
//! Synthetic observations exercise ordering without writing operator receipts.
use crate::core::executable_workflow::{ExecutionView, ObservedEvent, PlannedGraph, Transition};
use crate::harness::prompt_catalog::ReviewOutcomeV1;
use uuid::Uuid;

pub(super) fn check_prefixes(
    graph: &PlannedGraph,
    execution: Uuid,
    history: &[ObservedEvent],
    index: usize,
) {
    let template = &history[index];
    let Transition::PlanReviewObserved {
        node,
        subject,
        attempt,
    } = &template.transition
    else {
        panic!("fixture did not reach the independent review observation");
    };
    let mut events = history[..index].to_vec();
    let append = |events: &mut Vec<ObservedEvent>, transition| {
        events.push(ObservedEvent {
            sequence: events.len() as u64 + 1,
            transition,
            ..template.clone()
        });
        ExecutionView::replay(graph, execution, events)
    };
    let mut receipts = Vec::new();
    for round in 1..=2 {
        let mut finding = attempt.clone();
        finding.receipt = Uuid::new_v4();
        finding.snapshot = Uuid::new_v4();
        finding.snapshot_sha256 = format!("{round:064x}");
        finding.reviewer_run = format!("fixture-review-{round}");
        finding.outcome = Some(ReviewOutcomeV1::BlockingFindings);
        receipts.push(finding.receipt);
        let receipt = finding.receipt;
        let disposition = Transition::PlanRemediationObserved {
            node: node.clone(),
            subject: subject.clone(),
            receipt,
            result: (round == 2).then(|| {
                Box::new(crate::core::lifecycle::PlanRepairResult {
                    schema_version: 1,
                    feature_uid: Uuid::new_v4(),
                    review_receipt_uid: receipt,
                    previous_snapshot_uid: finding.snapshot,
                    previous_snapshot_sha256: finding.snapshot_sha256.clone(),
                    result_snapshot_uid: attempt.snapshot,
                    result_snapshot_sha256: attempt.snapshot_sha256.clone(),
                    existing_review_receipts: vec![Uuid::nil()],
                })
            }),
            disposition_sha256: format!("{:064x}", round + 2),
        };
        assert!(append(&mut events.clone(), disposition.clone()).is_err());
        let found = append(
            &mut events,
            Transition::PlanReviewObserved {
                node: node.clone(),
                subject: subject.clone(),
                attempt: finding,
            },
        )
        .unwrap();
        assert!(!found.plan_remediations.contains_key(&receipt));
        let repaired = append(&mut events, disposition.clone()).unwrap();
        assert!(
            receipts
                .iter()
                .all(|id| repaired.plan_remediations.contains_key(id))
        );
        assert!(repaired.reviewed_plans.is_empty());
        assert_eq!(repaired.waiting_for.get(node), Some(subject));
        assert!(append(&mut events.clone(), disposition).is_err());
    }
    let reviewed = history
        .iter()
        .find_map(|event| match &event.transition {
            Transition::PlanReviewed { evidence, .. } => Some(evidence),
            _ => None,
        })
        .unwrap();
    let completion = |evidence| Transition::PlanReviewed {
        node: node.clone(),
        subject: subject.clone(),
        evidence,
    };
    assert!(append(&mut events.clone(), completion(reviewed.clone())).is_err());
    let mut wrong = reviewed.clone();
    let mut contradicted = events.clone();
    let mut tagged = attempt.clone();
    tagged.receipt = Uuid::new_v4();
    tagged.outcome = Some(ReviewOutcomeV1::BlockingFindings);
    wrong.independent_review = tagged.receipt;
    append(
        &mut contradicted,
        Transition::PlanReviewObserved {
            node: node.clone(),
            subject: subject.clone(),
            attempt: tagged,
        },
    )
    .unwrap();
    assert!(append(&mut contradicted, completion(wrong)).is_err());
    let mut view = append(&mut events, template.transition.clone()).unwrap();
    let source = receipts[1];
    assert_eq!(
        view.rereview_receipt(source, std::slice::from_ref(attempt)),
        Some(attempt.receipt)
    );
    assert_eq!(
        view.rereview_receipt(receipts[0], std::slice::from_ref(attempt)),
        None
    );
    let mut unrelated = attempt.clone();
    unrelated.snapshot_sha256 = "e".repeat(64);
    assert_eq!(view.rereview_receipt(source, &[unrelated]), None);
    let mut existing = attempt.clone();
    existing.receipt = Uuid::nil();
    assert_eq!(view.rereview_receipt(source, &[existing]), None);
    let mut arbitration = attempt.clone();
    arbitration.arbitration = true;
    assert_eq!(view.rereview_receipt(source, &[arbitration]), None);
    assert_eq!(view.plan_review_attempts[node].len(), 3);
    assert!(view.reviewed_plans.is_empty());
    for event in &history[index + 1..] {
        view = append(&mut events, event.transition.clone()).unwrap();
    }
    assert_eq!(view.reviewed_plans.len(), 1);
    assert_eq!(view.waiting_for.len(), 1);
    assert_eq!(view.plan_remediations.len(), 2);
}

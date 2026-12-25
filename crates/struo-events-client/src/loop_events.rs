//! Translates loop run events into their wire messages.

use struo_foundation::{Attribution, LoopEvent, LoopEventKind, LoopWait};

use crate::proto::{
    run_event::Payload, LoopFinding, LoopGrantObserved, LoopGrantRequested, LoopReason,
    LoopRunAdvanced, LoopSentBack, LoopStepCompleted, LoopStepStarted, LoopStepSubject,
    LoopWaitKind, LoopWaiting,
};

pub(crate) fn payload(event: LoopEvent) -> Payload {
    let loop_run_id = event.loop_run_id;
    match event.kind {
        LoopEventKind::RunAdvanced {
            loop_target,
            key,
            definition_revision,
            revision,
            lease_epoch,
        } => Payload::LoopRunAdvanced(LoopRunAdvanced {
            loop_run_id,
            loop_target,
            key,
            definition_revision,
            revision,
            lease_epoch,
        }),
        LoopEventKind::StepStarted { subject, revision } => {
            Payload::LoopStepStarted(LoopStepStarted {
                subject: Some(wire_subject(subject)),
                revision,
            })
        }
        LoopEventKind::StepCompleted {
            subject,
            status,
            revision,
            actions,
            actions_cached,
        } => Payload::LoopStepCompleted(LoopStepCompleted {
            subject: Some(wire_subject(subject)),
            status,
            revision,
            actions,
            actions_cached,
        }),
        LoopEventKind::SentBack {
            from,
            to,
            retries,
            reasons,
        } => Payload::LoopSentBack(LoopSentBack {
            loop_run_id,
            from_step: from,
            to_step: to,
            retries,
            reasons: reasons
                .into_iter()
                .map(|reason| LoopReason {
                    step: reason.step,
                    condition: reason.condition,
                    findings: reason
                        .findings
                        .into_iter()
                        .map(|(key, severity)| LoopFinding { key, severity })
                        .collect(),
                })
                .collect(),
        }),
        LoopEventKind::Waiting { kind, on } => Payload::LoopWaiting(LoopWaiting {
            loop_run_id,
            kind: match kind {
                LoopWait::Answer => LoopWaitKind::Answer,
                LoopWait::Condition => LoopWaitKind::ObservedCondition,
                LoopWait::Grant => LoopWaitKind::Grant,
            } as i32,
            on,
        }),
        LoopEventKind::GrantRequested {
            name,
            role,
            digest,
            request_json,
        } => Payload::LoopGrantRequested(LoopGrantRequested {
            loop_run_id,
            name,
            role,
            digest,
            request_json,
        }),
        LoopEventKind::GrantObserved {
            name,
            digest,
            granted_by,
        } => Payload::LoopGrantObserved(LoopGrantObserved {
            loop_run_id,
            name,
            digest,
            granted_by,
        }),
    }
}

fn wire_subject(subject: Attribution) -> LoopStepSubject {
    LoopStepSubject {
        loop_run_id: subject.run_id,
        step: subject.step,
        attempt: subject.attempt,
        action_digest: subject.action_digest.unwrap_or_default(),
        lease_epoch: subject.lease_epoch,
    }
}

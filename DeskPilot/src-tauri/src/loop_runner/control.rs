use super::{fresh_cache_key, RunPhase};
use serde::Deserialize;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::sync::{oneshot, watch};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RunOwner {
    #[default]
    Panel,
    Live(u64),
    Bridge(String),
}

impl RunOwner {
    pub fn is_human(&self) -> bool {
        matches!(self, Self::Panel | Self::Live(_))
    }

    pub fn same_principal(&self, other: &Self) -> bool {
        (self.is_human() && other.is_human()) || self == other
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateResolution {
    Approve,
    Resume,
    ExtendSteps,
    CancelTask,
    #[serde(skip)]
    Replan,
}

#[derive(Debug, Deserialize)]
pub struct GateDecisionPayload {
    pub gate_id: String,
    pub decision: GateResolution,
    pub extra_steps: Option<usize>,
    pub user_note: Option<String>,
}

#[derive(Debug)]
pub struct GateReply {
    pub decision: GateResolution,
    pub extra_steps: Option<usize>,
    pub user_note: Option<String>,
}

impl GateReply {
    pub fn cancel() -> Self {
        Self {
            decision: GateResolution::CancelTask,
            extra_steps: None,
            user_note: None,
        }
    }
}

struct Gate {
    id: String,
    tx: oneshot::Sender<GateReply>,
}

/// Owned by MutableSession. A parked gate and its receiver are installed under
/// the same lock as the phase. A revoked input permit is never re-enabled.
#[derive(Default)]
pub(super) struct RunControl {
    pub id: u64,
    pub owner: RunOwner,
    pub revision: u64,
    pub pending: Vec<String>,
    pub soft_followups: Vec<String>,
    pub abort: Arc<AtomicBool>,
    pub stop: Option<watch::Sender<bool>>,
    pub no_submit: bool,
    pub voice_hold_paused: bool,
    gate: Option<Gate>,
}

impl RunControl {
    pub fn begin(&mut self, owner: RunOwner, no_submit: bool) -> watch::Receiver<bool> {
        let (tx, rx) = watch::channel(false);
        *self = Self {
            id: self.id + 1,
            owner,
            no_submit,
            stop: Some(tx),
            ..Self::default()
        };
        rx
    }

    pub fn interrupt(&self) {
        self.abort.store(true, Ordering::SeqCst);
    }

    pub fn finish(&mut self) {
        self.interrupt();
        self.pending.clear();
        self.soft_followups.clear();
        self.voice_hold_paused = false;
        self.gate = None;
        self.stop = None;
    }

    pub fn gate_id(&self) -> Option<String> {
        self.gate.as_ref().map(|g| g.id.clone())
    }

    pub fn park(&mut self) -> oneshot::Receiver<GateReply> {
        let (tx, rx) = oneshot::channel();
        self.gate = Some(Gate {
            id: fresh_cache_key(),
            tx,
        });
        rx
    }

    /// Queue a gentle post-step / post-stage follow-up WITHOUT interrupting in-flight SSE inference,
    /// WITHOUT setting `abort`, and WITHOUT revoking an active `AwaitingConfirmation` gate (`WP67`).
    pub fn queue_soft_followup(&mut self, note: String) {
        self.soft_followups.push(note);
        self.revision += 1;
    }

    pub fn steer(&mut self, phase: &RunPhase, note: String) {
        self.interrupt();
        self.pending.push(note);
        self.revision += 1;
        if matches!(phase, RunPhase::AwaitingConfirmation { .. }) {
            if let Some(g) = self.gate.take() {
                let _ = g.tx.send(GateReply {
                    decision: GateResolution::Replan,
                    ..GateReply::cancel()
                });
            }
        }
    }

    /// Steer from a voice utterance (`steer_active_cua` or `Alt+Space` PTT).
    /// If the current `AwaitingUserTakeover` gate was automatically entered only because the user
    /// held down a voice recording button (`voice_hold_paused == true`), automatically release the
    /// takeover gate so CUA seamlessly resumes with the new spoken instruction; never auto-releases
    /// explicit manual `[⏸ 接管]` or auth/login takeover gates!
    pub fn steer_from_voice(&mut self, phase: &RunPhase, note: String) -> bool {
        self.steer(phase, note);
        if self.voice_hold_paused && matches!(phase, RunPhase::AwaitingUserTakeover { .. }) {
            self.voice_hold_paused = false;
            if let Some(g) = self.gate.take() {
                let _ = g.tx.send(GateReply {
                    decision: GateResolution::Resume,
                    extra_steps: None,
                    user_note: None,
                });
                return true;
            }
        }
        false
    }

    pub fn decide(&mut self, phase: &RunPhase, p: GateDecisionPayload) -> Result<(), String> {
        use GateResolution::*;
        if !self.gate.as_ref().is_some_and(|g| g.id == p.gate_id) {
            return Err("这次确认已失效，请核对当前操作".into());
        }
        let valid = match (phase, p.decision) {
            (_, CancelTask) => true,
            (RunPhase::AwaitingConfirmation { .. }, Approve) => {
                p.user_note.is_none() && self.pending.is_empty()
            }
            (RunPhase::AwaitingUserTakeover { .. }, Resume) => true,
            (RunPhase::AwaitingBudgetExtension { .. }, ExtendSteps) => {
                matches!(p.extra_steps, Some(1..=50))
            }
            _ => false,
        };
        if !valid {
            return Err("操作与当前等待的决定不符".into());
        }
        self.gate
            .take()
            .unwrap()
            .tx
            .send(GateReply {
                decision: p.decision,
                extra_steps: p.extra_steps,
                user_note: p.user_note,
            })
            .map_err(|_| "任务已结束".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_old_input_permit_never_revives_on_restart() {
        let mut c = RunControl::default();
        let _previous = c.begin(RunOwner::Live(1), true);
        let previous_id = c.id;
        let token = c.abort.clone();
        c.interrupt();
        c.finish();
        let _current = c.begin(RunOwner::Panel, false);
        assert_ne!(previous_id, c.id);
        assert!(token.load(Ordering::SeqCst));
        assert!(!c.abort.load(Ordering::SeqCst));
        assert!(c.pending.is_empty() && !c.no_submit);
    }

    #[test]
    fn corrections_revoke_instead_of_approving_and_old_ids_cannot_replay() {
        let mut c = RunControl::default();
        let phase = RunPhase::AwaitingConfirmation {
            step: 1,
            reason: String::new(),
            proposed_intent: String::new(),
        };
        let mut rx = c.park();
        let id = c.gate_id().unwrap();
        let payload = |decision| GateDecisionPayload {
            gate_id: id.clone(),
            decision,
            extra_steps: None,
            user_note: None,
        };
        assert!(c.decide(&phase, payload(GateResolution::Resume)).is_err());
        c.steer(&phase, "别提交".into());
        assert_eq!(rx.try_recv().unwrap().decision, GateResolution::Replan);
        assert!(c.abort.load(Ordering::SeqCst));
        c.pending.clear();
        let mut next = c.park();
        assert!(c.decide(&phase, payload(GateResolution::Approve)).is_err());
        c.decide(
            &phase,
            GateDecisionPayload {
                gate_id: c.gate_id().unwrap(),
                ..payload(GateResolution::Approve)
            },
        )
        .unwrap();
        assert_eq!(next.try_recv().unwrap().decision, GateResolution::Approve);
    }

    #[test]
    fn note_does_not_extend_budget_or_resume_takeover() {
        for phase in [
            RunPhase::AwaitingBudgetExtension {
                step: 1,
                max_steps: 1,
                last_intent: String::new(),
            },
            RunPhase::AwaitingUserTakeover {
                step: 1,
                reason: String::new(),
                url: None,
            },
        ] {
            let mut c = RunControl::default();
            let mut rx = c.park();
            c.steer(&phase, "补充".into());
            assert!(matches!(
                rx.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            ));
            c.finish();
            assert!(c.gate_id().is_none());
        }
    }

    #[test]
    fn voice_steer_auto_resumes_only_voice_hold_takeover_and_never_manual_or_auth_takeover() {
        let phase = RunPhase::AwaitingUserTakeover {
            step: 2,
            reason: "voice hold".into(),
            url: None,
        };
        // 1. Explicit manual / auth takeover (`voice_hold_paused == false`): voice steer must NOT auto-resume
        let mut manual_ctrl = RunControl::default();
        let mut manual_rx = manual_ctrl.park();
        assert!(!manual_ctrl.steer_from_voice(&phase, "改点第二个".into()));
        assert!(matches!(
            manual_rx.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));

        // 2. Auto voice-hold takeover (`voice_hold_paused == true`): voice steer auto-resumes seamlessly
        let mut voice_ctrl = RunControl {
            voice_hold_paused: true,
            ..Default::default()
        };
        let mut voice_rx = voice_ctrl.park();
        assert!(voice_ctrl.steer_from_voice(&phase, "改点第二个".into()));
        assert!(!voice_ctrl.voice_hold_paused);
        assert_eq!(
            voice_rx.try_recv().unwrap().decision,
            GateResolution::Resume
        );
        assert_eq!(voice_ctrl.pending, vec!["改点第二个".to_string()]);
    }

    #[test]
    fn soft_followups_never_interrupt_or_revoke_confirmation_gate() {
        let phase = RunPhase::AwaitingConfirmation {
            step: 3,
            reason: "提交表单确认".into(),
            proposed_intent: "点击提交".into(),
        };
        let mut c = RunControl::default();
        let mut rx = c.park();
        let gid = c.gate_id().unwrap();

        c.queue_soft_followup("提交完成后顺便截图保存".into());
        assert!(
            !c.abort.load(Ordering::SeqCst),
            "soft_followups must never set abort flag"
        );
        assert!(
            matches!(rx.try_recv(), Err(oneshot::error::TryRecvError::Empty)),
            "soft_followups must never revoke an active AwaitingConfirmation gate"
        );
        c.decide(
            &phase,
            GateDecisionPayload {
                gate_id: gid,
                decision: GateResolution::Approve,
                extra_steps: None,
                user_note: None,
            },
        )
        .expect("human Approve click must still succeed after soft_followup queued");
        assert_eq!(rx.try_recv().unwrap().decision, GateResolution::Approve);
        assert_eq!(c.soft_followups, vec!["提交完成后顺便截图保存".to_string()]);
        c.finish();
        assert!(c.soft_followups.is_empty());
    }
}

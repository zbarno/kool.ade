use super::*;

pub(crate) mod activity;
mod clone_job;
mod display;
mod implementations;
mod pull_requests;
#[cfg(test)]
mod tests;
mod turns;

#[cfg(test)]
pub(crate) fn poll_implementations_for_test(app: &mut KooladeApp) {
    app.poll_implementations();
}

#[cfg(test)]
pub(crate) fn poll_display_refresh_for_test(app: &mut KooladeApp, ctx: &egui::Context) {
    app.poll_display_refresh(ctx);
}

#[cfg(test)]
pub(super) fn advance_turn_and_planning_activity_for_test(app: &mut KooladeApp) {
    let (outcome, task_outcomes) = app.poll_turn_events();
    app.apply_completed_turns(outcome, task_outcomes);
    app.advance_activity();
}

impl KooladeApp {
    pub(super) fn tick(&mut self, _dt: f32, ctx: &egui::Context) {
        self.surface_time_ledger_errors();
        #[cfg(not(test))]
        crate::app::dialogs::poll_cli_auto_refresh();
        self.poll_attention(ctx);
        self.poll_bootstrap_conversation();
        self.poll_setup_attention(ctx);
        let image_completed = self.setup_image_preparation.poll(ctx);
        self.claude_install.poll(ctx);
        let claude_install_completed = self.claude_install.take_completion().is_some();
        let remediation_completed = self.setup_remediation.poll(ctx);
        self.publish_setup_task_store_update();
        self.pump_setup_flow();
        if image_completed || claude_install_completed || remediation_completed {
            self.refresh_setup_attention(true);
        }
        self.queue_manager_setup_update();
        self.poll_clone_job();
        let (outcome, task_outcomes) = self.poll_turn_events();
        self.poll_implementations();
        self.poll_pull_requests();
        self.apply_completed_turns(outcome, task_outcomes);
        self.poll_display_refresh(ctx);
        self.advance_activity();
        self.advance_auto_publish();
        self.advance_auto_queue();
        self.advance_reconciliation();
        self.advance_investigation();
        let period = match &self.screen {
            Screen::Connected(p)
                if (p.active_turn.is_some()
                    || !p.task_turns.is_empty()
                    || !p.active_implementations.is_empty()
                    || p.reconciliation.is_running()
                    || p.investigation.is_some()
                    || p.activity.manager.is_some()) =>
            {
                Duration::from_millis(120)
            }
            _ => Duration::from_millis(800),
        };
        ctx.request_repaint_after(period);
    }
}

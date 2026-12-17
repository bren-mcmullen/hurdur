//! Old public ids of moved panes outlive a live handoff.
//!
//! A pane's shell keeps the `HERDR_PANE_ID` it was started with, so agents in
//! a pane that moved to another workspace still report under its old id.

use super::App;
use crate::layout::PaneId;

impl App {
    /// Each old public pane id with the raw id of the pane it now names.
    pub(crate) fn public_pane_id_aliases_for_handoff(&self) -> Vec<(String, u32)> {
        let mut aliases: Vec<_> = self
            .state
            .public_pane_id_aliases
            .iter()
            .map(|(public_id, pane_id)| (public_id.clone(), pane_id.raw()))
            .collect();
        aliases.sort();
        aliases
    }

    /// Runs after the handoff session is restored, so raw ids the restore
    /// renumbered resolve through `pane_id_aliases`.
    pub(crate) fn restore_public_pane_id_aliases(&mut self, aliases: Vec<(String, u32)>) {
        for (public_id, raw) in aliases {
            let pane_id = self
                .state
                .pane_id_aliases
                .get(&raw)
                .copied()
                .unwrap_or_else(|| PaneId::from_raw(raw));
            if self.find_pane(pane_id).is_some() {
                self.state.public_pane_id_aliases.insert(public_id, pane_id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::app::{App, AppPolicy, AppState};
    use crate::layout::PaneId;

    fn test_app() -> App {
        let (_, api_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            &crate::config::Config::default(),
            AppPolicy::TEST,
            None,
            api_rx,
            crate::api::EventHub::default(),
        );
        app.state = AppState::test_with_adversarial_identity_state();
        app
    }

    #[test]
    fn moved_pane_old_id_survives_handoff() {
        let mut app = test_app();
        let pane = app.state.workspaces[0].tabs[0].root_pane;
        app.state
            .public_pane_id_aliases
            .insert("wC:p2".into(), pane);

        let carried = app.public_pane_id_aliases_for_handoff();
        app.state.public_pane_id_aliases.remove("wC:p2");
        assert_eq!(app.parse_pane_id("wC:p2"), None);

        app.restore_public_pane_id_aliases(carried);
        assert_eq!(app.parse_pane_id("wC:p2"), Some((0, pane)));
        app.state.assert_invariants_for_test();
    }

    #[test]
    fn handoff_aliases_follow_renumbered_panes_and_drop_missing_ones() {
        let mut app = test_app();
        let pane = app.state.workspaces[0].tabs[0].root_pane;
        let old_raw = u32::MAX - 1;
        let missing = PaneId::from_raw(u32::MAX - 2);
        assert!(app.find_pane(missing).is_none());
        app.state.pane_id_aliases.insert(old_raw, pane);

        app.restore_public_pane_id_aliases(vec![
            ("wC:p2".into(), old_raw),
            ("wC:p3".into(), missing.raw()),
        ]);

        assert_eq!(app.parse_pane_id("wC:p2"), Some((0, pane)));
        assert_eq!(app.parse_pane_id("wC:p3"), None);
        app.state.assert_invariants_for_test();
    }
}

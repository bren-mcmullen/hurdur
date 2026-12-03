use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use herdr_agent_grid::{
    app::{key, numbered_agent},
    model::*,
    view::View,
};

fn state() -> State {
    let snapshot = serde_json::json!({
        "agents": [
            {"pane_id": "w1:p1", "agent": "claude", "tokens": {"idx": "1"}},
            {"pane_id": "w2:p3", "agent": "codex", "tokens": {"idx": "2"}},
            {"pane_id": "w2:p4", "agent": "codex"}
        ]
    });
    State {
        agents: agents_from(&snapshot),
        ..Default::default()
    }
}

#[test]
fn number_keys_pick_the_agent_with_that_idx_token() {
    let state = state();
    let view = View::new(false);
    let press =
        |c, modifiers| numbered_agent(&view, &state, KeyEvent::new(KeyCode::Char(c), modifiers));
    assert_eq!(press('2', KeyModifiers::NONE).as_deref(), Some("w2:p3"));
    assert_eq!(press('1', KeyModifiers::ALT).as_deref(), Some("w1:p1"));
    assert_eq!(press('3', KeyModifiers::NONE), None);
    assert_eq!(press('1', KeyModifiers::CONTROL), None);
}

#[test]
fn number_keys_type_into_search() {
    let state = state();
    let mut view = View::new(false);
    view.searching = true;
    let event = KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE);
    assert_eq!(numbered_agent(&view, &state, event), None);
}

#[test]
fn activity_does_not_reorder_cards_and_filter_leaves_hotkeys_in_place() {
    let mut state = state();
    for (agent, status) in state.agents.iter_mut().zip(["idle", "blocked", "done"]) {
        agent.status = status.into();
    }
    state.revision = 1;
    let mut view = View::new(false);
    view.arrange(&state, 140, 38);
    assert_eq!(view.items, [0, 1, 2]);

    state.agents[2].status = "working".into();
    state.revision += 1;
    view.arrange(&state, 140, 38);
    assert_eq!(view.items, [0, 1, 2]);

    state.agents[2].review_ready = "reviewer".into();
    state.revision += 1;
    key(
        &mut view,
        &state,
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE),
    );
    let frame = view.draw(&state, 140, 38, 0.0, 0.0);
    assert_eq!(view.items, [1, 2]);
    assert!(frame.iter().any(|draw| draw.text.contains("02")));
    assert!(frame.iter().any(|draw| draw.text.contains("03")));
    assert_eq!(
        numbered_agent(
            &view,
            &state,
            KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE)
        )
        .as_deref(),
        Some("w2:p3")
    );

    state.agents[1].status = "idle".into();
    state.revision += 1;
    view.arrange(&state, 140, 38);
    assert_eq!(view.items, [2]);
    key(
        &mut view,
        &state,
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE),
    );
    view.arrange(&state, 140, 38);
    assert_eq!(view.items, [0, 1, 2]);
}

#[test]
fn grid_numbers_follow_all_tabs_in_the_current_workspace() {
    let mut snapshot = serde_json::json!({
        "focused_workspace_id": "w1",
        "tabs": [
            {"workspace_id": "w2", "tab_id": "w2:t1"},
            {"workspace_id": "w1", "tab_id": "w1:t9"},
            {"workspace_id": "w1", "tab_id": "w1:t2"}
        ],
        "agents": [
            {"workspace_id": "w2", "tab_id": "w2:t1", "pane_id": "w2:p1", "agent": "claude"},
            {"workspace_id": "w1", "tab_id": "w1:t2", "pane_id": "w1:p2", "agent": "codex", "tokens": {"idx": "8"}}
        ]
    });
    let view = View::new(false);
    for (position, empty) in [('2', '1'), ('1', '2')] {
        let state = State {
            agents: agents_from(&snapshot),
            ..Default::default()
        };
        assert_eq!(state.agents[0].number, "1");
        assert_eq!(state.agents[1].number, position.to_string());
        let focus = |digit| {
            numbered_agent(
                &view,
                &state,
                KeyEvent::new(KeyCode::Char(digit), KeyModifiers::NONE),
            )
        };
        assert_eq!(focus(position).as_deref(), Some("w1:p2"));
        assert_eq!(focus(empty), None);
        snapshot["tabs"].as_array_mut().unwrap().swap(1, 2);
    }
}

#[test]
fn grid_selection_follows_a_tab_focus_change_without_resetting_local_navigation() {
    let snapshot = serde_json::json!({
        "focused_tab_id": "w1:t2",
        "focused_pane_id": "w1:pShell",
        "agents": [
            {"pane_id": "w1:p1", "tab_id": "w1:t1", "agent": "claude"},
            {"pane_id": "w1:p2", "tab_id": "w1:t2", "agent": "codex"}
        ]
    });
    let agents = agents_from(&snapshot);
    let focused = focused_agent_from(&snapshot, &agents);
    let mut view = View::new(false);
    view.selected = "w1:p1".into();
    view.follow_focus(&AgentFocus::Agent("w1:p1".into()), &focused);
    assert_eq!(view.selected, "w1:p2");
    view.selected = "w1:p1".into();
    view.follow_focus(&focused, &focused);
    assert_eq!(view.selected, "w1:p1");
}

#[test]
fn shell_tab_leaves_the_grid_unselected_until_navigation() {
    let mut state = state();
    let prior = AgentFocus::Agent("w1:p1".into());
    state.focused_agent = AgentFocus::ShellTab("w1:t2".into());
    let mut view = View::new(false);
    view.selected = "w1:p1".into();
    view.zoom = true;
    view.follow_focus(&prior, &state.focused_agent);
    view.arrange(&state, 160, 44);
    assert!(view.selected.is_empty());
    assert!(!view.zoom);
    assert!(
        !view
            .draw(&state, 160, 44, 0.0, 0.0)
            .iter()
            .any(|draw| draw.text.contains("SELECTED"))
    );
    assert!(matches!(
        key(
            &mut view,
            &state,
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
        ),
        herdr_agent_grid::app::Action::Continue
    ));
    view.move_by(&state, 1, true);
    assert_eq!(view.selected, state.agents[0].pane_id);
    view.follow_focus(&state.focused_agent, &state.focused_agent);
    assert_eq!(view.selected, state.agents[0].pane_id);
}

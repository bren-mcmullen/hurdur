use std::time::Instant;

use super::TerminalState;
use crate::detect::{Agent, AgentState, ProgramStatus};
use crate::terminal::TerminalId;

fn terminal() -> TerminalState {
    TerminalState::new(TerminalId::alloc(), "/tmp".into())
}

fn report(state: AgentState, agent: Agent) -> Option<ProgramStatus> {
    Some(ProgramStatus {
        state,
        agent: Some(agent),
    })
}

#[test]
fn claude_working_report_leaves_screen_idle_in_charge() {
    let mut terminal = terminal();
    terminal.set_detected_state(Some(Agent::Claude), AgentState::Working);

    terminal.set_program_status_at(report(AgentState::Working, Agent::Claude), Instant::now());
    assert!(!terminal.program_status_active());

    terminal.set_detected_state(Some(Agent::Claude), AgentState::Idle);
    assert_eq!(terminal.state, AgentState::Idle);
}

#[test]
fn claude_status_from_a_handoff_is_not_restored() {
    let mut terminal = terminal();
    terminal.set_detected_state(Some(Agent::Claude), AgentState::Working);

    terminal.restore_handoff_program_status(crate::handoff_runtime::HandoffProgramStatus {
        state: AgentState::Working,
        agent: Some("claude".into()),
        fallback_agent_label: None,
    });
    assert!(!terminal.program_status_active());

    terminal.set_detected_state(Some(Agent::Claude), AgentState::Idle);
    assert_eq!(terminal.state, AgentState::Idle);
}

#[test]
fn other_programs_still_report_status() {
    let mut terminal = terminal();
    terminal.set_detected_state(Some(Agent::Pi), AgentState::Idle);

    terminal.set_program_status_at(report(AgentState::Working, Agent::Pi), Instant::now());
    assert!(terminal.program_status_active());
    assert_eq!(terminal.state, AgentState::Working);

    terminal.set_detected_state(Some(Agent::Pi), AgentState::Idle);
    assert_eq!(terminal.state, AgentState::Working);
}

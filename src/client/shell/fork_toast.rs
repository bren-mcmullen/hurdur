//! hurdur fork: agent notifications as a larger card centred on the screen.
//!
//! The card shows the agent's current tab position, workspace, and tab name.

use super::*;
use ratatui::{
    layout::Alignment,
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Widget},
};

const PADDING_X: u16 = 4;
const MIN_WIDTH: u16 = 44;

impl ClientShellState {
    /// Draws the card and returns its area, or returns `None` without drawing anything.
    pub(super) fn render_fork_toast(
        &self,
        buffer: &mut Buffer,
        area: Rect,
        notification: &ClientVisibleNotification,
    ) -> Option<Rect> {
        let pane_id = notification.event.pane_id.as_deref()?;
        let snapshot = self
            .endpoints
            .iter()
            .find(|endpoint| endpoint.endpoint_id == notification.endpoint_id)
            .and_then(|endpoint| endpoint.snapshot.as_deref())?;
        let (number, place) = agent_details(snapshot, pane_id)?;
        Some(render_card(
            buffer,
            area,
            notification,
            number,
            &place,
            &self.config.palette,
        ))
    }
}

fn agent_details(snapshot: &ClientShellSnapshot, pane_id: &str) -> Option<(Option<usize>, String)> {
    let agent = snapshot
        .agents
        .iter()
        .find(|agent| agent.pane_id == pane_id)?;
    let workspace = snapshot
        .workspaces
        .iter()
        .find(|workspace| workspace.workspace_id == agent.workspace_id)?;
    let mut place = workspace.label.clone();
    let mut tabs = super::render::workspace_tabs(snapshot, Some(&agent.workspace_id)).enumerate();
    let number = tabs
        .find(|(_, tab)| tab.tab_id == agent.tab_id)
        .map(|(index, tab)| {
            if index > 0 || tabs.next().is_some() {
                place.push_str(" · ");
                place.push_str(&tab.label);
            }
            index + 1
        });
    Some((number, place))
}

fn render_card(
    buffer: &mut Buffer,
    area: Rect,
    notification: &ClientVisibleNotification,
    number: Option<usize>,
    place: &str,
    palette: &Palette,
) -> Rect {
    if area.is_empty() {
        return Rect::default();
    }
    let accent = match notification.event.kind {
        SemanticNotificationKind::NeedsAttention => palette.red,
        SemanticNotificationKind::Finished => palette.blue,
        SemanticNotificationKind::UpdateInstalled | SemanticNotificationKind::Custom => {
            palette.accent
        }
    };
    let lead = match number {
        Some(number) => Span::styled(
            format!(" {number:02} "),
            Style::default()
                .fg(palette.panel_bg)
                .bg(accent)
                .add_modifier(Modifier::BOLD),
        ),
        None => Span::styled("●", Style::default().fg(accent)),
    };
    let title = Line::from(vec![
        lead,
        Span::raw("  "),
        Span::styled(
            notification.event.title.as_str(),
            Style::default()
                .fg(palette.text)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    let place = Line::from(Span::styled(place, Style::default().fg(palette.overlay0)));

    let content_width = u16::try_from(title.width().max(place.width())).unwrap_or(u16::MAX);
    let width = content_width
        .saturating_add(2 * PADDING_X + 2)
        .max(MIN_WIDTH)
        .min(area.width);
    let height = 7u16.min(area.height);
    let rect = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );

    Clear.render(rect, buffer);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(accent))
        .style(Style::default().bg(palette.panel_bg));
    let inner = block.inner(rect);
    block.render(rect, buffer);
    let lines = Rect::new(
        inner.x.saturating_add(PADDING_X),
        inner.y.saturating_add(1),
        inner.width.saturating_sub(2 * PADDING_X),
        inner.height.saturating_sub(2),
    );
    Paragraph::new(vec![title, Line::default(), place])
        .alignment(Alignment::Center)
        .render(lines, buffer);
    rect
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot_with_agent(tokens: Vec<(String, String)>, tabs: usize) -> ClientShellSnapshot {
        let mut snapshot = super::super::tests::snapshot();
        snapshot.workspaces[0].label = "es-infra".into();
        snapshot.tabs[0].label = "plan".into();
        for number in 2..=tabs {
            let mut tab = snapshot.tabs[0].clone();
            tab.tab_id = format!("tab_{number}");
            tab.label = format!("tab {number}");
            snapshot.tabs.push(tab);
        }
        snapshot.agents.push(crate::protocol::ClientShellAgent {
            pane_id: "pane_1".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: None,
            display_agent: None,
            agent: Some("claude".into()),
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: crate::api::schema::AgentStatus::Done,
            state_change_seq: 1,
            state_labels: Vec::new(),
            tokens,
            focused: false,
        });
        snapshot
    }

    #[test]
    fn agent_details_use_tab_position_and_tab_name_when_there_are_several() {
        let one_tab = snapshot_with_agent(vec![("idx".into(), "3".into())], 1);
        assert_eq!(
            agent_details(&one_tab, "pane_1"),
            Some((Some(1), "es-infra".to_owned()))
        );
        let two_tabs = snapshot_with_agent(Vec::new(), 2);
        assert_eq!(
            agent_details(&two_tabs, "pane_1"),
            Some((Some(1), "es-infra · plan".to_owned()))
        );
        assert_eq!(agent_details(&two_tabs, "pane_9"), None);
    }

    #[test]
    fn completion_number_changes_when_the_tab_moves() {
        let mut snapshot = snapshot_with_agent(vec![("idx".into(), "2".into())], 5);
        snapshot.agents[0].tab_id = snapshot.tabs[4].tab_id.clone();
        snapshot.tabs[4].label = "hurdur".into();
        assert_eq!(
            agent_details(&snapshot, "pane_1"),
            Some((Some(5), "es-infra · hurdur".into()))
        );
        snapshot.tabs.swap(0, 4);
        assert_eq!(
            agent_details(&snapshot, "pane_1"),
            Some((Some(1), "es-infra · hurdur".into()))
        );
    }

    #[test]
    fn card_is_centred_and_leads_with_the_number() {
        let palette = crate::app::client_palette_from_config(&Config::default());
        let notification = ClientVisibleNotification {
            endpoint_id: ClientEndpointId::Local,
            event: SemanticNotification {
                kind: SemanticNotificationKind::Finished,
                title: "claude finished".into(),
                body: None,
                sound: None,
                agent: None,
                workspace_id: None,
                tab_id: None,
                pane_id: Some("w1:p2".into()),
                position: None,
            },
            deadline: std::time::Instant::now(),
        };
        let area = Rect::new(0, 0, 100, 30);
        let mut buffer = Buffer::empty(area);
        let rect = render_card(
            &mut buffer,
            area,
            &notification,
            Some(5),
            "es-infra",
            &palette,
        );
        assert_eq!(rect, Rect::new(28, 11, 44, 7));
        let title_row = (rect.x..rect.right())
            .map(|x| buffer[(x, rect.y + 2)].symbol())
            .collect::<String>();
        assert!(title_row.contains(" 05   claude finished"), "{title_row:?}");
    }
}

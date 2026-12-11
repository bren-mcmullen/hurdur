use crate::model::*;
use crate::visuals::*;
use crate::{activity::Completion, costs, integrations, sidebar};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const COMPACT_CARD_ROWS: usize = 2;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Draw {
    pub x: usize,
    pub y: usize,
    pub text: String,
    pub style: String,
}
struct Painter {
    width: usize,
    height: usize,
    commands: Vec<Draw>,
}
impl Painter {
    fn put(
        &mut self,
        x: usize,
        y: usize,
        text: impl AsRef<str>,
        style: impl AsRef<str>,
        limit: usize,
    ) {
        if x < self.width && y < self.height {
            self.commands.push(Draw {
                x,
                y,
                text: clip(text.as_ref(), (self.width - x).min(limit), true),
                style: style.as_ref().into(),
            });
        }
    }
    fn core(
        &mut self,
        area: Rect,
        phase: &str,
        identity: &str,
        tick: f64,
        motion: bool,
        style_override: Option<&str>,
    ) {
        for (cx, cy, text, style) in
            core_runs(phase, area.width, area.height, tick, identity, motion)
        {
            self.commands.push(Draw {
                x: area.x + cx,
                y: area.y + cy,
                text,
                style: style_override.map_or(style, str::to_owned),
            });
        }
    }
    fn inside(&mut self, r: Rect, row: usize, text: impl AsRef<str>, style: impl AsRef<str>) {
        if row > 0 && row < r.height - 1 {
            self.put(r.x + 2, r.y + row, text, style, r.width - 4);
        }
    }
    fn compact_card(
        &mut self,
        r: Rect,
        agent: &Agent,
        metrics: &Metrics,
        phase: &str,
        selected: bool,
        tick: Option<f64>,
    ) {
        let status = status(&agent.status);
        let selection = selected.then(|| format!("selection:{status}"));
        let style = selection.as_deref();
        let muted = selected.then(|| format!("selection-muted:{status}"));
        let muted = muted.as_deref();
        let inset = if r.width >= 16 { 2 } else { 0 };
        if inset > 0 {
            self.put(r.x, r.y, "  ", style.unwrap_or("normal"), inset);
        }
        let r = Rect {
            x: r.x + inset,
            width: r.width - inset,
            ..r
        };
        let model = model_name(metrics.model_and_effort().0);
        let cost = cost_label(metrics);
        let animated = usize::from(tick.is_some());
        let cost_width = width(&cost).min(r.width - 4 - 2 * animated);
        let cost_x = r.width - cost_width;
        let mut badge = badge(phase);
        if width(badge) + 6 + 2 * animated > cost_x {
            badge = &badge[..badge.find(' ').unwrap_or(badge.len())];
        }
        let badge_width = width(badge) + 1;
        let model_space = cost_x - badge_width - 1;
        let animation_width = if tick.is_some() {
            model_space.saturating_sub(width(&model) + 1).clamp(1, 16)
        } else {
            0
        };
        let model_width = model_space - animation_width - animated;
        self.put(
            r.x,
            r.y,
            padded(&model, model_width) + " ",
            muted.unwrap_or("muted"),
            model_width + 1,
        );
        self.put(
            r.x + model_width + 1,
            r.y,
            format!("{badge} "),
            style.unwrap_or(status),
            badge_width,
        );
        if let Some(tick) = tick {
            self.core(
                Rect {
                    x: r.x + cost_x - animation_width - 1,
                    y: r.y,
                    width: animation_width,
                    height: 1,
                },
                phase,
                &agent.pane_id,
                tick,
                true,
                muted,
            );
            self.put(r.x + cost_x - 1, r.y, " ", style.unwrap_or("normal"), 1);
        }
        self.put(
            r.x + cost_x,
            r.y,
            cost,
            style.unwrap_or("metric"),
            cost_width,
        );
    }
}
fn status(s: &str) -> &str {
    if matches!(s, "working" | "blocked" | "done" | "idle" | "unknown") {
        s
    } else {
        "unknown"
    }
}
pub fn children_summary(children: &[Subagent]) -> String {
    let working = children.iter().filter(|c| c.status == "working").count();
    let unknown = children.iter().filter(|c| c.status == "unknown").count();
    format!(
        "{working} working / {} total{}",
        children.len(),
        if unknown > 0 {
            format!(" · {unknown} unknown")
        } else {
            String::new()
        }
    )
}
fn child_style(child: &Subagent) -> (&str, &str) {
    match child.status.as_str() {
        "working" => ("●", "working"),
        "done" => ("✓", "done"),
        "failed" => ("!", "failed"),
        _ => ("?", "muted"),
    }
}
fn completed_or_stale(status: &str) -> bool {
    matches!(status, "done" | "completed" | "idle" | "stale")
}
fn child_row(values: [&str; 4], width: usize) -> String {
    let rest = width.saturating_sub(24).max(2);
    let model = (rest / 2).clamp(1, 26);
    let sizes = [rest - model, model, 10, 8];
    values
        .iter()
        .zip(sizes)
        .map(|(v, n)| padded(v, n))
        .collect::<Vec<_>>()
        .join("  ")
}
pub fn children_lines(
    children: &[Subagent],
    width: usize,
    space: usize,
    now: f64,
    mut offset: usize,
    scrolling: bool,
) -> (Vec<(String, String)>, usize, usize) {
    if space == 0 {
        return (vec![], 0, 0);
    }
    if width < 64 && space == 2 && !children.is_empty() {
        offset = if scrolling {
            offset.min(children.len() - 1)
        } else {
            0
        };
        let child = &children[offset];
        let (glyph, style) = child_style(child);
        let count = format!(" · subagent {}/{}", offset + 1, children.len());
        let name = format!(
            "{glyph} {}{count}",
            clip(
                &child.name,
                width.saturating_sub(2 + count.chars().count()).max(1),
                true
            )
        );
        let suffix = format!(
            " · {} · {}",
            cost(
                child.cost,
                child.estimated_cost,
                child.cost_partial,
                child.estimate_partial
            ),
            child_time(child, now)
        );
        let model = format!(
            "  {}",
            clip(
                &model_effort(&child.model, &child.effort),
                width.saturating_sub(2 + suffix.chars().count()).max(1),
                true
            )
        );
        return (
            vec![(name, style.into()), (model + &suffix, "muted".into())],
            1,
            offset,
        );
    }
    let wide = width >= 64;
    let headers = if wide && space >= 4 { 2 } else { 1 };
    let per_child = if wide || space <= 3 { 1 } else { 2 };
    let mut capacity = space.saturating_sub(headers) / per_child;
    let overflow = children.len() > capacity;
    let footer = overflow && space > headers + per_child;
    if footer {
        capacity = (space - headers - 1) / per_child;
        capacity = capacity.max(1);
    }
    offset = if scrolling {
        offset.min(children.len().saturating_sub(capacity))
    } else {
        0
    };
    let shown = &children[offset..(offset + capacity).min(children.len())];
    let header = if overflow && !footer {
        format!("SUBAGENTS {}/{} · z details", shown.len(), children.len())
    } else {
        format!("SUBAGENTS  {}", children_summary(children))
    };
    let mut lines = vec![(header, "accent".into())];
    if headers == 2 {
        lines.push((
            child_row(["NAME", "MODEL@EFFORT", "API COST", "TIME"], width),
            "muted".into(),
        ));
    }
    for c in shown {
        let (glyph, style) = child_style(c);
        let name = format!("{glyph} {}", c.name);
        let model = model_effort(&c.model, &c.effort);
        let cost = cost(c.cost, c.estimated_cost, c.cost_partial, c.estimate_partial);
        let elapsed = child_time(c, now);
        if per_child == 1 {
            lines.push((
                child_row([&name, &model, &cost, &elapsed], width),
                style.into(),
            ));
        } else {
            lines.push((name, style.into()));
            let suffix = format!(" · {cost} · {elapsed}");
            lines.push((
                format!(
                    "  {}{suffix}",
                    clip(
                        &model,
                        width.saturating_sub(2 + suffix.chars().count()).max(1),
                        true
                    )
                ),
                "muted".into(),
            ));
        }
    }
    if footer {
        lines.push((
            if scrolling {
                format!(
                    "{}–{} / {} · PgUp/PgDn scroll",
                    offset + 1,
                    offset + shown.len(),
                    children.len()
                )
            } else {
                format!("+{} more · z details", children.len() - shown.len())
            },
            "muted".into(),
        ));
    }
    (lines, capacity, offset)
}
fn wrap_cells(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = vec![];
    let mut line = String::new();
    let mut used = 0;
    for word in text.split_whitespace() {
        if !line.is_empty() {
            if used + 1 + crate::model::width(word) > width {
                lines.push(std::mem::take(&mut line));
                used = 0;
            } else {
                line.push(' ');
                used += 1;
            }
        }
        for c in word.chars() {
            let size = crate::model::width(&c.to_string());
            let (c, size) = if size > width { ('…', 1) } else { (c, size) };
            if used + size > width {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            if size > 0 || !line.is_empty() {
                line.push(c);
                used += size;
            }
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[derive(Debug, PartialEq, Eq)]
struct ArrangementKey {
    revision: u64,
    width: usize,
    height: usize,
    selected: String,
    query: String,
    zoom: bool,
    hide_completed: bool,
    attention: bool,
    artifacts_selected: bool,
}

#[derive(Default)]
pub struct View {
    pub selected: String,
    pub query: String,
    pub searching: bool,
    pub zoom: bool,
    pub hide_completed: bool,
    pub attention: bool,
    pub completed_button: Option<Rect>,
    pub message: String,
    pub items: Vec<usize>,
    pub visible: Vec<usize>,
    pub artifacts_area: Option<Rect>,
    pub artifacts_selected: bool,
    pub card_count: usize,
    pub geometry: Layout,
    compact: bool,
    pub(crate) pinned: bool,
    pub page: usize,
    pub page_count: usize,
    pub top: usize,
    pub motion: bool,
    pub icons: String,
    pub child_offsets: HashMap<String, usize>,
    pub child_capacity: usize,
    pub child_count: usize,
    /// Subagent cards instead of agent cards.
    pub subagents: bool,
    /// The agent whose subagents are shown; empty for every agent's.
    pub scope: String,
    pub scope_label: String,
    /// The agent card selected before entering the subagents view.
    pub return_to: String,
    indices: HashMap<String, usize>,
    inventory_key: Option<(u64, String, bool, bool)>,
    arrangement_key: Option<ArrangementKey>,
    overview_revision: Option<u64>,
    overview_value: (HashMap<String, usize>, String),
}
impl View {
    pub fn new(motion: bool) -> Self {
        Self {
            motion,
            ..Self::default()
        }
    }
    pub fn index(&self) -> usize {
        if self.artifacts_selected {
            self.items.len()
        } else {
            *self.indices.get(&self.selected).unwrap_or(&0)
        }
    }
    pub fn follow_focus(&mut self, previous: &AgentFocus, focused: &AgentFocus) {
        if previous == focused {
            return;
        }
        let pane = match focused {
            AgentFocus::Agent(pane) => pane.as_str(),
            AgentFocus::ShellTab(_) => "",
            AgentFocus::Unknown => return,
        };
        if self.subagents {
            self.return_to = pane.to_owned();
        } else {
            self.selected = pane.to_owned();
            self.artifacts_selected = false;
            if pane.is_empty() {
                self.zoom = false;
            }
        }
    }
    pub fn move_by(&mut self, state: &State, delta: isize, wrap: bool) {
        if self.card_count == 0 {
            return;
        }
        let raw = if self.artifacts_selected || self.indices.contains_key(&self.selected) {
            self.index() as isize + delta
        } else if delta > 0 {
            delta - 1
        } else {
            delta
        };
        let index = if wrap {
            raw.rem_euclid(self.card_count as isize)
        } else {
            raw.clamp(0, self.card_count as isize - 1)
        } as usize;
        self.artifacts_selected = index == self.items.len();
        self.selected = self
            .items
            .get(index)
            .map(|index| state.agents[*index].pane_id.clone())
            .unwrap_or_default();
    }
    fn invalidate(&mut self) {
        self.inventory_key = None;
        self.arrangement_key = None;
        self.overview_revision = None;
        self.child_offsets.clear();
        self.zoom = false;
    }
    fn set_scope(&mut self, state: &State, parent: &str) {
        self.scope = parent.into();
        self.scope_label = state
            .agents
            .iter()
            .find(|a| a.pane_id == parent)
            .map(|a| {
                if a.title.is_empty() {
                    a.name.clone()
                } else {
                    a.title.clone()
                }
            })
            .unwrap_or_else(|| "all agents".into());
        self.selected.clear();
        self.invalidate();
    }
    /// Shows the selected agent's subagents as cards, or every agent's when
    /// the selection has none. `state` is the agent inventory.
    pub fn enter_subagents(&mut self, state: &State) {
        let parent = self.selected.clone();
        self.return_to = parent.clone();
        self.subagents = true;
        self.query.clear();
        let own = crate::subagents::count(state, &parent) > 0;
        self.set_scope(state, if own { &parent } else { "" });
    }
    pub fn leave_subagents(&mut self) {
        self.subagents = false;
        self.selected = std::mem::take(&mut self.return_to);
        self.scope.clear();
        self.query.clear();
        self.invalidate();
    }
    /// Switches between the entry agent's subagents and every agent's.
    pub fn toggle_scope(&mut self, state: &State) {
        let parent = if self.scope.is_empty() && crate::subagents::count(state, &self.return_to) > 0
        {
            self.return_to.clone()
        } else {
            String::new()
        };
        self.set_scope(state, &parent);
    }
    pub fn child_offset(&self) -> usize {
        *self.child_offsets.get(&self.selected).unwrap_or(&0)
    }
    fn attention_active(&self) -> bool {
        self.attention && !self.subagents
    }
    pub fn toggle_completed(&mut self) {
        if !self.subagents {
            self.attention = false;
        }
        self.hide_completed = !self.hide_completed;
        self.child_offsets.clear();
    }
    pub fn click_controls(&mut self, x: usize, y: usize) -> bool {
        if self
            .completed_button
            .is_some_and(|r| x >= r.x && x < r.x + r.width && y == r.y)
        {
            self.toggle_completed();
            true
        } else {
            false
        }
    }
    pub fn scroll_children(&mut self, delta: isize) -> bool {
        if !self.zoom || self.child_count == 0 || self.child_capacity == 0 {
            return false;
        }
        let index = (self.child_offset() as isize + delta).clamp(
            0,
            self.child_count.saturating_sub(self.child_capacity) as isize,
        );
        self.child_offsets
            .insert(self.selected.clone(), index as usize);
        true
    }
    pub fn arrange(&mut self, state: &State, width: usize, height: usize) {
        let key = ArrangementKey {
            revision: state.revision,
            width,
            height,
            selected: self.selected.clone(),
            query: self.query.clone(),
            zoom: self.zoom,
            hide_completed: self.hide_completed,
            attention: self.attention_active(),
            artifacts_selected: self.artifacts_selected,
        };
        if state.revision != 0 && self.arrangement_key.as_ref() == Some(&key) {
            return;
        }
        let query = casefold(&self.query);
        let inv = (
            state.revision,
            query.clone(),
            self.hide_completed,
            self.attention_active(),
        );
        if state.revision == 0 || self.inventory_key.as_ref() != Some(&inv) {
            self.items = state
                .agents
                .iter()
                .enumerate()
                .filter(|(_, a)| {
                    if self.attention_active() {
                        return a.needs_attention();
                    }
                    !self.hide_completed
                        || !completed_or_stale(&a.status)
                        || state.metrics.get(&a.pane_id).is_some_and(|m| {
                            m.subagents.iter().any(|c| !completed_or_stale(&c.status))
                        })
                })
                .filter(|(_, a)| {
                    query.is_empty()
                        || casefold(&format!(
                            "{} {} {} {} {} {}",
                            a.name,
                            a.kind,
                            a.title,
                            a.workspace,
                            a.status,
                            state
                                .metrics
                                .get(&a.pane_id)
                                .map(|m| m.last_call.as_str())
                                .unwrap_or("")
                        ))
                        .contains(&query)
                })
                .map(|(i, _)| i)
                .collect();
            self.indices = self
                .items
                .iter()
                .enumerate()
                .map(|(i, n)| (state.agents[*n].pane_id.clone(), i))
                .collect();
            self.inventory_key = Some(inv);
        }
        self.top = if height >= 18 { 5 } else { 2 };
        let card_height = height.saturating_sub(self.top + 2).max(1);
        self.compact = !self.zoom && max_columns(width) == 1;
        let artifacts_height = (!self.subagents && !self.zoom)
            .then(|| state.sidebar.artifacts_min_height(width, card_height))
            .flatten();
        let has_artifacts = artifacts_height.is_some();
        self.card_count = self.items.len() + usize::from(has_artifacts);
        self.artifacts_selected &= has_artifacts && self.selected.is_empty();
        if !self.indices.contains_key(&self.selected) {
            if self.artifacts_selected
                || !self.subagents && matches!(state.focused_agent, AgentFocus::ShellTab(_))
            {
                self.selected.clear();
            } else {
                self.selected = self
                    .items
                    .first()
                    .map(|n| state.agents[*n].pane_id.clone())
                    .unwrap_or_default();
            }
        }
        let index = self.index();
        self.geometry = if self.compact {
            let agent_rows = card_height.saturating_sub(2 + artifacts_height.unwrap_or(0));
            let slots = agent_rows / COMPACT_CARD_ROWS + usize::from(has_artifacts);
            let visible = self.card_count.min(slots.max(1));
            Layout {
                rects: (0..visible)
                    .map(|row| Rect {
                        x: 1,
                        y: 1 + row * COMPACT_CARD_ROWS,
                        width: width.saturating_sub(2),
                        height: COMPACT_CARD_ROWS,
                    })
                    .collect(),
                columns: 1,
                capacity: visible.max(1),
            }
        } else {
            layout(
                width,
                card_height,
                if self.zoom && !self.items.is_empty() {
                    1
                } else {
                    self.card_count
                },
            )
        };
        self.page = index / self.geometry.capacity;
        self.page_count = self.card_count.div_ceil(self.geometry.capacity).max(1);
        let start = if self.zoom {
            index
        } else {
            self.page * self.geometry.capacity
        };
        let end = (start + if self.zoom { 1 } else { self.geometry.capacity }).min(self.card_count);
        let item_count = self.items.len();
        self.visible = self.items[start.min(item_count)..end.min(item_count)].to_vec();
        self.artifacts_area = if has_artifacts && (start..end).contains(&item_count) {
            let rect = &mut self.geometry.rects[item_count - start];
            if self.compact {
                let y = if self.visible.is_empty() {
                    0
                } else {
                    rect.y + 1
                };
                *rect = Rect {
                    x: 0,
                    y,
                    width,
                    height: card_height - y,
                };
            }
            Some(Rect {
                y: rect.y + self.top,
                ..*rect
            })
        } else {
            None
        };
        self.arrangement_key = Some(ArrangementKey {
            selected: self.selected.clone(),
            artifacts_selected: self.artifacts_selected,
            ..key
        });
    }
    pub fn animating(&self, state: &State) -> bool {
        if self.zoom
            && self.geometry.rects.first().is_some_and(|r| r.height < 17)
            && state
                .metrics
                .get(&self.selected)
                .is_some_and(|m| !m.subagents.is_empty())
        {
            return false;
        }
        self.motion
            && self.visible.iter().zip(&self.geometry.rects).any(|(i, r)| {
                state.agents[*i].status == "working"
                    && ((self.compact && r.width >= 10)
                        || (r.height >= 12 && r.width >= 4)
                        || (r.height >= 8 && r.width >= 16))
            })
    }
    fn overview(&mut self, state: &State) -> (HashMap<String, usize>, String) {
        if state.revision != 0 && self.overview_revision == Some(state.revision) {
            return self.overview_value.clone();
        }
        let mut counts = HashMap::from([
            ("working".into(), 0),
            ("blocked".into(), 0),
            ("done".into(), 0),
            ("idle".into(), 0),
            ("unknown".into(), 0),
        ]);
        let mut seen = HashSet::new();
        let mut spaces = HashSet::new();
        let mut reported = vec![];
        for a in &state.agents {
            *counts.get_mut(status(&a.status)).unwrap() += 1;
            spaces.insert(&a.workspace);
            let metrics = state.metrics.get(&a.pane_id);
            let key = costs::session_key(a, metrics);
            if seen.insert(key.clone()) {
                reported.push((key, metrics));
            }
        }
        let (total_cost, covered) = costs::overview(&reported);
        let ts: Vec<_> = reported
            .iter()
            .filter_map(|(_, m)| *m)
            .filter(|m| m.tokens.is_some())
            .collect();
        let aggregate = Metrics {
            tokens: if ts.is_empty() {
                None
            } else {
                Some(ts.iter().map(|m| m.tokens.unwrap()).sum())
            },
            tokens_partial: ts.iter().any(|m| m.tokens_partial),
            ..Metrics::default()
        };
        let cost_label = if state
            .metrics
            .values()
            .any(|m| m.codex_thread_cost.is_some())
        {
            "Cost"
        } else {
            "API cost"
        };
        let summary = format!(
            "{} {} · {} workspaces   {cost_label} {} ({}/{} {})   Tokens {} ({}/{} reported)",
            state.agents.len(),
            if self.subagents {
                "subagents"
            } else {
                "agents"
            },
            spaces.len(),
            if total_cost.amount.is_none() {
                "unavailable".into()
            } else {
                total_cost.label()
            },
            covered,
            reported.len(),
            "covered",
            tokens(&aggregate),
            ts.len(),
            reported.len()
        );
        self.overview_revision = Some(state.revision);
        self.overview_value = (counts.clone(), summary.clone());
        (counts, summary)
    }
    pub fn draw(
        &mut self,
        state: &State,
        width: usize,
        height: usize,
        now: f64,
        tick: f64,
    ) -> Vec<Draw> {
        self.arrange(state, width, height);
        self.child_capacity = 0;
        self.child_count = 0;
        self.completed_button = None;
        let mut p = Painter {
            width,
            height,
            commands: Vec::with_capacity(250),
        };
        let (counts, summary) = self.overview(state);
        let context = if !self.query.is_empty() {
            format!("/ {} of {}", self.items.len(), state.agents.len())
        } else if self.zoom {
            if self.subagents {
                "/ subagent details"
            } else {
                "/ agent details"
            }
            .into()
        } else if self.subagents && self.page_count <= 1 {
            format!("/ {}", self.scope_label)
        } else if self.page_count > 1 {
            format!("/ page {} of {}", self.page + 1, self.page_count)
        } else {
            String::new()
        };
        p.put(
            0,
            0,
            match (self.subagents, width >= 55) {
                (false, true) => "  ◆ AGENT GRID",
                (false, false) => " ◆ GRID",
                (true, true) => "  ◆ SUBAGENTS",
                (true, false) => " ◆ SUBS",
            },
            "brand",
            if width >= 55 { 18 } else { 9 },
        );
        let connection = if !state.error.is_empty() {
            "OFFLINE"
        } else if state.updated != 0.0 {
            "LIVE"
        } else {
            "CONNECTING"
        };
        if width >= 55 {
            p.put(
                width - connection.len() - 3,
                0,
                format!("● {connection}"),
                if !state.error.is_empty() {
                    "blocked"
                } else if state.updated != 0.0 {
                    "done"
                } else {
                    "muted"
                },
                width,
            );
        }
        let active = counts["working"];
        let bx = if width >= 55 { 19 } else { 10 };
        let bw = width.saturating_sub(bx + if width >= 55 { connection.len() + 6 } else { 1 });
        let active_badge = if width >= 55 {
            format!(" {active} ACTIVE / {} TOTAL ", state.agents.len())
        } else {
            format!(" {active} ACTIVE ")
        };
        p.put(
            bx,
            0,
            &active_badge,
            if active > 0 {
                "selection:working"
            } else {
                "selection:idle"
            },
            bw,
        );
        if !context.is_empty() && width >= 90 {
            let cx = bx + active_badge.len() + 2;
            p.put(
                cx,
                0,
                context,
                "muted",
                width.saturating_sub(cx + connection.len() + 6),
            );
        }
        let mut x = 2;
        if self.attention_active() {
            p.put(
                x,
                1,
                "ATTENTION",
                "selection:blocked",
                width.saturating_sub(x),
            );
            x += 12;
        }
        for (s, label) in [
            ("working", "working"),
            (
                "blocked",
                if self.subagents {
                    "failed"
                } else {
                    "need input"
                },
            ),
            ("done", "done"),
            ("idle", "idle"),
            ("unknown", "unknown"),
        ] {
            if counts[s] > 0 {
                let v = format!("{} {label}", counts[s]);
                p.put(x, 1, &v, s, width);
                x += v.len() + 4;
            }
        }
        if state.agents.is_empty() {
            p.put(
                2,
                1,
                if state.updated != 0.0 {
                    if self.subagents {
                        "No subagents"
                    } else {
                        "No active agents"
                    }
                } else {
                    "Waiting for Herdr…"
                },
                "muted",
                width,
            );
        }
        if self.top == 5 {
            p.put(2, 2, summary, "muted", width);
            p.put(
                2,
                3,
                if state.error.is_empty() {
                    "API token cost  ·  ~ estimated  ·  ≥ partial  ·  — unavailable".into()
                } else {
                    format!("Connection unavailable · {}", state.error)
                },
                if state.error.is_empty() {
                    "muted"
                } else {
                    "blocked"
                },
                width,
            );
            let label = if self.hide_completed {
                "[Show completed/stale]"
            } else {
                "[Hide completed/stale]"
            };
            if width >= label.len() + 4 {
                p.put(2, 4, label, "brand", label.len());
                self.completed_button = Some(Rect {
                    x: 2,
                    y: 4,
                    width: label.len(),
                    height: 1,
                });
                p.put(
                    label.len() + 4,
                    4,
                    format!(
                        "{} / {} {} shown · d toggle",
                        self.items.len(),
                        state.agents.len(),
                        if self.subagents {
                            "subagents"
                        } else {
                            "agents"
                        }
                    ),
                    "muted",
                    width.saturating_sub(label.len() + 4),
                );
            }
        }
        if width < 12 || height < 7 || self.compact && height < 8 {
            p.put(
                0,
                2.min(height.saturating_sub(1)),
                "Enlarge terminal",
                "muted",
                width,
            );
            return p.commands;
        }
        if self.items.is_empty() && self.artifacts_area.is_none() {
            p.put(
                2,
                (self.top + 1).max(height / 2),
                if self.subagents && self.hide_completed && self.query.is_empty() {
                    "No active subagents · Show completed/stale to restore cards"
                } else if self.subagents && self.query.is_empty() {
                    "No subagents yet · a toggles this agent / all agents"
                } else if self.attention_active() && self.query.is_empty() {
                    "No agents need attention · f shows all agents"
                } else if self.hide_completed && self.query.is_empty() {
                    "No active agents · Show completed/stale to restore cards"
                } else if self.query.is_empty() {
                    "Waiting for agents in this session"
                } else {
                    "No agents match this filter"
                },
                "muted",
                width,
            );
        }
        let empty = Metrics::default();
        if self.compact && !self.visible.is_empty() {
            sidebar::draw_section(
                &mut p.commands,
                Rect {
                    x: 0,
                    y: self.top,
                    width,
                    height: 2 + self.visible.len() * COMPACT_CARD_ROWS,
                },
                if self.subagents {
                    "Subagents"
                } else {
                    "Agents"
                },
                "border",
            );
        }
        for (i, original) in self.visible.iter().zip(&self.geometry.rects) {
            let a = &state.agents[*i];
            let r = Rect {
                y: original.y + self.top,
                ..*original
            };
            let (x, y, w, h) = (r.x, r.y, r.width, r.height);
            let selected = a.pane_id == self.selected;
            let m = state.metrics.get(&a.pane_id).unwrap_or(&empty);
            let phase = phase(&a.status, m);
            // Failed subagents share the `blocked` colors but are not waiting on input.
            let phase = if self.subagents && phase == "blocked" {
                "failed"
            } else {
                phase
            };
            // Use the same number and heading as the full cards.
            let number = a.number.parse::<usize>().unwrap_or(i + 1);
            let (heading, subtitle) = if self.subagents {
                (&a.name, &a.title)
            } else {
                (&a.title, &a.name)
            };
            if self.compact {
                let title = format!("• {number:02}  {heading}");
                if selected {
                    p.put(
                        x,
                        y,
                        padded(&title, w),
                        format!("selection:{}", status(&a.status)),
                        w,
                    );
                } else {
                    p.put(x, y, title, "card-title", w);
                }
                let tick = (self.motion && a.status == "working").then_some(tick);
                p.compact_card(Rect { y: y + 1, ..r }, a, m, phase, selected, tick);
                continue;
            }
            if w < 4 || h < 4 {
                continue;
            }
            let (model, effort) = m.model_and_effort();
            let speed = if m.codex_fast == Some(true) {
                " fast"
            } else {
                ""
            };
            let shown_children: std::borrow::Cow<'_, [Subagent]> = if self.hide_completed {
                std::borrow::Cow::Owned(
                    m.subagents
                        .iter()
                        .filter(|c| !completed_or_stale(&c.status))
                        .cloned()
                        .collect(),
                )
            } else {
                std::borrow::Cow::Borrowed(&m.subagents)
            };
            let badge = badge(phase);
            let ss = status(&a.status);
            let border = if selected {
                format!("focus:{ss}")
            } else if matches!(a.status.as_str(), "working" | "blocked" | "done") {
                a.status.clone()
            } else {
                "border".into()
            };
            let settled = matches!(a.status.as_str(), "done" | "idle") && !selected;
            let (tl, hor, tr, bl, br, ver) = if selected {
                ("╔", "═", "╗", "╚", "╝", "║")
            } else {
                ("╭", "─", "╮", "╰", "╯", "│")
            };
            p.put(x, y, format!("{tl}{}{tr}", hor.repeat(w - 2)), &border, w);
            p.put(
                x,
                y + h - 1,
                format!("{bl}{}{br}", hor.repeat(w - 2)),
                &border,
                w,
            );
            for row in 1..h - 1 {
                p.put(x, y + row, ver, &border, 1);
                p.put(x + w - 1, y + row, ver, &border, 1);
            }
            if selected {
                let tag = if w >= 30 { " SELECTED " } else { "" };
                let title = padded(&format!(" ▶ {number:02}  {heading} "), w - 4 - tag.len()) + tag;
                p.put(x + 2, y, title, format!("selection:{ss}"), w - 4);
            } else {
                p.put(
                    x + 2,
                    y,
                    format!("   {number:02}  {heading} "),
                    if !self.subagents {
                        "card-title"
                    } else if matches!(a.status.as_str(), "working" | "blocked" | "done") {
                        &border
                    } else {
                        "title"
                    },
                    w - 5,
                );
            }
            let harness = harness(&a.kind);
            p.put(
                x + 2,
                y + 1,
                crate::visuals::icon(&harness, &self.icons),
                format!("harness:{harness}"),
                1,
            );
            let mut model_label = model_effort(model, effort);
            model_label.push_str(speed);
            p.put(
                x + 4,
                y + 1,
                model_label,
                if settled { "settled" } else { "title" },
                w - 6,
            );
            let review_lead = (!a.review_lead.is_empty())
                .then(|| {
                    state
                        .agents
                        .iter()
                        .find(|lead| lead.pane_id == a.review_lead)
                })
                .flatten();
            if let Some(lead) = review_lead {
                let label = if lead.number.is_empty() {
                    format!("{subtitle} · Review for {} · g jump", lead.title)
                } else {
                    format!(
                        "{subtitle} · Review for {} {} · g jump",
                        lead.number, lead.title
                    )
                };
                p.inside(r, 2, label, "title");
            } else if !a.review_ready.is_empty() {
                p.inside(
                    r,
                    2,
                    format!("{subtitle} · Review back · x clear · {}", a.review_ready),
                    "done",
                );
            } else {
                p.inside(r, 2, subtitle, if settled { "settled" } else { "title" });
            }
            let age = duration(m.started_at.map(|t| m.ended_at.unwrap_or(now) - t));
            let last_age = duration(m.call_at.map(|t| now - t));
            let mut call = if m.last_call.is_empty() {
                "Not available".into()
            } else {
                m.last_call.clone()
            };
            if let Some(done) = m.call_done {
                call += if done {
                    "  ·  returned"
                } else {
                    "  ·  called"
                };
            }
            let msg = if m.last_message.is_empty() {
                "Message unavailable".into()
            } else {
                format!("» {}", m.last_message)
            };
            if self.zoom && !m.subagents.is_empty() && h < 17 {
                p.inside(
                    r,
                    3,
                    format!("{age} · {} · {} tokens", cost_label(m), tokens(m)),
                    "muted",
                );
                p.inside(r, 4, format!("{badge} · {}", a.workspace), ss);
            } else if h >= 12 {
                let blen = badge.chars().count();
                p.put(
                    x + 2,
                    y + 3,
                    &a.workspace,
                    "muted",
                    w.saturating_sub(blen + 6).max(1),
                );
                if w > blen + 8 {
                    p.put(x + w - blen - 2, y + 3, badge, ss, blen);
                }
                p.core(
                    Rect {
                        x: x + 2,
                        y: y + 4,
                        width: w - 4,
                        height: if h >= 14 { 2 } else { 1 },
                    },
                    phase,
                    &a.pane_id,
                    tick,
                    self.motion,
                    None,
                );
                let cr = if h >= 14 { 6 } else { 5 };
                let latest = if m.last_call.is_empty() {
                    "Latest call —".into()
                } else {
                    format!("▸ {call}")
                };
                let right = if m.call_at.is_none() {
                    String::new()
                } else if m.call_source == "screen" {
                    format!("seen {last_age}")
                } else {
                    format!("{last_age} ago")
                };
                let len = right.chars().count();
                p.put(
                    x + 2,
                    y + cr,
                    latest,
                    if settled {
                        "settled"
                    } else if !m.last_call.is_empty() {
                        "accent"
                    } else {
                        "muted"
                    },
                    w.saturating_sub(4 + len + if right.is_empty() { 0 } else { 2 }),
                );
                if w >= 40 {
                    p.put(x + w - len - 2, y + cr, right, "muted", len);
                } else if h < 14 {
                    p.inside(
                        r,
                        6,
                        if m.call_at.is_some() {
                            format!("Last call {last_age}")
                        } else {
                            String::new()
                        },
                        "muted",
                    );
                }
                p.inside(r, 7, &msg, if settled { "settled" } else { "normal" });
                if !m.subagents.is_empty() && h < 14 {
                    p.inside(
                        r,
                        6,
                        format!(
                            "↳ {} subagent{} · z details · s cards",
                            m.subagents.len(),
                            if m.subagents.len() != 1 { "s" } else { "" }
                        ),
                        "accent",
                    );
                }
                p.put(x + 1, y + 8, "─".repeat(w - 2), "border", w - 2);
                let column = (w - 4) / 3;
                for (off, label, value) in [
                    (0, "SESSION", age.clone()),
                    (
                        column,
                        if m.subagents.is_empty() || column < 15 {
                            "TOKENS"
                        } else {
                            "SESSION TOKENS"
                        },
                        tokens(m),
                    ),
                    (
                        column * 2,
                        if m.codex_thread_cost.is_some() {
                            "THREAD COST"
                        } else if !m.subagents.is_empty() {
                            if m.cost.is_some() {
                                "REPORTED COST"
                            } else {
                                "COMBINED COST"
                            }
                        } else if costs::total(m).estimated {
                            "EST. COST"
                        } else {
                            "API COST"
                        },
                        if costs::total(m).amount.is_some() {
                            cost_label(m)
                        } else {
                            "Unavailable".into()
                        },
                    ),
                ] {
                    p.put(x + 2 + off, y + 9, label, "muted", column);
                    p.put(
                        x + 2 + off,
                        y + 10,
                        value,
                        if settled { "settled" } else { "metric" },
                        column,
                    );
                }
                if h >= 14 {
                    if !m.subagents.is_empty() {
                        p.inside(r, 11, costs::breakdown(m), "muted");
                        if !self.zoom || h < 17 {
                            let (lines, _, _) = children_lines(
                                &shown_children,
                                w - 4,
                                h.saturating_sub(13 + usize::from(!m.issue.is_empty())),
                                now,
                                0,
                                false,
                            );
                            for (row, (text, style)) in lines.iter().enumerate() {
                                p.inside(r, row + 12, text, style);
                            }
                        }
                    } else {
                        p.inside(r, 12, "TRAIL", "muted");
                        if m.trail.is_empty() {
                            p.put(x + 8, y + 12, "—", "muted", 1);
                        } else {
                            let take = ((w.saturating_sub(12)) / 2).max(1);
                            for (off, entry) in m
                                .trail
                                .iter()
                                .skip(m.trail.len().saturating_sub(take))
                                .enumerate()
                            {
                                let (glyph, style) = tool_glyph(&entry.name);
                                p.put(
                                    x + 8 + off * 2,
                                    y + 12,
                                    glyph,
                                    if entry.error { "failed" } else { style },
                                    1,
                                );
                            }
                        }
                    }
                    if !m.issue.is_empty() {
                        p.inside(r, h - 2, format!("! {}", m.issue), "blocked");
                    }
                }
            } else {
                p.inside(
                    r,
                    3,
                    format!("Last  {call}"),
                    if m.last_call.is_empty() {
                        "muted"
                    } else {
                        "accent"
                    },
                );
                p.inside(
                    r,
                    4,
                    format!(
                        "Time  {age}  ·  {} {last_age}",
                        if m.call_source == "screen" {
                            "Seen"
                        } else {
                            "Call"
                        }
                    ),
                    "muted",
                );
                p.inside(
                    r,
                    5,
                    format!(
                        "{}   {}  ·  {} tokens",
                        if m.codex_thread_cost.is_some() {
                            "Thread"
                        } else {
                            "API"
                        },
                        if costs::total(m).amount.is_some() {
                            cost_label(m)
                        } else {
                            "Unavailable".into()
                        },
                        tokens(m)
                    ),
                    "metric",
                );
                let blen = badge.chars().count();
                p.put(x + 2, y + 6, badge, ss, blen);
                let compact_motion = self.motion && a.status == "working" && h >= 8 && w >= 16;
                if w > blen + 8 && !(compact_motion && h == 8) {
                    let detail = if !m.subagents.is_empty() {
                        format!(
                            "↳ {} subagent{} · z",
                            m.subagents.len(),
                            if m.subagents.len() != 1 { "s" } else { "" }
                        )
                    } else if h >= 9 {
                        a.workspace.clone()
                    } else {
                        msg.clone()
                    };
                    p.put(x + blen + 4, y + 6, detail, "muted", w - blen - 6);
                }
                if !compact_motion || h > 9 {
                    p.inside(r, 7, &msg, "muted");
                }
                if compact_motion {
                    let inset = if h == 8 { blen + 4 } else { 2 };
                    p.core(
                        Rect {
                            x: x + inset,
                            y: y + h - 2,
                            width: w - inset - 2,
                            height: 1,
                        },
                        phase,
                        &a.pane_id,
                        tick,
                        true,
                        None,
                    );
                }
            }
            if self.zoom && !m.subagents.is_empty() && h >= 8 {
                let last = h - 2 - usize::from(!m.issue.is_empty());
                let reserve = if h >= 22 { 3 } else { 0 };
                let start = if h >= 17 { 12 } else { 5 };
                let (lines, capacity, offset) = children_lines(
                    &shown_children,
                    w - 4,
                    (last - reserve + 1).saturating_sub(start),
                    now,
                    self.child_offset(),
                    true,
                );
                self.child_offsets.insert(a.pane_id.clone(), offset);
                self.child_capacity = capacity;
                self.child_count = shown_children.len();
                for (row, (text, style)) in lines.iter().enumerate() {
                    p.inside(r, start + row, text, style);
                }
                let mut row = start + lines.len();
                let mut details = vec![
                    ("DETAILS".into(), "muted"),
                    (
                        format!(
                            "Metrics source   {}",
                            if m.source.is_empty() {
                                "Herdr status"
                            } else {
                                &m.source
                            }
                        ),
                        "muted",
                    ),
                ];
                if !m.call_detail.is_empty() {
                    details.push((format!("Tool target      {}", m.call_detail), "normal"));
                }
                details.extend([
                    (format!("API cost         {}", cost_detail(m)), "muted"),
                    (
                        if m.tokens_partial {
                            "Token coverage   Partial transcript · lower bound"
                        } else {
                            "Token count      Includes input, output and cached input"
                        }
                        .into(),
                        "muted",
                    ),
                    (
                        if costs::total(m).partial && m.cost.is_none() {
                            "Cost coverage    Partial usage/model history · lower bound".into()
                        } else {
                            format!(
                                "Model / effort   {}@{}{speed}",
                                if model.is_empty() {
                                    "Not reported"
                                } else {
                                    model
                                },
                                if effort.is_empty() { "?" } else { effort }
                            )
                        },
                        "muted",
                    ),
                    (
                        format!(
                            "Latest call      {}",
                            if m.call_source == "screen" {
                                "Terminal observation"
                            } else if !m.call_source.is_empty() {
                                "Session transcript"
                            } else {
                                "Not reported"
                            }
                        ),
                        "muted",
                    ),
                ]);
                for (text, style) in details
                    .iter()
                    .take((last - reserve + 1).saturating_sub(row))
                {
                    p.inside(r, row, text, *style);
                    row += 1;
                }
                if reserve > 0 {
                    p.inside(
                        r,
                        row,
                        format!(
                            "LATEST ASSISTANT MESSAGE  {}",
                            m.message_at
                                .map(|t| format!("{} ago", duration(Some(now - t))))
                                .unwrap_or_default()
                        ),
                        "muted",
                    );
                    let lines = wrap_cells(
                        if m.last_message.is_empty() {
                            "Message unavailable"
                        } else {
                            &m.last_message
                        },
                        w - 4,
                    );
                    let available = 6.min(last.saturating_sub(row));
                    for (idx, line) in lines.iter().take(available).enumerate() {
                        p.inside(
                            r,
                            row + 1 + idx,
                            if idx == available - 1 && lines.len() > available {
                                clip(line, w - 5, false) + "…"
                            } else {
                                line.clone()
                            },
                            "normal",
                        );
                    }
                }
            } else if self.zoom && h >= 23 {
                p.inside(r, 14, "DETAILS", "muted");
                let observed = if m.status_since != 0.0 {
                    duration(Some(now - m.status_since))
                } else {
                    "—".into()
                };
                p.inside(
                    r,
                    15,
                    format!("Status observed  ≥{observed}   ·   {}", a.pane_id),
                    "normal",
                );
                p.inside(
                    r,
                    16,
                    format!(
                        "Model / effort   {}@{}{speed}",
                        if model.is_empty() {
                            "Not reported"
                        } else {
                            model
                        },
                        if effort.is_empty() { "?" } else { effort }
                    ),
                    "normal",
                );
                p.inside(
                    r,
                    17,
                    format!(
                        "Metrics source   {}",
                        if m.source.is_empty() {
                            "Herdr status"
                        } else {
                            &m.source
                        }
                    ),
                    "normal",
                );
                p.inside(
                    r,
                    18,
                    format!(
                        "Latest call      {}",
                        if m.call_source == "screen" {
                            "Terminal observation"
                        } else if !m.call_source.is_empty() {
                            "Session transcript"
                        } else {
                            "Not reported"
                        }
                    ),
                    "normal",
                );
                let extra = usize::from(!m.call_detail.is_empty() && h >= 28);
                if extra > 0 {
                    p.inside(
                        r,
                        19,
                        format!("Tool target      {}", m.call_detail),
                        "normal",
                    );
                }
                p.inside(
                    r,
                    19 + extra,
                    format!("API cost         {}", cost_detail(m)),
                    "muted",
                );
                p.inside(
                    r,
                    20 + extra,
                    "Token count      Includes input, output and cached input",
                    "muted",
                );
                if m.tokens_partial {
                    p.inside(
                        r,
                        21 + extra,
                        "Token coverage   Partial transcript · shown as a lower bound",
                        "muted",
                    );
                } else if m.estimate_partial && m.cost.is_none() {
                    p.inside(
                        r,
                        21 + extra,
                        "Cost coverage    Partial usage/model history · shown as a lower bound",
                        "muted",
                    );
                }
                if h >= 27 {
                    let mr = 22 + extra;
                    p.inside(
                        r,
                        mr,
                        format!(
                            "LATEST ASSISTANT MESSAGE  {}",
                            m.message_at
                                .map(|t| format!("{} ago", duration(Some(now - t))))
                                .unwrap_or_default()
                        ),
                        "muted",
                    );
                    let lines = wrap_cells(
                        if m.last_message.is_empty() {
                            "Message unavailable"
                        } else {
                            &m.last_message
                        },
                        w - 4,
                    );
                    let available = 6.min(h.saturating_sub(mr + 2));
                    for (row, line) in lines.iter().take(available).enumerate() {
                        p.inside(
                            r,
                            mr + 1 + row,
                            if row == available - 1 && lines.len() > available {
                                clip(line, w - 5, false) + "…"
                            } else {
                                line.clone()
                            },
                            "normal",
                        );
                    }
                }
            }
            if self.zoom && !self.subagents {
                let links = integrations::LINKS
                    .iter()
                    .zip(&a.links)
                    .filter_map(|((_, key, label), url)| Some((key, label, url.as_deref()?)));
                for (row, (key, label, url)) in links.rev().take(h.saturating_sub(8)).enumerate() {
                    p.inside(
                        r,
                        h - 2 - row,
                        padded(&format!("[{key}] {label} {url}"), w - 4),
                        "title",
                    );
                }
            }
        }
        if self.searching || !self.query.is_empty() {
            p.put(
                0,
                height - 2,
                format!(
                    "  / {}{}",
                    self.query,
                    if self.searching { "▏" } else { "" }
                ),
                "selected",
                width,
            );
        } else if !self.message.is_empty() {
            p.put(
                0,
                height - 2,
                format!("  {}", self.message),
                "blocked",
                width,
            );
        } else if !self.compact
            && let Some(i) = self.items.get(self.index())
        {
            let a = &state.agents[*i];
            let m = state.metrics.get(&a.pane_id).unwrap_or(&empty);
            let detail = if !m.issue.is_empty() {
                &m.issue
            } else if state.errors.contains_key(&a.pane_id) {
                "Activity read unavailable"
            } else if !m.source.is_empty() {
                &m.source
            } else {
                "Herdr status"
            };
            let children = if m.subagents.is_empty() {
                String::new()
            } else {
                format!(
                    " · subagents {} · z details · s cards",
                    children_summary(&m.subagents)
                )
            };
            p.put(
                0,
                height - 2,
                format!("  {}{children} · {}  /  {detail}", a.name, a.workspace),
                "muted",
                width,
            );
        }
        let mut legend = "  ↑↓←→ select   Enter/click open   z details   s subagents   / filter   r refresh   Esc close";
        if self.page_count > 1 && !self.zoom {
            legend = "  Arrows select  Enter/click open  PgUp/PgDn pages  z details  s subagents  / filter  Esc close";
        }
        if self.searching {
            legend = "  Type to filter   Enter finish   Esc clear filter";
        } else if self.artifacts_selected {
            legend = "  Arrows select   Click an artifact to open it   Esc close";
        } else if self.zoom && self.child_count > 0 {
            legend = "  PgUp/PgDn scroll subagents   ←→ agent   Enter open   z grid   / filter   Esc back";
        } else if self.subagents {
            legend = if self.scope.is_empty() {
                "  ↑↓←→ select   Enter open parent   z details   a this agent   / filter   s/Esc agents"
            } else {
                "  ↑↓←→ select   Enter open parent   z details   a all agents   / filter   s/Esc agents"
            };
        }
        if !self.searching && !self.subagents && width >= 30 {
            legend = if width < 100 {
                "  f attention   c recent   z details   Enter open   Esc close"
            } else if self.zoom && self.child_count > 0 {
                "  f attention   c recent   PgUp/PgDn scroll subagents   ←→ agent   Enter open   z grid   Esc back"
            } else {
                "  f attention   c recent   ↑↓←→ select   Enter open   z details   s subagents   / filter   Esc close"
            };
        }
        if self.pinned {
            legend = legend
                .strip_suffix("Esc close")
                .unwrap_or(legend)
                .trim_end();
        }
        p.put(0, height - 1, legend, "muted", width);
        p.commands
    }
    pub fn draw_recent(
        entries: &[Completion],
        selected: usize,
        width: usize,
        height: usize,
        now: f64,
    ) -> Vec<Draw> {
        let mut p = Painter {
            width,
            height,
            commands: Vec::new(),
        };
        p.put(1, 0, "RECENT COMPLETIONS", "brand", width.saturating_sub(1));
        if entries.is_empty() {
            p.put(
                1,
                2,
                "No completions recorded in this session",
                "muted",
                width.saturating_sub(1),
            );
        } else {
            let capacity = height.saturating_sub(4).max(1);
            let start = selected / capacity * capacity;
            for (index, entry) in entries.iter().enumerate().skip(start).take(capacity) {
                let active = index == selected;
                let number = entry
                    .number
                    .parse::<usize>()
                    .map_or("--".into(), |n| format!("{n:02}"));
                let elapsed = duration(Some((now - entry.unix_ms as f64 / 1000.0).max(0.0)));
                p.put(
                    1,
                    index - start + 2,
                    format!(
                        "{} {number}  {} · {} · {elapsed} ago",
                        if active { "▶" } else { " " },
                        entry.title,
                        entry.workspace
                    ),
                    if active { "selection:done" } else { "muted" },
                    width.saturating_sub(1),
                );
            }
        }
        p.put(
            1,
            height.saturating_sub(1),
            "↑↓ Select   Enter jump to live pane   Esc back",
            "muted",
            width.saturating_sub(1),
        );
        p.commands
    }
}

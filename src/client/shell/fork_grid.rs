//! A client-owned Agent Grid terminal shared by all tabs and workspaces.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use bytes::Bytes;
use crossterm::event::{KeyEventKind, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{backend::TestBackend, buffer::Buffer, layout::Rect, Terminal};
use tokio::sync::{mpsc, Notify};

use super::{ClientShellConfig, ClientShellInput, ClientShellMode, ClientShellState};
use crate::events::AppEvent;
use crate::input::mouse::Position;
use crate::pane::{AgentDetection, PaneLaunchEnv};
use crate::raw_input::RawInputEvent;
use crate::render_signal::RenderSignal;
use crate::terminal::TerminalRuntime;

const MIN_GRID_WIDTH: u16 = 36;
const MIN_GRID_HEIGHT: u16 = 10;
const MIN_MAIN_WIDTH: u16 = 60;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GridConfig {
    command: PathBuf,
    #[serde(default = "default_width")]
    width: u16,
    #[serde(default)]
    side: GridSide,
    #[serde(default = "default_toggle_key", deserialize_with = "parse_toggle_key")]
    toggle_key: crate::config::ActionKeybinds,
    #[serde(skip)]
    hidden: bool,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum GridSide {
    Left,
    #[default]
    Right,
}

fn default_width() -> u16 {
    52
}

fn default_toggle_key() -> crate::config::ActionKeybinds {
    crate::config::ActionKeybinds::from_labels(&["cmd+g".into()])
        .expect("default Agent Grid binding parses")
}

fn parse_toggle_key<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<crate::config::ActionKeybinds, D::Error> {
    let label = <String as serde::Deserialize>::deserialize(deserializer)?;
    crate::config::ActionKeybinds::from_labels(&[label]).map_err(serde::de::Error::custom)
}

impl GridConfig {
    pub(super) fn load(config_path: &Path) -> Option<Self> {
        let path = config_path.with_file_name("agent-grid.toml");
        let contents = match std::fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "could not read Agent Grid configuration");
                return None;
            }
        };
        match toml::from_str::<Self>(&contents) {
            Ok(config) if config.command.is_absolute() && config.width >= MIN_GRID_WIDTH => {
                Some(config)
            }
            Ok(_) => {
                tracing::warn!(path = %path.display(), "Agent Grid requires an absolute command path and width of at least {MIN_GRID_WIDTH}");
                None
            }
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "invalid Agent Grid configuration");
                None
            }
        }
    }
}

impl ClientShellConfig {
    fn max_grid_width(&self, cols: u16) -> u16 {
        let min_main = MIN_MAIN_WIDTH.max(self.mobile_width_threshold.saturating_add(1));
        cols.saturating_sub(min_main.saturating_add(1))
    }

    fn grid_area(&self, cols: u16, rows: u16) -> Option<Rect> {
        let config = self.fork_grid.as_ref().filter(|config| !config.hidden)?;
        let width = self
            .preferences
            .fork_grid_width
            .unwrap_or(config.width)
            .max(MIN_GRID_WIDTH)
            .min(self.max_grid_width(cols));
        (width >= MIN_GRID_WIDTH && rows >= MIN_GRID_HEIGHT).then(|| {
            let x = match config.side {
                GridSide::Left => 0,
                GridSide::Right => cols - width,
            };
            Rect::new(x, 0, width, rows)
        })
    }

    pub(super) fn main_area(&self, cols: u16, rows: u16) -> Rect {
        let Some(grid) = self.grid_area(cols, rows) else {
            return Rect::new(0, 0, cols, rows);
        };
        let x = if grid.x == 0 { grid.right() + 1 } else { 0 };
        Rect::new(x, 0, cols - grid.width - 1, rows)
    }
}

fn grid_divider(area: Rect) -> u16 {
    if area.x == 0 {
        area.right()
    } else {
        area.x - 1
    }
}

#[derive(Default)]
pub(super) struct PinnedGrid {
    process: Option<GridProcess>,
    message: Option<String>,
    focused: bool,
    last_focus_title: Option<String>,
    pressed: Option<MouseButton>,
    drag_start_width: Option<u16>,
}

struct GridProcess {
    runtime: TerminalRuntime,
    events: mpsc::Receiver<AppEvent>,
    dirty: Arc<RenderSignal>,
    terminal: Terminal<TestBackend>,
}

impl GridProcess {
    fn start(config: &GridConfig, area: Rect) -> std::io::Result<Self> {
        let terminal = match Terminal::new(TestBackend::new(area.width, area.height)) {
            Ok(terminal) => terminal,
            Err(error) => match error {},
        };
        let (tx, events) = mpsc::channel(32);
        let dirty = Arc::new(RenderSignal::new());
        let launch_env = PaneLaunchEnv::from_extra(vec![(
            "HERDR_PLUGIN_STATE_DIR".to_string(),
            crate::plugin_paths::plugin_state_dir("herdr-agent-grid")
                .to_string_lossy()
                .into_owned(),
        )])
        .without_pane_identity();
        let runtime = TerminalRuntime::spawn_argv_command(
            crate::layout::PaneId::alloc(),
            area.height,
            area.width,
            std::env::current_dir()?,
            &[
                config.command.to_string_lossy().into_owned(),
                "--stay".to_string(),
            ],
            &launch_env,
            AgentDetection::Disabled,
            0,
            Default::default(),
            None,
            tx,
            Arc::new(Notify::new()),
            Arc::clone(&dirty),
        )?;
        dirty.request_generic();
        Ok(Self {
            runtime,
            events,
            dirty,
            terminal,
        })
    }

    fn render(&mut self, buffer: &mut Buffer, area: Rect) {
        let old = self.terminal.backend().buffer().area;
        let resized = (old.width, old.height) != (area.width, area.height);
        if resized {
            self.runtime.resize(area.height, area.width, 0, 0);
            self.terminal.backend_mut().resize(area.width, area.height);
        }
        if resized || self.dirty.is_pending() {
            self.dirty.take();
            let _ = self.terminal.draw(|frame| {
                self.runtime.render(frame, frame.area(), false);
            });
        }
        let source = self.terminal.backend().buffer();
        for row in 0..area.height {
            for col in 0..area.width {
                buffer[(area.x + col, area.y + row)].clone_from(&source[(col, row)]);
            }
        }
    }
}

impl Drop for PinnedGrid {
    fn drop(&mut self) {
        if let Some(process) = self.process.take() {
            process.runtime.shutdown();
        }
    }
}

impl PinnedGrid {
    pub(super) fn render(
        &mut self,
        config: &ClientShellConfig,
        buffer: &mut Buffer,
        cols: u16,
        rows: u16,
    ) {
        let grid = self;
        let Some(area) = config.grid_area(cols, rows) else {
            grid.focused = false;
            grid.pressed = None;
            grid.drag_start_width = None;
            return;
        };
        if let (None, None, Some(config)) = (&grid.process, &grid.message, &config.fork_grid) {
            match GridProcess::start(config, area) {
                Ok(process) => grid.process = Some(process),
                Err(error) => grid.message = Some(format!("Agent Grid failed to start: {error}")),
            }
        }
        let palette = &config.palette;
        let divider = if grid.focused || grid.drag_start_width.is_some() {
            palette.accent
        } else {
            palette.surface_dim
        };
        let divider_x = grid_divider(area);
        for row in 0..area.height {
            buffer[(divider_x, row)].set_symbol("│").set_fg(divider);
        }
        if let Some(process) = &mut grid.process {
            process.render(buffer, area);
        } else if let Some(message) = &grid.message {
            buffer.set_stringn(
                area.x + 1,
                1,
                message,
                (area.width - 1).into(),
                palette.text,
            );
        }
    }
}

impl ClientShellState {
    fn reconcile_grid_focus(&mut self) -> bool {
        let grid = &mut self.fork_grid;
        if !grid.focused {
            return false;
        }
        let title = grid
            .process
            .as_ref()
            .and_then(|p| p.runtime.terminal_title());
        let pane = self
            .snapshot
            .as_deref()
            .and_then(|s| s.focused_pane_id.as_deref());
        grid.release_focus(title, pane)
    }

    fn handle_grid_toggle_key(
        &mut self,
        key: &crate::input::TerminalKey,
        outcome: &mut ClientShellInput,
    ) -> bool {
        let Some(config) = self.config.fork_grid.as_mut() else {
            return false;
        };
        let prefix = self.mode == ClientShellMode::Prefix;
        if !(config.toggle_key.matches_direct_key(key)
            || prefix && config.toggle_key.matches_prefix_key(key))
        {
            return false;
        }
        if key.kind == KeyEventKind::Press {
            config.hidden = !config.hidden;
            self.fork_grid.focused = false;
            self.fork_grid.pressed = None;
            self.fork_grid.drag_start_width = None;
            if !config.hidden && self.fork_grid.process.is_none() {
                self.fork_grid.message = None;
            }
            if prefix {
                self.mode = self.copy_or_terminal_mode();
                self.reconcile_input_source();
            }
            if self.last_composed_size.is_none_or(|(cols, rows)| {
                rows >= MIN_GRID_HEIGHT && self.config.max_grid_width(cols) >= MIN_GRID_WIDTH
            }) {
                self.invalidate_pane_surface();
                outcome.resize = true;
            }
            outcome.repaint = true;
        }
        true
    }

    pub(crate) fn tick_fork_grid(&mut self) -> bool {
        let Some(process) = &mut self.fork_grid.process else {
            return false;
        };
        let mut exited = false;
        while let Ok(event) = process.events.try_recv() {
            exited |= matches!(event, AppEvent::PaneDied { .. });
        }
        if exited {
            if let Some(process) = self.fork_grid.process.take() {
                process.runtime.shutdown();
            }
            self.fork_grid.focused = false;
            self.fork_grid.last_focus_title = None;
            self.fork_grid.pressed = None;
            self.fork_grid.message = Some("Agent Grid closed. Reattach to reopen.".into());
            return true;
        }
        let repaint = process.dirty.is_pending()
            && self
                .last_composed_size
                .is_some_and(|(cols, rows)| self.config.grid_area(cols, rows).is_some());
        self.reconcile_grid_focus() | repaint
    }

    pub(super) fn handle_fork_grid_input(
        &mut self,
        event: &RawInputEvent,
        outcome: &mut ClientShellInput,
    ) -> bool {
        if matches!(event, RawInputEvent::Key(key) if self.handle_grid_toggle_key(key, outcome)) {
            return true;
        }
        if self.mode != ClientShellMode::Terminal
            || self.overlay.is_some()
            || self.popup_terminal_id.is_some()
            || self.popup_pending
        {
            return false;
        }
        let Some((cols, rows)) = self.last_composed_size else {
            return false;
        };
        let Some(area) = self.config.grid_area(cols, rows) else {
            return false;
        };
        if let RawInputEvent::Mouse(mouse) = event {
            if self.chrome_drag.is_some()
                || self.pane_mouse_gesture.is_some()
                || self.tab_press.is_some()
                || self.workspace_press.is_some()
                || self
                    .selection
                    .as_ref()
                    .is_some_and(crate::selection::Selection::is_dragging)
            {
                return false;
            }
            if self.handle_grid_divider(*mouse, cols, area, outcome) {
                return true;
            }
            let grid = &mut self.fork_grid;
            if grid.process.is_none() {
                return false;
            }
            let inside = super::contains(area, (mouse.column, mouse.row));
            if matches!(mouse.kind, MouseEventKind::Down(_)) && grid.focused != inside {
                if inside {
                    grid.last_focus_title = grid
                        .process
                        .as_ref()
                        .and_then(|p| p.runtime.terminal_title());
                }
                grid.focused = inside;
                outcome.repaint = true;
            }
            return grid.mouse(*mouse, area, inside);
        }
        outcome.repaint |= self.reconcile_grid_focus();
        let grid = &mut self.fork_grid;
        let Some(process) = &grid.process else {
            return false;
        };
        if !grid.focused {
            return false;
        }
        let runtime = &process.runtime;
        match event {
            RawInputEvent::Key(key)
                if key.kind == KeyEventKind::Press
                    && (self.config.keybinds.matches_prefix(key)
                        || crate::input::resolve_direct_binding(
                            &self.config.keybinds.keybinds,
                            key,
                        )
                        .is_some()) =>
            {
                grid.focused = false;
                outcome.repaint = true;
                false
            }
            RawInputEvent::Key(key) => {
                let bytes = runtime.encode_terminal_key(key.clone());
                if !bytes.is_empty() {
                    let _ = runtime.try_send_bytes(bytes.into());
                }
                true
            }
            RawInputEvent::Text(text) => {
                let _ = runtime.try_send_bytes(Bytes::copy_from_slice(text.as_str().as_bytes()));
                true
            }
            RawInputEvent::Paste(text) => {
                let _ = runtime.try_send_paste(text.clone());
                true
            }
            _ => false,
        }
    }

    fn handle_grid_divider(
        &mut self,
        mouse: MouseEvent,
        cols: u16,
        area: Rect,
        outcome: &mut ClientShellInput,
    ) -> bool {
        match (mouse.kind, self.fork_grid.drag_start_width) {
            (MouseEventKind::Down(MouseButton::Left), None)
                if self.config.mouse_capture
                    && mouse.column == grid_divider(area)
                    && mouse.row < area.height =>
            {
                self.fork_grid.drag_start_width = Some(area.width);
                outcome.repaint = true;
            }
            (
                MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left),
                Some(start),
            ) => {
                let width = if area.x == 0 {
                    mouse.column
                } else {
                    cols.saturating_sub(mouse.column.saturating_add(1))
                }
                .clamp(MIN_GRID_WIDTH, self.config.max_grid_width(cols));
                if width != area.width {
                    self.config.preferences.fork_grid_width = Some(width);
                    self.invalidate_pane_surface();
                    outcome.resize = true;
                    outcome.repaint = true;
                }
                if mouse.kind == MouseEventKind::Up(MouseButton::Left) {
                    self.fork_grid.drag_start_width = None;
                    outcome.repaint = true;
                    if width != start {
                        self.persist_chrome_preferences(outcome);
                    }
                }
            }
            _ => return false,
        }
        true
    }
}

impl PinnedGrid {
    fn release_focus(&mut self, title: Option<String>, focused_pane: Option<&str>) -> bool {
        let Some(title) = title else { return false };
        // Wait until the client can route keystrokes to the pane the Grid activated.
        let target = title
            .strip_prefix("herdr-grid-focus:")
            .and_then(|title| title.split_once(':'))
            .map(|(_, pane)| pane);
        if !self.focused
            || target.is_none()
            || target != focused_pane
            || self.last_focus_title.as_ref() == Some(&title)
        {
            return false;
        }
        self.last_focus_title = Some(title);
        self.focused = false;
        true
    }

    fn mouse(&mut self, mouse: MouseEvent, area: Rect, inside: bool) -> bool {
        let Some(process) = &self.process else {
            return false;
        };
        let position = Position::Cell {
            column: mouse.column.clamp(area.x, area.right() - 1) - area.x,
            row: mouse.row.min(area.height - 1),
        };
        let runtime = &process.runtime;
        let bytes = match mouse.kind {
            MouseEventKind::Down(button) if inside => {
                self.pressed = Some(button);
                runtime.encode_mouse_button(mouse.kind, position, mouse.modifiers)
            }
            MouseEventKind::Up(button) if self.pressed == Some(button) => {
                self.pressed = None;
                runtime.encode_mouse_button(mouse.kind, position, mouse.modifiers)
            }
            MouseEventKind::Drag(button) if self.pressed == Some(button) => {
                runtime.encode_mouse_motion(mouse.kind, position, mouse.modifiers)
            }
            MouseEventKind::Moved if inside => {
                runtime.encode_mouse_motion(mouse.kind, position, mouse.modifiers)
            }
            MouseEventKind::ScrollUp
            | MouseEventKind::ScrollDown
            | MouseEventKind::ScrollLeft
            | MouseEventKind::ScrollRight
                if inside =>
            {
                runtime.encode_mouse_wheel(mouse.kind, position, mouse.modifiers)
            }
            _ => return false,
        };
        if let Some(bytes) = bytes {
            let _ = runtime.try_send_bytes(bytes.into());
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_releases_focus_once_per_successful_activation() {
        let mut grid = PinnedGrid::default();
        let title = "herdr-grid-focus:1:w1:p2";
        assert!(!grid.release_focus(Some(title.into()), Some("w1:p2")));
        grid.focused = true;
        assert!(!grid.release_focus(Some("Agent Grid".into()), Some("w1:p2")));
        assert!(!grid.release_focus(Some(title.into()), Some("w1:p1")));
        assert!(grid.focused);
        assert!(grid.release_focus(Some(title.into()), Some("w1:p2")));
        assert!(!grid.focused);
        grid.focused = true;
        assert!(!grid.release_focus(Some(title.into()), Some("w1:p2")));
        assert!(grid.focused);
        assert!(grid.release_focus(Some("herdr-grid-focus:2:w1:p2".into()), Some("w1:p2")));
        assert!(!grid.focused);
    }

    fn configured_shell() -> ClientShellConfig {
        let mut config = ClientShellConfig::from_config(&crate::config::Config::default());
        config.fork_grid = Some(GridConfig {
            command: PathBuf::new(),
            width: 52,
            side: GridSide::Right,
            toggle_key: default_toggle_key(),
            hidden: false,
        });
        config
    }

    #[test]
    fn fork_grid_reserves_the_same_columns_at_attach_and_during_layout() {
        let config = configured_shell();
        let initial = config.initial_surface_size(150, 40);
        let state = ClientShellState::new(config);
        let layout = state.layout(150, 40);
        let grid = state.config.grid_area(150, 40).expect("visible grid");
        assert_eq!(grid, Rect::new(98, 0, 52, 40));
        assert_eq!(initial, state.surface_size(150, 40));
        assert_eq!(layout.pane_surface.right(), grid.x - 1);
        assert_eq!(layout.tab_bar.right(), grid.x - 1);
    }

    #[test]
    fn fork_grid_yields_its_columns_in_a_small_window() {
        let config = configured_shell();
        assert_eq!(config.main_area(80, 25).width, 80);
        assert_eq!(config.main_area(150, 9).width, 150);
        let grid = config.grid_area(105, 25).expect("narrow grid");
        assert!((MIN_GRID_WIDTH..default_width()).contains(&grid.width));
        assert!(config.main_area(105, 25).width >= MIN_MAIN_WIDTH);
    }

    #[test]
    fn fork_grid_on_the_left_offsets_chrome_and_resizes_toward_the_panes() {
        let mut config = configured_shell();
        config.fork_grid = Some(
            toml::from_str("command = '/agent-grid'\nside = 'left'").expect("left grid config"),
        );
        let initial = config.initial_surface_size(150, 40);
        let mut state = ClientShellState::new(config);
        state.last_composed_size = Some((150, 40));
        let layout = state.layout(150, 40);
        assert_eq!(
            state.config.grid_area(150, 40),
            Some(Rect::new(0, 0, 52, 40))
        );
        assert_eq!(layout.sidebar.x, 53);
        assert_eq!(layout.tab_bar.x, layout.sidebar.right());
        assert_eq!(layout.pane_surface.x, layout.tab_bar.x);
        assert_eq!(layout.pane_surface.right(), 150);
        assert_eq!(initial, state.surface_size(150, 40));

        for (kind, column) in [
            (MouseEventKind::Down(MouseButton::Left), 52),
            (MouseEventKind::Drag(MouseButton::Left), 64),
            (MouseEventKind::Up(MouseButton::Left), 64),
        ] {
            let outcome = state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
                kind,
                column,
                row: 3,
                modifiers: crossterm::event::KeyModifiers::empty(),
            })]);
            assert!(outcome.repaint);
        }
        assert_eq!(state.layout(150, 40).sidebar.x, 65);
        assert_eq!(state.surface_size(150, 40).cols, initial.cols - 12);
        assert_eq!(state.config.preferences.fork_grid_width, Some(64));
    }

    #[test]
    fn fork_grid_divider_drag_resizes_both_surfaces_and_keeps_the_width() {
        let mut state = ClientShellState::new(configured_shell());
        state.last_composed_size = Some((150, 40));
        let initial = state.surface_size(150, 40);
        let mouse = |kind, column| {
            vec![RawInputEvent::Mouse(MouseEvent {
                kind,
                column,
                row: 3,
                modifiers: crossterm::event::KeyModifiers::empty(),
            })]
        };
        let down = state.handle_raw_events(mouse(MouseEventKind::Down(MouseButton::Left), 97));
        assert!(down.repaint);
        assert!(!down.resize);
        let drag = state.handle_raw_events(mouse(MouseEventKind::Drag(MouseButton::Left), 85));
        assert!(drag.resize);
        assert_eq!(state.surface_size(150, 40).cols, initial.cols - 12);
        assert_eq!(state.config.grid_area(150, 40).expect("grid").width, 64);
        let up = state.handle_raw_events(mouse(MouseEventKind::Up(MouseButton::Left), 85));
        assert!(!up.resize);
        assert!(state.fork_grid.drag_start_width.is_none());
        assert_eq!(state.config.preferences.fork_grid_width, Some(64));
        assert_eq!(
            state.config.initial_surface_size(150, 40),
            state.surface_size(150, 40)
        );
    }

    #[test]
    fn fork_grid_toggle_is_global_and_recovers_the_dragged_width() {
        use crossterm::event::{KeyCode, KeyModifiers};

        let mut config = configured_shell();
        config.preferences.fork_grid_width = Some(64);
        let mut state = ClientShellState::new(config);
        state.mode = ClientShellMode::Navigate;
        state.last_composed_size = Some((150, 40));
        let shown = state.surface_size(150, 40);
        let key = crate::input::TerminalKey::new(KeyCode::Char('g'), KeyModifiers::SUPER);
        let press = |kind| vec![RawInputEvent::Key(key.clone().with_kind(kind))];
        let hidden = state.handle_raw_events(press(KeyEventKind::Press));
        assert!(hidden.resize && hidden.repaint && hidden.actions.is_empty());
        assert_eq!(state.surface_size(150, 40).cols, shown.cols + 65);
        assert!(!state.handle_raw_events(press(KeyEventKind::Repeat)).resize);
        assert!(!state.handle_raw_events(press(KeyEventKind::Release)).resize);
        assert!(state.handle_raw_events(press(KeyEventKind::Press)).resize);
        assert_eq!(state.surface_size(150, 40), shown);
        assert_eq!(state.mode, ClientShellMode::Navigate);
        state.last_composed_size = Some((80, 25));
        assert!(!state.handle_raw_events(press(KeyEventKind::Press)).resize);
        assert_eq!(state.surface_size(150, 40).cols, shown.cols + 65);
    }
}

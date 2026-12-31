use crossterm::{
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, KeyCode, KeyEvent, KeyModifiers, MouseEventKind,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph},
};
use std::{
    env,
    io::{self, Read, Write},
    num::NonZeroU16,
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    thread,
    time::Duration,
};
use vt100::{Color as VtColor, Parser};

struct PtySession {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    output: Receiver<Vec<u8>>,
    parser: Parser,
    exit_status: Option<u32>,
    scroll_offset: usize,
    size: (u16, u16),
}

impl PtySession {
    fn new(id: usize, cwd: &std::path::Path, rows: u16, cols: u16) -> Result<Self, String> {
        let system = native_pty_system();
        let pair = system
            .openpty(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| format!("cannot create terminal pane: {error}"))?;

        let executable = env::current_exe().map_err(|error| error.to_string())?;
        let mut command = CommandBuilder::new(executable);
        command.arg("shell");
        command.cwd(cwd);
        command.env(
            "TERM",
            env::var("TERM").unwrap_or_else(|_| "xterm-256color".into()),
        );
        command.env(
            "COLORTERM",
            env::var("COLORTERM").unwrap_or_else(|_| "truecolor".into()),
        );
        command.env("MILI_PANE_ID", id.to_string());
        command.env("MILI_WORKSPACE", "1");

        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| format!("cannot start pane shell: {error}"))?;
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|error| format!("cannot read pane terminal: {error}"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|error| format!("cannot write pane terminal: {error}"))?;
        let master = pair.master;
        let (sender, output) = mpsc::channel();

        thread::Builder::new()
            .name(format!("mili-pty-{id}"))
            .spawn(move || {
                let mut buffer = [0_u8; 8192];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(size) => {
                            if sender.send(buffer[..size].to_vec()).is_err() {
                                break;
                            }
                        }
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            })
            .map_err(|error| format!("cannot start terminal reader: {error}"))?;

        Ok(Self {
            master,
            writer,
            child,
            output,
            parser: Parser::new(
                NonZeroU16::new(rows.max(1)).expect("rows are clamped"),
                NonZeroU16::new(cols.max(1)).expect("columns are clamped"),
                10_000,
            ),
            exit_status: None,
            scroll_offset: 0,
            size: (rows.max(1), cols.max(1)),
        })
    }

    fn send(&mut self, bytes: &[u8]) {
        if self.exit_status.is_some() {
            return;
        }
        if let Err(error) = self
            .writer
            .write_all(bytes)
            .and_then(|_| self.writer.flush())
        {
            self.exit_status = Some(1);
            eprintln!("mx: pane input failed: {error}");
        }
    }

    fn poll(&mut self) {
        while let Ok(bytes) = self.output.try_recv() {
            self.parser.process(&bytes);
        }
        if self.scroll_offset > 0 {
            let max_scroll = self.parser.screen().scrollback_len();
            self.scroll_offset = self.scroll_offset.min(max_scroll);
            self.parser.screen_mut().set_scrollback(self.scroll_offset);
        }
        if self.exit_status.is_none()
            && let Ok(Some(status)) = self.child.try_wait()
        {
            self.exit_status = Some(status.exit_code());
        }
    }

    fn scroll_up(&mut self, rows: usize) {
        self.scroll_offset = (self.scroll_offset + rows).min(self.parser.screen().scrollback_len());
        self.parser.screen_mut().set_scrollback(self.scroll_offset);
    }

    fn scroll_down(&mut self, rows: usize) {
        self.scroll_offset = self.scroll_offset.saturating_sub(rows);
        self.parser.screen_mut().set_scrollback(self.scroll_offset);
    }

    fn resize(&mut self, rows: u16, cols: u16) {
        let rows = rows.max(1);
        let cols = cols.max(1);
        if self.size == (rows, cols) {
            return;
        }
        self.size = (rows, cols);
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        self.parser.set_size(
            NonZeroU16::new(rows).expect("rows are clamped to at least one"),
            NonZeroU16::new(cols).expect("columns are clamped to at least one"),
        );
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        if self.exit_status.is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Split {
    Vertical,
    Horizontal,
}

struct Pane {
    id: usize,
    cwd: PathBuf,
    previous_cwd: Option<PathBuf>,
    input_mirror: String,
    session: PtySession,
}

impl Pane {
    fn new(id: usize, cwd: PathBuf) -> Result<Self, String> {
        let session = PtySession::new(id, &cwd, 24, 80)?;
        Ok(Self {
            id,
            cwd,
            previous_cwd: None,
            input_mirror: String::new(),
            session,
        })
    }

    fn send_command(&mut self, command: &str) {
        self.session.send(command.as_bytes());
        self.session.send(b"\r");
        self.input_mirror.clear();
    }

    fn update_cwd_from_input(&mut self) {
        let Ok(script) = crate::shell::language::parse(&self.input_mirror) else {
            return;
        };
        if script.items.len() != 1 {
            return;
        }
        let crate::shell::language::CommandNode::AndOr(command) = &script.items[0].command else {
            return;
        };
        if !command.rest.is_empty() || command.first.stages.len() != 1 {
            return;
        }
        let crate::shell::language::PipelineStage::Simple(simple) = &command.first.stages[0] else {
            return;
        };
        let words = &simple.words;
        if words
            .first()
            .map(crate::shell::language::Word::literal)
            .as_deref()
            != Some("cd")
        {
            return;
        }
        let mut target = words
            .get(1)
            .map(crate::shell::language::Word::literal)
            .unwrap_or_else(|| env::var("HOME").unwrap_or_else(|_| "/".into()));
        target = target.replace("$HOME", &env::var("HOME").unwrap_or_else(|_| "/".into()));
        if target == "-" {
            if let Some(previous) = self.previous_cwd.take() {
                let current = std::mem::replace(&mut self.cwd, previous);
                self.previous_cwd = Some(current);
            }
            return;
        }
        let path = if target == "~" {
            PathBuf::from(env::var("HOME").unwrap_or_else(|_| "/".into()))
        } else if let Some(rest) = target.strip_prefix("~/") {
            PathBuf::from(env::var("HOME").unwrap_or_else(|_| "/".into())).join(rest)
        } else {
            self.cwd.join(target)
        };
        if let Ok(path) = std::fs::canonicalize(path)
            && path.is_dir()
        {
            self.previous_cwd = Some(std::mem::replace(&mut self.cwd, path));
        }
    }
}

fn fuzzy_score(query: &str, candidate: &str) -> Option<usize> {
    if query.is_empty() {
        return Some(0);
    }
    let mut query_chars = query.chars();
    let mut expected = query_chars.next()?;
    let mut gaps = 0usize;
    let mut matched = false;
    for character in candidate.chars() {
        if character == expected {
            matched = true;
            if let Some(next) = query_chars.next() {
                expected = next;
            } else {
                return Some(gaps);
            }
        } else if matched {
            gaps += 1;
        }
    }
    None
}

enum SplitNode {
    Pane(usize),
    Branch {
        direction: Split,
        children: Vec<(u16, SplitNode)>,
    },
}

fn split_leaf(node: &mut SplitNode, target: usize, direction: Split, new_index: usize) -> bool {
    match node {
        SplitNode::Pane(index) if *index == target => {
            let old = std::mem::replace(node, SplitNode::Pane(target));
            *node = SplitNode::Branch {
                direction,
                children: vec![(1, old), (1, SplitNode::Pane(new_index))],
            };
            true
        }
        SplitNode::Pane(_) => false,
        SplitNode::Branch { children, .. } => children
            .iter_mut()
            .any(|(_, child)| split_leaf(child, target, direction, new_index)),
    }
}

fn remove_leaf(node: &mut SplitNode, removed: usize) -> bool {
    match node {
        SplitNode::Pane(index) => {
            if *index == removed {
                return false;
            }
            if *index > removed {
                *index -= 1;
            }
            true
        }
        SplitNode::Branch { .. } => {
            let (keep, collapse) = if let SplitNode::Branch { children, .. } = node {
                children.retain_mut(|(_, child)| remove_leaf(child, removed));
                let collapse = if children.len() == 1 {
                    Some(children.remove(0).1)
                } else {
                    None
                };
                (collapse.is_some() || !children.is_empty(), collapse)
            } else {
                unreachable!()
            };
            if let Some(only) = collapse {
                *node = only;
            }
            keep
        }
    }
}

fn resize_leaf(node: &mut SplitNode, target: usize, delta: i16) -> bool {
    match node {
        SplitNode::Pane(_) => false,
        SplitNode::Branch { children, .. } => {
            if let Some(index) = children
                .iter()
                .position(|(_, child)| matches!(child, SplitNode::Pane(id) if *id == target))
            {
                if children.len() < 2 {
                    return false;
                }
                let neighbor = if index > 0 { index - 1 } else { 1 };
                let a = children[index].0 as i16 + delta;
                let b = children[neighbor].0 as i16 - delta;
                if a < 1 || b < 1 {
                    return false;
                }
                children[index].0 = a as u16;
                children[neighbor].0 = b as u16;
                return true;
            }
            children
                .iter_mut()
                .any(|(_, child)| resize_leaf(child, target, delta))
        }
    }
}

fn toggle_leaf_parent(node: &mut SplitNode, target: usize) -> bool {
    match node {
        SplitNode::Pane(_) => false,
        SplitNode::Branch {
            direction,
            children,
        } => {
            if children
                .iter()
                .any(|(_, child)| matches!(child, SplitNode::Pane(id) if *id == target))
            {
                *direction = if *direction == Split::Vertical {
                    Split::Horizontal
                } else {
                    Split::Vertical
                };
                return true;
            }
            children
                .iter_mut()
                .any(|(_, child)| toggle_leaf_parent(child, target))
        }
    }
}

fn pane_rects(node: &SplitNode, area: Rect, output: &mut Vec<(usize, Rect)>) {
    match node {
        SplitNode::Pane(index) => output.push((*index, area)),
        SplitNode::Branch {
            direction,
            children,
        } => {
            let total = children
                .iter()
                .map(|(weight, _)| *weight as u32)
                .sum::<u32>()
                .max(1);
            let constraints = children
                .iter()
                .map(|(weight, _)| Constraint::Ratio(*weight as u32, total))
                .collect::<Vec<_>>();
            let rects = Layout::default()
                .direction(if *direction == Split::Vertical {
                    Direction::Horizontal
                } else {
                    Direction::Vertical
                })
                .constraints(constraints)
                .split(area);
            for ((_, child), rect) in children.iter().zip(rects.iter()) {
                pane_rects(child, *rect, output);
            }
        }
    }
}

struct App {
    panes: Vec<Pane>,
    layout: SplitNode,
    active: usize,
    next_id: usize,
    palette: bool,
    palette_query: String,
    palette_index: usize,
    should_quit: bool,
    status: String,
}

impl App {
    fn new() -> Result<Self, String> {
        let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        Ok(Self {
            panes: vec![Pane::new(1, cwd)?],
            active: 0,
            next_id: 2,
            layout: SplitNode::Pane(0),
            palette: false,
            palette_query: String::new(),
            palette_index: 0,
            should_quit: false,
            status: "Ctrl+P Palette  Ctrl+B Split  Ctrl+W Close  Ctrl+Tab Switch  Ctrl+Q Quit"
                .into(),
        })
    }

    fn split(&mut self, direction: Split) {
        let cwd = self.panes[self.active].cwd.clone();
        match Pane::new(self.next_id, cwd) {
            Ok(pane) => {
                let new_index = self.panes.len();
                if split_leaf(&mut self.layout, self.active, direction, new_index) {
                    self.next_id += 1;
                    self.panes.push(pane);
                    self.active = new_index;
                    self.status = format!(
                        "Created {:?} split · pane {}",
                        direction, self.panes[self.active].id
                    );
                }
            }
            Err(error) => self.status = error,
        }
    }

    fn close_active(&mut self) {
        if self.panes.len() == 1 {
            self.status = "At least one pane must remain open.".into();
            return;
        }
        let removed = self.panes.remove(self.active);
        let _ = remove_leaf(&mut self.layout, self.active);
        self.active = self.active.min(self.panes.len() - 1);
        self.status = format!("Closed pane {}", removed.id);
    }

    fn resize_active(&mut self, delta: i16) {
        if !resize_leaf(&mut self.layout, self.active, delta) {
            self.status = "No adjacent pane can be resized further.".into();
        }
    }

    fn palette_items(&self) -> Vec<(&'static str, &'static str)> {
        let items = [
            ("New vertical split", "split-vertical"),
            ("New horizontal split", "split-horizontal"),
            ("Switch pane", "switch-pane"),
            ("Close active pane", "close-pane"),
            ("Toggle split direction", "toggle-split"),
            ("Clear active terminal", "clear-pane"),
            ("Grow active pane", "grow-pane"),
            ("Shrink active pane", "shrink-pane"),
            ("Show installed plugins", "plugins"),
            ("Install core plugins", "install-plugins"),
            ("Project context", "context"),
            ("HTTP request builder", "http"),
            ("Process manager", "processes"),
            ("Port manager", "ports"),
            ("Workflow manager", "workflows"),
            ("Plugin marketplace", "marketplace"),
            ("Shell help", "help"),
            ("Quit workspace", "quit"),
        ];
        let query = self.palette_query.to_lowercase();
        let mut matches = items
            .into_iter()
            .filter_map(|item| {
                let label_score = fuzzy_score(&query, &item.0.to_lowercase());
                let action_score = fuzzy_score(&query, &item.1.to_lowercase());
                label_score.or(action_score).map(|score| (score, item))
            })
            .collect::<Vec<_>>();
        matches.sort_by_key(|(score, _)| *score);
        matches.into_iter().map(|(_, item)| item).collect()
    }

    fn run_palette_action(&mut self, action: &str) {
        match action {
            "split-vertical" => self.split(Split::Vertical),
            "split-horizontal" => self.split(Split::Horizontal),
            "switch-pane" => self.active = (self.active + 1) % self.panes.len(),
            "close-pane" => self.close_active(),
            "toggle-split" => {
                if toggle_leaf_parent(&mut self.layout, self.active) {
                    self.status = "Active split orientation changed.".into();
                } else {
                    self.status = "Create a split first to change its orientation.".into();
                }
            }
            "clear-pane" => self.panes[self.active].session.send(b"\x0c"),
            "grow-pane" => self.resize_active(1),
            "shrink-pane" => self.resize_active(-1),
            "plugins" => self.panes[self.active].send_command("mx plugin list"),
            "install-plugins" => self.panes[self.active].send_command(
                "mx plugin install history autocomplete autosuggestions syntax-highlighting context-awareness http-client process-manager port-manager workflow-recorder",
            ),
            "context" => self.panes[self.active].send_command("mx context"),
            "http" => self.panes[self.active].send_command("mx http"),
            "processes" => self.panes[self.active].send_command("mx process list"),
            "ports" => self.panes[self.active].send_command("mx ports list"),
            "workflows" => self.panes[self.active].send_command("mx workflow list"),
            "marketplace" => self.panes[self.active].send_command("mx plugin marketplace"),
            "help" => self.panes[self.active].send_command("help"),
            "quit" => self.should_quit = true,
            _ => {}
        }
        self.palette = false;
        self.palette_query.clear();
        self.palette_index = 0;
    }

    fn poll(&mut self) {
        for pane in &mut self.panes {
            pane.session.poll();
        }
        // A child shell that exits must retire its pane, not leave a dead terminal.
        let active_id = self.panes.get(self.active).map(|pane| pane.id);
        let mut closed = Vec::new();
        self.panes.retain(|pane| {
            let alive = pane.session.exit_status.is_none();
            if !alive {
                closed.push(pane.id);
            }
            alive
        });
        if !closed.is_empty() {
            if self.panes.is_empty() {
                self.should_quit = true;
                self.status = "Shell exited. Leaving MILI workspace.".into();
            } else {
                self.active = active_id
                    .and_then(|id| self.panes.iter().position(|pane| pane.id == id))
                    .unwrap_or_else(|| self.active.min(self.panes.len() - 1));
                self.status = format!(
                    "Closed exited pane(s): {}",
                    closed
                        .iter()
                        .map(usize::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        for pane in &mut self.panes {
            if pane.session.exit_status.is_none() {
                let _ = pane.session.child.kill();
            }
        }
    }
}

fn ratatui_color(color: VtColor) -> Color {
    match color {
        VtColor::Default => Color::Reset,
        VtColor::Idx(index) => Color::Indexed(index),
        VtColor::Rgb(red, green, blue) => Color::Rgb(red, green, blue),
    }
}

fn draw_terminal(frame: &mut ratatui::Frame<'_>, pane: &mut Pane, rect: Rect, active: bool) {
    let title = if let Some(status) = pane.session.exit_status {
        format!(
            " {} Pane {} · shell exited ({status}) ",
            if active { "●" } else { " " },
            pane.id
        )
    } else {
        format!(
            " {} Pane {} · {} ",
            if active { "●" } else { " " },
            pane.id,
            pane.cwd.display()
        )
    };
    let border_style = if active {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(border_style);
    let inner = block.inner(rect);
    pane.session.resize(inner.height, inner.width);
    frame.render_widget(block, rect);

    let screen = pane.session.parser.screen();
    let mut lines = Vec::with_capacity(inner.height as usize);
    for row in 0..inner.height {
        let mut spans = Vec::with_capacity(inner.width as usize);
        for col in 0..inner.width {
            let Some(cell) = screen.cell(row, col) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            let text = if cell.has_contents() {
                cell.contents()
            } else {
                " "
            };
            let mut foreground = ratatui_color(cell.fgcolor());
            let mut background = ratatui_color(cell.bgcolor());
            if cell.inverse() {
                std::mem::swap(&mut foreground, &mut background);
            }
            let mut style = Style::default().fg(foreground).bg(background);
            if cell.bold() {
                style = style.add_modifier(Modifier::BOLD);
            }
            if cell.dim() {
                style = style.add_modifier(Modifier::DIM);
            }
            if cell.italic() {
                style = style.add_modifier(Modifier::ITALIC);
            }
            if cell.underline() {
                style = style.add_modifier(Modifier::UNDERLINED);
            }
            spans.push(Span::styled(text.to_owned(), style));
        }
        lines.push(Line::from(spans));
    }
    frame.render_widget(Paragraph::new(lines), inner);

    if active && !screen.hide_cursor() {
        let (row, col) = screen.cursor_position();
        if row < inner.height && col < inner.width {
            frame.set_cursor_position((inner.x + col, inner.y + row));
        }
    }
}

fn draw(frame: &mut ratatui::Frame<'_>, app: &mut App) {
    let area = frame.area();
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(5), Constraint::Length(1)])
        .split(area);
    let pane_area = outer[0];
    let mut rects = Vec::new();
    pane_rects(&app.layout, pane_area, &mut rects);
    rects.sort_by_key(|(index, _)| *index);
    for (index, rect) in rects {
        if let Some(pane) = app.panes.get_mut(index) {
            draw_terminal(frame, pane, rect, index == app.active);
        }
    }

    frame.render_widget(
        Paragraph::new(app.status.as_str()).style(Style::default().fg(Color::Gray)),
        outer[1],
    );

    if app.palette {
        let popup = centered_rect(62, 62, area);
        frame.render_widget(Clear, popup);
        let filtered = app.palette_items();
        let items = filtered
            .iter()
            .enumerate()
            .map(|(index, (label, action))| {
                let text = format!("{label:<30} {action}");
                let style = if index == app.palette_index {
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Cyan)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };
                ListItem::new(text).style(style)
            })
            .collect::<Vec<_>>();
        let list = List::new(items).block(
            Block::default()
                .title(" Command Palette  (type to filter, Enter to run, Esc to close) ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan)),
        );
        frame.render_widget(list, popup);
    }
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}

fn modified_arrow(final_byte: char, modifiers: KeyModifiers) -> Vec<u8> {
    let mut modifier = 1u8;
    if modifiers.contains(KeyModifiers::SHIFT) {
        modifier += 1;
    }
    if modifiers.contains(KeyModifiers::ALT) {
        modifier += 2;
    }
    if modifiers.contains(KeyModifiers::CONTROL) {
        modifier += 4;
    }
    if modifier == 1 {
        format!("[{final_byte}").into_bytes()
    } else {
        format!("[1;{modifier}{final_byte}").into_bytes()
    }
}

fn send_key(pane: &mut Pane, key: KeyEvent) {
    let bytes = if key.modifiers.contains(KeyModifiers::CONTROL) {
        match key.code {
            KeyCode::Char(ch) if ch.is_ascii_alphabetic() => {
                vec![(ch.to_ascii_lowercase() as u8) - b'a' + 1]
            }
            KeyCode::Char(' ') => vec![0],
            KeyCode::Tab => b"[Z".to_vec(),
            KeyCode::Up => modified_arrow('A', key.modifiers),
            KeyCode::Down => modified_arrow('B', key.modifiers),
            KeyCode::Right => modified_arrow('C', key.modifiers),
            KeyCode::Left => modified_arrow('D', key.modifiers),
            _ => Vec::new(),
        }
    } else {
        match key.code {
            KeyCode::Char(ch) => {
                if key.modifiers.contains(KeyModifiers::ALT) {
                    let mut bytes = vec![0x1b];
                    let mut encoded = [0; 4];
                    bytes.extend_from_slice(ch.encode_utf8(&mut encoded).as_bytes());
                    bytes
                } else {
                    let mut encoded = [0; 4];
                    ch.encode_utf8(&mut encoded).as_bytes().to_vec()
                }
            }
            KeyCode::Enter => b"
"
            .to_vec(),
            KeyCode::Backspace => b"".to_vec(),
            KeyCode::Tab => b"	".to_vec(),
            KeyCode::Esc => b"".to_vec(),
            KeyCode::Up => modified_arrow('A', key.modifiers),
            KeyCode::Down => modified_arrow('B', key.modifiers),
            KeyCode::Right => modified_arrow('C', key.modifiers),
            KeyCode::Left => modified_arrow('D', key.modifiers),
            KeyCode::Home => b"[H".to_vec(),
            KeyCode::End => b"[F".to_vec(),
            KeyCode::Delete => b"[3~".to_vec(),
            KeyCode::PageUp => b"[5~".to_vec(),
            KeyCode::PageDown => b"[6~".to_vec(),
            KeyCode::Insert => b"[2~".to_vec(),
            KeyCode::BackTab => b"[Z".to_vec(),
            KeyCode::F(number) => match number {
                1 => b"OP".to_vec(),
                2 => b"OQ".to_vec(),
                3 => b"OR".to_vec(),
                4 => b"OS".to_vec(),
                5 => b"[15~".to_vec(),
                6 => b"[17~".to_vec(),
                7 => b"[18~".to_vec(),
                8 => b"[19~".to_vec(),
                9 => b"[20~".to_vec(),
                10 => b"[21~".to_vec(),
                11 => b"[23~".to_vec(),
                12 => b"[24~".to_vec(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    };
    if !bytes.is_empty() {
        pane.session.send(&bytes);
    }
}

fn handle_key(app: &mut App, key: KeyEvent) {
    if app.palette {
        match key.code {
            KeyCode::Esc => {
                app.palette = false;
                app.palette_query.clear();
            }
            KeyCode::Enter => {
                if let Some((_, action)) = app.palette_items().get(app.palette_index).copied() {
                    app.run_palette_action(action);
                }
            }
            KeyCode::Up => app.palette_index = app.palette_index.saturating_sub(1),
            KeyCode::Down => {
                let len = app.palette_items().len();
                if len > 0 {
                    app.palette_index = (app.palette_index + 1).min(len - 1);
                }
            }
            KeyCode::Backspace => {
                app.palette_query.pop();
                app.palette_index = 0;
            }
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.palette_query.push(ch);
                app.palette_index = 0;
            }
            _ => {}
        }
        return;
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) {
        match key.code {
            KeyCode::Char('p' | 'P') => {
                app.palette = true;
                app.palette_query.clear();
                app.palette_index = 0;
            }
            KeyCode::Tab => app.active = (app.active + 1) % app.panes.len(),
            KeyCode::Char('b' | 'B') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                app.split(Split::Horizontal)
            }
            KeyCode::Char('b' | 'B') => app.split(Split::Vertical),
            KeyCode::Char('w' | 'W') => app.close_active(),
            KeyCode::Char('q' | 'Q') => app.should_quit = true,
            KeyCode::PageUp => app.panes[app.active].session.scroll_up(10),
            KeyCode::PageDown => app.panes[app.active].session.scroll_down(10),
            KeyCode::Left if key.modifiers.contains(KeyModifiers::ALT) => app.resize_active(-1),
            KeyCode::Right if key.modifiers.contains(KeyModifiers::ALT) => app.resize_active(1),
            KeyCode::Up if key.modifiers.contains(KeyModifiers::ALT) => app.resize_active(-1),
            KeyCode::Down if key.modifiers.contains(KeyModifiers::ALT) => app.resize_active(1),
            _ => send_key(&mut app.panes[app.active], key),
        }
        return;
    }

    if key.code == KeyCode::Enter {
        app.panes[app.active].update_cwd_from_input();
        app.panes[app.active].input_mirror.clear();
    } else if let KeyCode::Char(ch) = key.code {
        app.panes[app.active].input_mirror.push(ch);
    } else if key.code == KeyCode::Backspace {
        app.panes[app.active].input_mirror.pop();
    } else if matches!(key.code, KeyCode::Up | KeyCode::Down) {
        app.panes[app.active].input_mirror.clear();
    }

    send_key(&mut app.panes[app.active], key);
}

fn focus_pane_at(app: &mut App, area: Rect, x: u16, y: u16) {
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(5), Constraint::Length(1)])
        .split(area);
    let mut rects = Vec::new();
    pane_rects(&app.layout, outer[0], &mut rects);
    if let Some((index, _)) = rects
        .iter()
        .find(|(_, rect)| x >= rect.x && x < rect.right() && y >= rect.y && y < rect.bottom())
    {
        app.active = *index;
    }
}

pub fn run() -> Result<(), String> {
    enable_raw_mode().map_err(|error| error.to_string())?;
    let mut stdout = io::stdout();
    if let Err(error) = execute!(
        stdout,
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste
    ) {
        let _ = disable_raw_mode();
        return Err(error.to_string());
    }
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = match Terminal::new(backend) {
        Ok(terminal) => terminal,
        Err(error) => {
            let _ = disable_raw_mode();
            return Err(error.to_string());
        }
    };
    let mut app = match App::new() {
        Ok(app) => app,
        Err(error) => {
            let _ = disable_raw_mode();
            let _ = execute!(
                terminal.backend_mut(),
                DisableBracketedPaste,
                DisableMouseCapture,
                LeaveAlternateScreen
            );
            let _ = terminal.show_cursor();
            return Err(error);
        }
    };

    let result = (|| -> Result<(), String> {
        while !app.should_quit {
            app.poll();
            terminal
                .draw(|frame| draw(frame, &mut app))
                .map_err(|error| error.to_string())?;
            if event::poll(Duration::from_millis(40)).map_err(|error| error.to_string())? {
                match event::read().map_err(|error| error.to_string())? {
                    Event::Key(key) => handle_key(&mut app, key),
                    Event::Paste(text) => {
                        let mut paste = b"\x1b[200~".to_vec();
                        paste.extend_from_slice(text.as_bytes());
                        paste.extend_from_slice(b"\x1b[201~");
                        app.panes[app.active].session.send(&paste);
                    }
                    Event::Mouse(mouse) => match mouse.kind {
                        MouseEventKind::Down(event::MouseButton::Left) => {
                            let size = terminal.size().map_err(|error| error.to_string())?;
                            focus_pane_at(&mut app, size.into(), mouse.column, mouse.row);
                        }
                        MouseEventKind::ScrollUp => app.panes[app.active].session.scroll_up(3),
                        MouseEventKind::ScrollDown => app.panes[app.active].session.scroll_down(3),
                        _ => {}
                    },
                    _ => {}
                }
            }
        }
        Ok(())
    })();

    drop(app);
    let _ = disable_raw_mode();
    let _ = execute!(
        terminal.backend_mut(),
        DisableBracketedPaste,
        DisableMouseCapture,
        LeaveAlternateScreen
    );
    let _ = terminal.show_cursor();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_palette_supports_fuzzy_subsequence_matching() {
        assert!(fuzzy_score("nvs", "new vertical split").is_some());
        assert!(fuzzy_score("clp", "close active pane").is_some());
        assert!(fuzzy_score("xyz", "new vertical split").is_none());
    }

    #[test]
    fn split_tree_supports_mixed_horizontal_and_vertical_groups() {
        let mut tree = SplitNode::Pane(0);
        assert!(split_leaf(&mut tree, 0, Split::Vertical, 1));
        assert!(split_leaf(&mut tree, 1, Split::Horizontal, 2));
        let SplitNode::Branch {
            direction,
            children,
        } = &tree
        else {
            panic!("expected root split");
        };
        assert_eq!(*direction, Split::Vertical);
        assert!(matches!(
            children[1].1,
            SplitNode::Branch {
                direction: Split::Horizontal,
                ..
            }
        ));
        let mut rects = Vec::new();
        pane_rects(&tree, Rect::new(0, 0, 120, 40), &mut rects);
        assert_eq!(rects.len(), 3);
        assert!(
            rects
                .iter()
                .any(|(index, rect)| *index == 2 && rect.height < 40)
        );
    }

    #[test]
    fn removing_split_leaf_collapses_empty_layout_groups_and_reindexes() {
        let mut tree = SplitNode::Pane(0);
        split_leaf(&mut tree, 0, Split::Vertical, 1);
        split_leaf(&mut tree, 1, Split::Horizontal, 2);
        assert!(remove_leaf(&mut tree, 1));
        let mut rects = Vec::new();
        pane_rects(&tree, Rect::new(0, 0, 100, 30), &mut rects);
        rects.sort_by_key(|(index, _)| *index);
        assert_eq!(
            rects.iter().map(|(index, _)| *index).collect::<Vec<_>>(),
            vec![0, 1]
        );
    }
}

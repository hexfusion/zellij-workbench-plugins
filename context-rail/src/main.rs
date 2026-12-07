//! context-rail is a vertical side-pane plugin: the navigation menu for a
//! workbench instance. It shows the director and every workstream as a tree
//! that folds, with each session's state, issue and latest status line.
//!
//! It reads `workbench stream list <instance> --json` on a timer and on tab
//! focus changes. From the rail you can jump to a session, fold or unfold a
//! workstream, filter, and (after a confirmation) expand or contract a
//! workstream or wake or dismiss a single worker.
//!
//! Mouse: left click goes to a session or folds a workstream; right click
//! offers to expand/contract. Keys, when the rail has focus: j/k move, Tab and
//! Shift-Tab jump between workstreams, Enter go/fold, x expand/contract,
//! / filter, d awake only, e unfold all, c fold all, Esc clear.

use std::collections::BTreeMap;
use std::path::PathBuf;

use context_rail::{build, Action, Filter, Item, Outcome, Row, Style, Tree};
use zellij_tile::prelude::*;

const REFRESH_SECS: f64 = 5.0;
/// Lines above the tree: the title and the filter line.
const HEAD_ROWS: usize = 2;
/// Lines below the tree: the confirmation or status line, and the key hints.
const FOOT_ROWS: usize = 2;
const AWAKE_CHIP: &str = "[awake]";

#[derive(Default, PartialEq)]
enum Mode {
    #[default]
    Browse,
    /// Typing into the filter line.
    Typing,
    /// Waiting for a yes/no on an action.
    Confirm(Action),
}

#[derive(Default)]
struct State {
    instance: String,
    focused: String,
    tree: Tree,
    loaded: bool,
    pending: bool,
    /// True while this rail's tab is not the one on screen. A hidden rail
    /// drops its tab subscription and stops polling: every tab carries a
    /// rail, and each event costs real time in zellij's plugin engine, so a
    /// session with many tabs must not have every rail reacting at once.
    hidden: bool,
    /// True while a refresh timer is pending for this rail.
    timer_armed: bool,
    /// The last tree output, to skip repainting when nothing changed.
    last_tree: Vec<u8>,
    overrides: BTreeMap<String, bool>,
    filter: Filter,
    mode: Mode,
    selected: usize,
    offset: usize,
    status: String,
    // From the last render, for resolving clicks.
    rows: Vec<Row>,
    items: Vec<Item>,
    body_rows: usize,
    width: usize,
}

impl State {
    fn refresh(&mut self) {
        if self.instance.is_empty() || self.pending {
            return;
        }
        self.pending = true;
        let mut ctx = BTreeMap::new();
        ctx.insert("kind".to_owned(), "tree".to_owned());
        run_command(&["workbench", "stream", "list", &self.instance, "--json"], ctx);
    }

    fn rebuild(&mut self) {
        let (rows, items) = build(&self.tree, &self.focused, &self.overrides, &self.filter);
        self.rows = rows;
        self.items = items;
        self.selected = self.selected.min(self.items.len().saturating_sub(1));
    }

    fn run(&mut self, action: &Action) {
        let argv = action.argv(&self.instance);
        let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        // workbench opens and closes tabs in the zellij session named here.
        let mut env = BTreeMap::new();
        env.insert("ZELLIJ_SESSION_NAME".to_owned(), self.instance.clone());
        let mut ctx = BTreeMap::new();
        ctx.insert("kind".to_owned(), "action".to_owned());
        run_command_with_env_variables_and_cwd(&refs, env, PathBuf::from("."), ctx);
        self.status = format!("{}\u{2026}", action.label().trim_end_matches('?'));
    }

    fn apply(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Goto(tab) => go_to_tab_name(&tab),
            Outcome::Toggle(stream) => {
                let open = self
                    .tree
                    .streams
                    .iter()
                    .find(|s| s.name == stream)
                    .is_some_and(|s| context_rail::expanded(s, &self.focused, &self.overrides));
                self.overrides.insert(stream, !open);
            },
            Outcome::Ask(action) => self.mode = Mode::Confirm(action),
            Outcome::Nothing => {},
        }
    }

    fn fold_all(&mut self, open: bool) {
        for s in &self.tree.streams {
            self.overrides.insert(s.name.clone(), open);
        }
    }

    /// Move the selection to the next or previous workstream heading.
    fn jump_stream(&mut self, forward: bool) {
        let n = self.items.len();
        let is_stream = |i: usize| matches!(self.items[i], Item::Stream { .. });
        let found = if forward {
            (self.selected + 1..n).chain(0..=self.selected.min(n.saturating_sub(1))).find(|&i| is_stream(i))
        } else {
            (0..self.selected).rev().chain((self.selected..n).rev()).find(|&i| is_stream(i))
        };
        if let Some(i) = found {
            self.selected = i;
        }
    }

    fn confirm(&mut self, yes: bool) {
        if let Mode::Confirm(action) = std::mem::take(&mut self.mode) {
            if yes {
                self.run(&action);
            }
        }
    }

    fn key(&mut self, key: &KeyWithModifier) {
        let shift = key.key_modifiers.contains(&KeyModifier::Shift);
        // Alt and Ctrl chords belong to zellij and the shell, not to the rail.
        if key.key_modifiers.iter().any(|m| !matches!(m, KeyModifier::Shift)) {
            return;
        }
        match &self.mode {
            Mode::Confirm(_) => {
                let yes = matches!(key.bare_key, BareKey::Enter | BareKey::Char('y'));
                self.confirm(yes);
            },
            Mode::Typing => match key.bare_key {
                BareKey::Enter => self.mode = Mode::Browse,
                BareKey::Esc => {
                    self.filter.text.clear();
                    self.mode = Mode::Browse;
                },
                BareKey::Backspace => {
                    self.filter.text.pop();
                },
                BareKey::Char(c) => self.filter.text.push(c),
                _ => {},
            },
            Mode::Browse => match key.bare_key {
                BareKey::Down | BareKey::Char('j') => {
                    self.selected = (self.selected + 1).min(self.items.len().saturating_sub(1));
                },
                BareKey::Up | BareKey::Char('k') => self.selected = self.selected.saturating_sub(1),
                BareKey::Tab => self.jump_stream(!shift),
                BareKey::Enter | BareKey::Char(' ') => {
                    if let Some(item) = self.items.get(self.selected) {
                        let outcome = item.primary();
                        self.apply(outcome);
                    }
                },
                BareKey::Char('x') => {
                    if let Some(item) = self.items.get(self.selected) {
                        let outcome = item.secondary();
                        self.apply(outcome);
                    }
                },
                BareKey::Char('/') => self.mode = Mode::Typing,
                BareKey::Char('d') => self.filter.awake_only = !self.filter.awake_only,
                BareKey::Char('e') => self.fold_all(true),
                BareKey::Char('c') => self.fold_all(false),
                BareKey::Esc => self.filter = Filter::default(),
                _ => {},
            },
        }
    }

    fn click(&mut self, line: isize, col: usize, right: bool) {
        let Ok(line) = usize::try_from(line) else { return };
        if let Mode::Confirm(_) = self.mode {
            // The confirmation line is the first footer line: " yes   no " on its right.
            let on_bar = line == HEAD_ROWS + self.body_rows;
            let yes = on_bar && col + 10 >= self.width && col + 5 < self.width;
            self.confirm(yes);
            return;
        }
        if line == 1 {
            // The filter line: the chip on the right toggles, the rest starts typing.
            if col + AWAKE_CHIP.len() + 1 >= self.width {
                self.filter.awake_only = !self.filter.awake_only;
                self.mode = Mode::Browse;
            } else {
                self.mode = Mode::Typing;
            }
            return;
        }
        self.mode = Mode::Browse;
        let Some(idx) = line.checked_sub(HEAD_ROWS).map(|l| l + self.offset) else { return };
        if line >= HEAD_ROWS + self.body_rows {
            return;
        }
        let Some(item_idx) = self.rows.get(idx).and_then(|r| r.item) else { return };
        self.selected = item_idx;
        let item = self.items[item_idx].clone();
        let outcome = if right { item.secondary() } else { item.primary() };
        self.apply(outcome);
    }

    /// Keep the selected item's first line inside the visible window.
    fn scroll_to_selection(&mut self) {
        if let Some(first) = self.rows.iter().position(|r| r.item == Some(self.selected)) {
            if first < self.offset {
                self.offset = first;
            } else if self.body_rows > 0 && first >= self.offset + self.body_rows {
                self.offset = first + 1 - self.body_rows;
            }
        }
        self.offset = self.offset.min(self.rows.len().saturating_sub(self.body_rows.max(1)));
    }
}

impl ZellijPlugin for State {
    fn load(&mut self, _config: BTreeMap<String, String>) {
        request_permission(&[
            PermissionType::ReadApplicationState,
            PermissionType::ChangeApplicationState,
            PermissionType::RunCommands,
        ]);
        subscribe(&[
            EventType::TabUpdate,
            EventType::ModeUpdate,
            EventType::Timer,
            EventType::RunCommandResult,
            EventType::PermissionRequestResult,
            EventType::Mouse,
            EventType::Key,
            EventType::Visible,
        ]);
        self.instance = std::env::var("ZELLIJ_SESSION_NAME").unwrap_or_default();
        set_timeout(REFRESH_SECS);
        self.timer_armed = true;
        self.refresh();
    }

    fn update(&mut self, event: Event) -> bool {
        match event {
            Event::ModeUpdate(info) => {
                // The session name is the workbench instance; the environment
                // does not always carry it into the plugin.
                if let Some(name) = info.session_name {
                    if name != self.instance {
                        self.instance = name;
                        self.refresh();
                    }
                }
                // Mode updates carry the whole keymap and arrive on every tab
                // switch; once the session name is known they are not needed.
                if !self.instance.is_empty() {
                    unsubscribe(&[EventType::ModeUpdate]);
                }
                false
            },
            Event::Visible(visible) => {
                if visible {
                    self.hidden = false;
                    subscribe(&[EventType::TabUpdate]);
                    self.pending = false;
                    self.refresh();
                    if !self.timer_armed {
                        set_timeout(REFRESH_SECS);
                        self.timer_armed = true;
                    }
                    true
                } else {
                    if !self.hidden {
                        self.hidden = true;
                        unsubscribe(&[EventType::TabUpdate]);
                    }
                    false
                }
            },
            Event::PermissionRequestResult(_) => {
                // The first fetch in load() runs before permission is granted
                // and is refused; fetch again as soon as the answer arrives.
                self.pending = false;
                self.refresh();
                false
            },
            Event::TabUpdate(tabs) => {
                let focused = tabs.iter().find(|t| t.active).map(|t| t.name.clone()).unwrap_or_default();
                if focused == self.focused {
                    return false;
                }
                self.focused = focused;
                self.refresh();
                true
            },
            Event::Timer(_) => {
                if self.hidden {
                    // Let the timer lapse; showing the tab arms it again.
                    self.timer_armed = false;
                    return false;
                }
                self.refresh();
                set_timeout(REFRESH_SECS);
                false
            },
            Event::RunCommandResult(exit, stdout, stderr, ctx) => {
                if ctx.get("kind").map(String::as_str) == Some("action") {
                    let out = if exit == Some(0) { &stdout } else { &stderr };
                    self.status = String::from_utf8_lossy(out).lines().next().unwrap_or_default().to_owned();
                    self.pending = false;
                    self.refresh();
                    return true;
                }
                self.pending = false;
                if self.loaded && exit == Some(0) && stdout == self.last_tree {
                    return false;
                }
                self.last_tree = stdout.clone();
                match serde_json::from_slice::<Vec<Tree>>(&stdout) {
                    Ok(mut trees) if !trees.is_empty() => {
                        self.tree = trees.remove(0);
                        self.loaded = true;
                    },
                    _ if exit != Some(0) => {
                        self.status = String::from_utf8_lossy(&stderr).lines().next().unwrap_or_default().to_owned();
                    },
                    _ => {},
                }
                true
            },
            Event::Mouse(Mouse::LeftClick(line, col)) => {
                self.click(line, col, false);
                true
            },
            Event::Mouse(Mouse::RightClick(line, col)) => {
                self.click(line, col, true);
                true
            },
            Event::Mouse(Mouse::ScrollDown(n)) => {
                self.offset = self.offset.saturating_add(n);
                true
            },
            Event::Mouse(Mouse::ScrollUp(n)) => {
                self.offset = self.offset.saturating_sub(n);
                true
            },
            Event::Key(key) => {
                self.key(&key);
                self.rebuild();
                self.scroll_to_selection();
                true
            },
            _ => false,
        }
    }

    fn render(&mut self, rows: usize, cols: usize) {
        let width = cols.max(1);
        self.width = width;
        self.body_rows = rows.saturating_sub(HEAD_ROWS + FOOT_ROWS);
        self.rebuild();
        self.offset = self.offset.min(self.rows.len().saturating_sub(self.body_rows.max(1)));

        let mut lines: Vec<String> = Vec::new();
        lines.push(hl(16, 68, &pad(&format!(" efforts  {}", self.instance), width)));

        // Filter line: what is typed (or a hint) on the left, the awake chip on the right.
        let left_w = width.saturating_sub(AWAKE_CHIP.len() + 1);
        let typing = self.mode == Mode::Typing;
        let left = if typing || !self.filter.text.is_empty() {
            format!(" /{}{}", self.filter.text, if typing { "\u{2588}" } else { "" })
        } else {
            " / filter".to_owned()
        };
        let left = if typing || !self.filter.text.is_empty() {
            fg(229, &pad(&left, left_w))
        } else {
            fg(242, &pad(&left, left_w))
        };
        let chip = if self.filter.awake_only { hl(16, 150, AWAKE_CHIP) } else { fg(242, AWAKE_CHIP) };
        lines.push(format!("{left}{chip}"));

        if self.rows.is_empty() {
            let msg = if !self.loaded {
                " loading\u{2026}"
            } else if self.filter.active() {
                " nothing matches the filter"
            } else {
                " no director or workstreams yet"
            };
            lines.push(fg(244, &trunc(msg, width)));
        }
        for row in self.rows.iter().skip(self.offset).take(self.body_rows) {
            let mark = if row.item == Some(self.selected) { '\u{203a}' } else { ' ' };
            let text = pad(&format!("{mark}{}", row.text), width);
            lines.push(if row.focused {
                hl(16, 150, &text)
            } else {
                match row.style {
                    Style::Stream => hl(255, 237, &text),
                    Style::Awake => colored_dot(46, 252, &text),
                    Style::Stopped => colored_dot(244, 250, &text),
                    Style::Dormant => fg(240, &text),
                    Style::Dim => fg(245, &text),
                }
            });
        }
        while lines.len() < HEAD_ROWS + self.body_rows {
            lines.push(String::new());
        }

        if let Mode::Confirm(action) = &self.mode {
            let ask = pad(&format!(" {}", action.label()), width.saturating_sub(10));
            lines.push(format!("{}{}", hl(16, 214, &ask), hl(16, 214, " yes   no ")));
        } else {
            lines.push(fg(180, &trunc(&format!(" {}", self.status), width)));
        }
        lines.push(fg(240, &trunc(" \u{21b5} go/fold  x expand/contract", width)));

        let body = lines.into_iter().take(rows.max(1)).collect::<Vec<_>>().join("\n\r");
        print!("{body}");
    }
}

/// Color the state dot differently from the rest of a session line.
fn colored_dot(dot: u8, rest: u8, text: &str) -> String {
    let is_dot = |c: char| matches!(c, '\u{25cf}' | '\u{25cb}' | '\u{25cc}');
    match text.char_indices().find(|&(_, c)| is_dot(c)) {
        Some((i, c)) => {
            let after = i + c.len_utf8();
            format!("{}{}{}", fg(rest, &text[..i]), fg(dot, &text[i..after]), fg(rest, &text[after..]))
        },
        None => fg(rest, text),
    }
}

/// Truncate `s` to at most `width` characters.
fn trunc(s: &str, width: usize) -> String {
    s.chars().take(width).collect()
}

/// Truncate to `width`, then pad with spaces to exactly `width`.
fn pad(s: &str, width: usize) -> String {
    let mut t: String = s.chars().take(width).collect();
    let len = t.chars().count();
    if len < width {
        t.push_str(&" ".repeat(width - len));
    }
    t
}

/// Foreground-only 256-color span.
fn fg(color: u8, body: &str) -> String {
    format!("\u{1b}[38;5;{color}m{body}\u{1b}[0m")
}

/// Foreground plus background 256-color span.
fn hl(fgc: u8, bgc: u8, body: &str) -> String {
    format!("\u{1b}[38;5;{fgc};48;5;{bgc}m{body}\u{1b}[0m")
}

thread_local! {
    static STATE: std::cell::RefCell<State> = std::cell::RefCell::new(State::default());
}

#[no_mangle]
pub fn main() {
    std::panic::set_hook(Box::new(|info| {
        report_panic(info);
    }));
}

#[no_mangle]
fn load() {
    STATE.with(|state| {
        use std::convert::TryFrom;
        use zellij_tile::shim::plugin_api::action::ProtobufPluginConfiguration;
        use zellij_tile::shim::prost::Message;
        let protobuf_bytes: Vec<u8> = zellij_tile::shim::object_from_stdin().unwrap();
        let protobuf_configuration: ProtobufPluginConfiguration =
            ProtobufPluginConfiguration::decode(protobuf_bytes.as_slice()).unwrap();
        let plugin_configuration: BTreeMap<String, String> =
            BTreeMap::try_from(&protobuf_configuration).unwrap();
        state.borrow_mut().load(plugin_configuration);
    });
}

#[no_mangle]
pub fn update() -> bool {
    use std::convert::TryInto;
    use zellij_tile::shim::plugin_api::event::ProtobufEvent;
    use zellij_tile::shim::prost::Message;
    STATE.with(|state| {
        let protobuf_bytes: Vec<u8> = zellij_tile::shim::object_from_stdin().unwrap();
        let protobuf_event: ProtobufEvent = ProtobufEvent::decode(protobuf_bytes.as_slice()).unwrap();
        let event: Event = protobuf_event.try_into().unwrap();
        state.borrow_mut().update(event)
    })
}

#[no_mangle]
pub fn pipe() -> bool {
    use std::convert::TryInto;
    use zellij_tile::shim::plugin_api::pipe_message::ProtobufPipeMessage;
    use zellij_tile::shim::prost::Message;
    STATE.with(|state| {
        let protobuf_bytes: Vec<u8> = zellij_tile::shim::object_from_stdin().unwrap();
        let protobuf_pipe_message: ProtobufPipeMessage =
            ProtobufPipeMessage::decode(protobuf_bytes.as_slice()).unwrap();
        let pipe_message = protobuf_pipe_message.try_into().unwrap();
        state.borrow_mut().pipe(pipe_message)
    })
}

#[no_mangle]
pub fn render(rows: i32, cols: i32) {
    STATE.with(|state| {
        state.borrow_mut().render(rows as usize, cols as usize);
    });
}

#[no_mangle]
pub fn plugin_version() {
    println!("{}", zellij_tile::prelude::VERSION);
}

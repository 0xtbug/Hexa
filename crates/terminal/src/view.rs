use std::sync::Arc;

use alacritty_terminal::event::{Event as AlacEvent, EventListener, Notify, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Msg, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Boundary, Column, Direction, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::search::{Match, RegexSearch};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::Processor;
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::guard::{self, Guard, LineAction, LineText, Piece, Wait};
use crate::highlight::{Mark, RowText};
use crate::input;

actions!(terminal, [SendTab, SendBackTab]);

/// Binds Tab and Shift+Tab inside the terminal. GPUI Kit's Root binds them to
/// focus navigation, and bindings run before key-down listeners, so without
/// these the shell (tmux, completion, agent CLIs) never sees Tab.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", SendTab, Some("Terminal")),
        KeyBinding::new("shift-tab", SendBackTab, Some("Terminal")),
    ]);
}
use crate::palette::Palette;
use crate::scheme::{Scheme, TerminalStyle};

/// Events a terminal reports to whoever hosts it (a dock tab, for example).
#[derive(Clone, Debug)]
pub enum TerminalEvent {
    TitleChanged(SharedString),
    Exited,
    /// Bytes the user typed or pasted here, for broadcasting to other
    /// sessions.
    Input(Vec<u8>),
    /// The line under the cursor changed as the user typed. Only while
    /// lines are guarded ([`TerminalView::set_line_guard`]).
    LineChanged(LineText),
    /// The user pressed Enter, which waits for
    /// [`TerminalView::answer_line`].
    LineEntered {
        id: u32,
        line: LineText,
    },
    /// The user copied this text.
    Copied(String),
}

/// A program to run in a local terminal.
#[derive(Clone, Debug)]
pub struct LocalProgram {
    pub path: std::path::PathBuf,
    pub args: Vec<String>,
    /// `None` for the user's home folder.
    pub folder: Option<std::path::PathBuf>,
    pub env: Vec<(String, String)>,
}

#[derive(Clone)]
struct Listener(UnboundedSender<AlacEvent>);

impl EventListener for Listener {
    fn send_event(&self, event: AlacEvent) {
        let _ = self.0.unbounded_send(event);
    }
}

/// A stretch of one row drawn from a fixed grid column.
#[derive(Clone)]
struct Segment {
    column: usize,
    /// Holds a single non-ASCII cell; the next cell starts a new segment.
    pinned: bool,
    text: String,
    runs: Vec<TextRun>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct GridSize {
    columns: usize,
    lines: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

/// Font metrics of one terminal cell, measured from the theme's mono font.
#[derive(Clone, Copy, PartialEq)]
struct CellMetrics {
    width: Pixels,
    height: Pixels,
}

/// The other end of a remote terminal (an SSH channel, for example).
pub trait RemoteIo: 'static {
    fn write(&self, bytes: Vec<u8>);
    fn resize(&self, columns: u16, lines: u16);
    fn close(&self);
}

enum Backend {
    /// A local PTY driven by alacritty's own event loop.
    Local(Notifier),
    /// Bytes arrive through [`TerminalView::feed`] and leave through `io`.
    Remote {
        io: Box<dyn RemoteIo>,
        parser: Box<Processor>,
    },
}

/// Receives a remote session's output as [`TerminalView::feed`] gets it.
pub type OutputTap = Arc<dyn Fn(&[u8]) + Send + Sync>;

/// A terminal grid painted with GPUI Kit, fed by a local shell or a remote session.
pub struct TerminalView {
    term: Arc<FairMutex<Term<Listener>>>,
    backend: Backend,
    focus_handle: FocusHandle,
    grid: GridSize,
    cell: Option<CellMetrics>,
    scroll_remainder: f32,
    title: SharedString,
    exited: bool,
    exit_message: SharedString,
    /// Backspace sends ^H instead of DEL (a per-host setting).
    backspace_ctrl_h: bool,
    /// A color scheme for this terminal only, over the app-wide one.
    scheme: Option<&'static Scheme>,
    /// The text "Search terminal" last found, highlighted.
    found: Option<Match>,
    /// Where the grid starts on screen, for turning the mouse into cells.
    origin: Point<Pixels>,
    /// The left button is down and dragging a selection.
    selecting: bool,
    /// The left button went down while the program asked for the mouse,
    /// so its release goes to the program too.
    reporting: bool,
    /// Set while a plugin watches this session's output.
    output_tap: Option<OutputTap>,
    /// Set while a plugin looks at the lines typed here.
    guard: Option<Guard>,
    /// Ends the wait of the line in `guard`.
    guard_timer: Option<Task<()>>,
    /// Notices that the program stopped drawing.
    settle_timer: Option<Task<()>>,
    _events: Task<()>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TerminalView {
    /// Starts the platform's default shell (PowerShell on Windows, `$SHELL` elsewhere).
    pub fn local(cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let options = tty::Options {
            shell: default_shell(),
            working_directory: home(),
            ..Default::default()
        };
        Self::spawn(options, cx)
    }

    /// Runs `program` in place of a shell. The terminal ends with it.
    pub fn program(program: LocalProgram, cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let path = program
            .path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("the program's path isn't Unicode"))?;
        // The PTY takes one command line on Windows, where alacritty quotes
        // the arguments but not the program.
        let path = if cfg!(windows) && path.contains(' ') {
            format!("\"{path}\"")
        } else {
            path.to_string()
        };
        let options = tty::Options {
            shell: Some(tty::Shell::new(path, program.args)),
            working_directory: program.folder.or_else(home),
            env: program.env.into_iter().collect(),
            // A program that prints and ends keeps what it printed.
            drain_on_exit: true,
            #[cfg(windows)]
            escape_args: true,
        };
        Self::spawn(options, cx)
    }

    fn spawn(options: tty::Options, cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let grid = GridSize {
            columns: 100,
            lines: 30,
        };
        let (tx, rx) = unbounded();
        let listener = Listener(tx);

        let term = Term::new(Config::default(), &grid, listener.clone());
        let term = Arc::new(FairMutex::new(term));

        let pty = tty::new(&options, window_size(grid, None), 0)?;
        let event_loop = EventLoop::new(term.clone(), listener, pty, options.drain_on_exit, false)?;
        let notifier = Notifier(event_loop.channel());
        event_loop.spawn();

        Ok(cx.new(|cx| Self::with_backend(term, Backend::Local(notifier), grid, rx, cx)))
    }

    /// A terminal whose output comes from [`Self::feed`] and whose input,
    /// and size changes, go to `io`.
    pub fn remote(io: impl RemoteIo, title: impl Into<SharedString>, cx: &mut App) -> Entity<Self> {
        let grid = GridSize {
            columns: 100,
            lines: 30,
        };
        let (tx, rx) = unbounded();
        let term = Arc::new(FairMutex::new(Term::new(
            Config::default(),
            &grid,
            Listener(tx),
        )));
        let backend = Backend::Remote {
            io: Box::new(io),
            parser: Box::new(Processor::new()),
        };
        let title = title.into();
        cx.new(|cx| {
            let mut view = Self::with_backend(term, backend, grid, rx, cx);
            view.title = title;
            view
        })
    }

    fn with_backend(
        term: Arc<FairMutex<Term<Listener>>>,
        backend: Backend,
        grid: GridSize,
        mut rx: UnboundedReceiver<AlacEvent>,
        cx: &mut Context<Self>,
    ) -> Self {
        let events = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            while let Some(event) = rx.next().await {
                let alive = this.update(cx, |this, cx| this.on_terminal_event(event, cx));
                if alive.is_err() {
                    break;
                }
            }
        });
        Self {
            term,
            backend,
            focus_handle: cx.focus_handle(),
            grid,
            cell: None,
            scroll_remainder: 0.,
            title: "Terminal".into(),
            exited: false,
            exit_message: hexa_i18n::t("[process exited]", "[proses selesai]").into(),
            backspace_ctrl_h: false,
            scheme: None,
            found: None,
            origin: Point::default(),
            selecting: false,
            reporting: false,
            output_tap: None,
            guard: None,
            guard_timer: None,
            settle_timer: None,
            _events: events,
        }
    }

    /// Finds `query` (plain text, case-insensitive unless it has capitals)
    /// in the screen and scrollback, from the last match onward: `up` looks
    /// towards older output. Returns whether something was found.
    pub fn find(&mut self, query: &str, up: bool, cx: &mut Context<Self>) -> bool {
        let pattern: String = query
            .chars()
            .flat_map(|c| {
                let special = "\\.+*?()|[]{}^$#&-~".contains(c);
                special
                    .then_some('\\')
                    .into_iter()
                    .chain(std::iter::once(c))
            })
            .collect();
        let found = match (query.is_empty(), RegexSearch::new(&pattern)) {
            (false, Ok(mut regex)) => {
                let mut term = self.term.lock();
                let (direction, side) = if up {
                    (Direction::Left, Side::Left)
                } else {
                    (Direction::Right, Side::Right)
                };
                let origin = match &self.found {
                    Some(m) if up => m.start().sub(&*term, Boundary::None, 1),
                    Some(m) => m.end().add(&*term, Boundary::None, 1),
                    None if up => GridPoint::new(term.bottommost_line(), term.last_column()),
                    None => GridPoint::new(term.topmost_line(), 0.into()),
                };
                let found = term.search_next(&mut regex, origin, direction, side, None);
                if let Some(m) = &found {
                    term.scroll_to_point(*m.start());
                }
                found
            }
            _ => None,
        };
        let hit = found.is_some();
        self.found = found;
        cx.notify();
        hit
    }

    pub fn clear_find(&mut self, cx: &mut Context<Self>) {
        if self.found.take().is_some() {
            cx.notify();
        }
    }

    pub fn set_backspace_ctrl_h(&mut self, on: bool) {
        self.backspace_ctrl_h = on;
    }

    /// This terminal's own color scheme, if it has one.
    pub fn scheme(&self) -> Option<&'static Scheme> {
        self.scheme
    }

    pub fn set_scheme(&mut self, scheme: Option<&'static Scheme>, cx: &mut Context<Self>) {
        self.scheme = scheme;
        cx.notify();
    }

    /// Output from a remote session.
    pub fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if let Some(tap) = &self.output_tap {
            tap(bytes);
        }
        if let Backend::Remote { parser, .. } = &mut self.backend {
            parser.advance(&mut *self.term.lock(), bytes);
            self.drew(cx);
            cx.notify();
        }
    }

    /// Sends what [`Self::feed`] gets to `tap` as well, or stops with `None`.
    pub fn set_output_tap(&mut self, tap: Option<OutputTap>) {
        self.output_tap = tap;
    }

    /// Whether output goes to a tap.
    pub fn has_output_tap(&self) -> bool {
        self.output_tap.is_some()
    }

    /// The text of the grid row the cursor is on, trailing blanks kept.
    pub fn cursor_line(&self) -> String {
        let term = self.term.lock();
        let grid = term.grid();
        let row = &grid[grid.cursor.point.line];
        (0..term.columns())
            .map(|col| &row[Column(col)])
            .filter(|cell| !cell.flags.contains(Flags::WIDE_CHAR_SPACER))
            .map(|cell| cell.c)
            .collect()
    }

    /// Writes a dim status line (connection progress) into the grid.
    pub fn status_line(&mut self, text: &str, cx: &mut Context<Self>) {
        let line = format!("\u{1b}[2m{text}\u{1b}[0m\r\n");
        self.feed(line.as_bytes(), cx);
    }

    /// The remote end is gone: stop sending input and say why.
    pub fn mark_exited(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.exit_message = message.into();
        if !self.exited {
            self.exited = true;
            cx.emit(TerminalEvent::Exited);
        }
        cx.notify();
    }

    /// A new session took over (a reconnect): take input again. What the
    /// old one printed stays above.
    pub fn reopen(&mut self, cx: &mut Context<Self>) {
        if self.exited {
            self.exited = false;
            cx.notify();
        }
    }

    /// The grid size in cells, once the view has been laid out.
    pub fn size(&self) -> (u16, u16) {
        (self.grid.columns as u16, self.grid.lines as u16)
    }

    pub fn title(&self) -> SharedString {
        self.title.clone()
    }

    pub fn has_exited(&self) -> bool {
        self.exited
    }

    fn on_terminal_event(&mut self, event: AlacEvent, cx: &mut Context<Self>) {
        match event {
            AlacEvent::Wakeup => {
                self.drew(cx);
                cx.notify();
            }
            AlacEvent::CursorBlinkingChange | AlacEvent::MouseCursorDirty => cx.notify(),
            AlacEvent::Title(title) => {
                self.title = title.into();
                cx.emit(TerminalEvent::TitleChanged(self.title.clone()));
            }
            AlacEvent::ResetTitle => {
                self.title = "Terminal".into();
                cx.emit(TerminalEvent::TitleChanged(self.title.clone()));
            }
            AlacEvent::PtyWrite(text) => self.write(text.into_bytes()),
            AlacEvent::ClipboardStore(_, text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text))
            }
            AlacEvent::ClipboardLoad(_, format) => {
                let text = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                self.write(format(&text).into_bytes());
            }
            AlacEvent::TextAreaSizeRequest(format) => {
                let size = window_size(self.grid, self.cell);
                self.write(format(size).into_bytes());
            }
            AlacEvent::ColorRequest(..) | AlacEvent::Bell => {}
            AlacEvent::Exit | AlacEvent::ChildExit(_) => {
                if !self.exited {
                    self.exited = true;
                    cx.emit(TerminalEvent::Exited);
                    cx.notify();
                }
            }
        }
    }

    fn write(&self, bytes: Vec<u8>) {
        if self.exited {
            return;
        }
        match &self.backend {
            Backend::Local(notifier) => notifier.notify(bytes),
            Backend::Remote { io, .. } => io.write(bytes),
        }
    }

    fn send_key(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        let mut term = self.term.lock();
        term.scroll_display(Scroll::Bottom);
        term.selection = None;
        drop(term);
        self.typed(bytes.to_vec(), cx);
        cx.notify();
    }

    /// Takes what the user typed: written at once, or through the guard.
    fn typed(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if self.exited {
            return;
        }
        match &mut self.guard {
            Some(guard) => {
                guard.push(&bytes);
                self.pump(cx);
            }
            None => self.write_typed(bytes, cx),
        }
    }

    /// Writes what the user typed and tells listeners about it.
    fn write_typed(&self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        cx.emit(TerminalEvent::Input(bytes.clone()));
        self.write(bytes);
    }

    /// Reports lines as the user types them, and has Enter wait for
    /// [`Self::answer_line`]. Turning it off lets waiting input through,
    /// except a line that was being held.
    pub fn set_line_guard(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.guard.is_some() {
            return;
        }
        self.guard_timer = None;
        self.settle_timer = None;
        if on {
            self.guard = Some(Guard::default());
            return;
        }
        let Some(guard) = self.guard.take() else {
            return;
        };
        if !matches!(guard.wait, Some(Wait::Held(_))) {
            if guard.wait.is_some() {
                self.write_typed(b"\r".to_vec(), cx);
            }
            for piece in guard.queue {
                self.write_typed(piece_bytes(piece), cx);
            }
        }
        cx.notify();
    }

    pub fn has_line_guard(&self) -> bool {
        self.guard.is_some()
    }

    /// Decides about the line reported as `id`; too late does nothing.
    pub fn answer_line(&mut self, id: u32, action: LineAction, cx: &mut Context<Self>) {
        let Some(guard) = self.guard.as_mut().filter(|g| g.is_waiting_for(id)) else {
            return;
        };
        self.guard_timer = None;
        match action {
            LineAction::Hold => {
                guard.wait = Some(Wait::Held(id));
                self.guard_timeout(guard::HOLD_WAIT, Wait::Held(id), cx);
                return;
            }
            LineAction::Send => self.enter(cx),
            LineAction::Replace(text) => {
                // Windows shells clear the line on Escape; readline-like
                // ones with End and then "delete to the start".
                let local = matches!(self.backend, Backend::Local(_));
                let clear: &[u8] = if cfg!(windows) && local {
                    b"\x1b"
                } else {
                    b"\x05\x15"
                };
                let mut bytes = clear.to_vec();
                bytes.extend(
                    text.chars()
                        .filter(|c| !c.is_control())
                        .collect::<String>()
                        .bytes(),
                );
                self.write_typed(bytes, cx);
                self.enter(cx);
            }
            LineAction::Drop => {
                guard.queue.clear();
                guard.wait = None;
            }
        }
        self.pump(cx);
    }

    /// Shows `text` after the cursor for the user to take with Right or
    /// End, while lines are guarded.
    pub fn suggest(&mut self, text: Option<String>, cx: &mut Context<Self>) {
        // While a key is being drawn the suggestion is for an older line.
        if let Some(guard) = self.guard.as_mut().filter(|g| !g.drawing) {
            guard.suggestion = guard::clean_suggestion(text);
            cx.notify();
        }
    }

    pub fn suggestion(&self) -> Option<&str> {
        self.guard.as_ref()?.suggestion.as_deref()
    }

    /// Lets the waiting Enter through.
    fn enter(&mut self, cx: &mut Context<Self>) {
        if let Some(guard) = &mut self.guard {
            guard.wait = None;
            guard.new_line();
        }
        self.write_typed(b"\r".to_vec(), cx);
    }

    /// Writes queued input up to an Enter that has to wait.
    fn pump(&mut self, cx: &mut Context<Self>) {
        // A full-screen program has no command line.
        let full_screen = self.term.lock().mode().contains(TermMode::ALT_SCREEN);
        loop {
            let Some(guard) = self.guard.as_mut().filter(|g| g.wait.is_none()) else {
                return;
            };
            let Some(piece) = guard.queue.pop_front() else {
                return;
            };
            guard.suggestion = None;
            match piece {
                Piece::Keys(bytes) => {
                    if full_screen {
                        guard.new_line();
                    } else {
                        guard.drawing = true;
                        if guard.prompt.is_none() {
                            let before = self.line_text(true);
                            if let Some(guard) = &mut self.guard {
                                guard.prompt = Some(before);
                            }
                        }
                    }
                    self.write_typed(bytes, cx);
                }
                Piece::Interrupt => {
                    guard.new_line();
                    self.write_typed(vec![0x03], cx);
                }
                // An Enter on its own has no line to look at.
                Piece::Enter if full_screen || guard.prompt.is_none() => self.enter(cx),
                Piece::Enter if guard.drawing => {
                    guard.wait = Some(Wait::Echo);
                    self.guard_timeout(guard::ECHO_WAIT, Wait::Echo, cx);
                }
                Piece::Enter => self.ask_about_line(cx),
            }
        }
    }

    /// Reports the entered line and waits for the answer.
    fn ask_about_line(&mut self, cx: &mut Context<Self>) {
        let text = self.line_text(false);
        let Some(guard) = &mut self.guard else { return };
        let line = guard.line(&text);
        if line.input.as_deref() == Some("") {
            // Nothing shows, as when typing a password: not for plugins.
            self.enter(cx);
            return;
        }
        let id = guard.next_id();
        guard.wait = Some(Wait::Answer(id));
        cx.emit(TerminalEvent::LineEntered { id, line });
        self.guard_timeout(guard::ANSWER_WAIT, Wait::Answer(id), cx);
    }

    /// Goes on by itself if `wait` is still what Enter waits for.
    fn guard_timeout(&mut self, after: std::time::Duration, wait: Wait, cx: &mut Context<Self>) {
        self.guard_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |this, cx| {
                if this.guard.as_ref().and_then(|g| g.wait) != Some(wait) {
                    return;
                }
                match wait {
                    Wait::Echo => {
                        this.ask_about_line(cx);
                        this.pump(cx);
                    }
                    Wait::Answer(id) => this.answer_line(id, LineAction::Send, cx),
                    Wait::Held(id) => this.answer_line(id, LineAction::Drop, cx),
                }
            });
        }));
    }

    /// The program drew something: once it stops, the line is looked at.
    fn drew(&mut self, cx: &mut Context<Self>) {
        if self.guard.as_ref().is_none_or(|g| g.prompt.is_none()) {
            return;
        }
        self.settle_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(guard::SETTLE).await;
            let _ = this.update(cx, |this, cx| this.settled(cx));
        }));
    }

    fn settled(&mut self, cx: &mut Context<Self>) {
        let text = self.line_text(false);
        let Some(guard) = self.guard.as_mut().filter(|g| g.prompt.is_some()) else {
            return;
        };
        guard.drawing = false;
        let line = guard.line(&text);
        if guard.wait == Some(Wait::Echo) {
            self.guard_timer = None;
            self.ask_about_line(cx);
            self.pump(cx);
        } else if line != guard.seen {
            guard.seen = line.clone();
            guard.suggestion = None;
            cx.emit(TerminalEvent::LineChanged(line));
            cx.notify();
        }
    }

    /// The line the cursor is on, rows it wraps over joined; with
    /// `to_cursor` only what is before the cursor.
    fn line_text(&self, to_cursor: bool) -> String {
        let term = self.term.lock();
        let grid = term.grid();
        let cursor = grid.cursor.point;
        let last = term.last_column();
        let wraps = |line: Line| grid[line][last].flags.contains(Flags::WRAPLINE);
        let mut first = cursor.line;
        while first > term.topmost_line() && wraps(first - 1) {
            first -= 1;
        }
        let mut text = String::new();
        let mut line = first;
        loop {
            for column in 0..term.columns() {
                let after =
                    line > cursor.line || (line == cursor.line && column >= cursor.column.0);
                let cell = &grid[line][Column(column)];
                // A shell's own dimmed completion wasn't typed.
                if after && (to_cursor || (cell.c != ' ' && is_ghost(cell))) {
                    return text;
                }
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                text.push(if cell.flags.contains(Flags::HIDDEN) {
                    ' '
                } else {
                    cell.c
                });
                text.extend(cell.zerowidth().into_iter().flatten());
            }
            if !wraps(line) || line >= term.bottommost_line() {
                return text;
            }
            line += 1;
        }
    }

    /// Writes input typed in another session (broadcast).
    pub fn send_input(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.term.lock().scroll_display(Scroll::Bottom);
        self.write(bytes.to_vec());
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let m = &keystroke.modifiers;

        let copy_key = keystroke.key == "c" && (m.platform || (m.control && !m.alt));
        if copy_key && (m.shift || m.platform || self.has_selection()) {
            self.copy_and_clear_selection(cx);
            cx.stop_propagation();
            return;
        }

        let paste_key = keystroke.key == "v"
            && ((m.platform && !m.control && !m.alt) || (m.control && m.shift && !m.alt));
        if paste_key {
            self.paste_clipboard(cx);
            cx.stop_propagation();
            return;
        }

        // Plain characters arrive through the input handler (WM_CHAR, IME), so
        // handling them here as well would send every letter twice.
        if event.prefer_character_input || input::is_plain_text(keystroke) {
            return;
        }

        if self.backspace_ctrl_h && keystroke.key == "backspace" && !m.control && !m.alt && !m.shift
        {
            self.typed(vec![0x08], cx);
            cx.stop_propagation();
            return;
        }

        let plain = !(m.control || m.alt || m.shift || m.platform);
        if plain && matches!(keystroke.key.as_str(), "right" | "end") {
            let taken = self.guard.as_mut().and_then(|g| g.suggestion.take());
            if let Some(text) = taken {
                self.typed(text.into_bytes(), cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }

        let mode = *self.term.lock().mode();
        if let Some(bytes) = input::to_bytes(keystroke, mode) {
            let mut term = self.term.lock();
            term.scroll_display(Scroll::Bottom);
            term.selection = None;
            drop(term);
            self.typed(bytes, cx);
            cx.stop_propagation();
        }
    }

    /// Types `text` into the session as if the user did, then presses Enter
    /// (snippets, PRD T-6). Lines are sent one by one so a shell runs each.
    pub fn run_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.replace("\r\n", "\n");
        let mut bytes = text.trim_end_matches('\n').replace('\n', "\r").into_bytes();
        bytes.push(b'\r');
        self.term.lock().scroll_display(Scroll::Bottom);
        self.write(bytes);
        cx.notify();
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.paste_text(&text, cx);
        }
    }

    fn copy_and_clear_selection(&mut self, cx: &mut Context<Self>) {
        self.copy_selection(cx);
        self.term.lock().selection = None;
        cx.notify();
    }

    fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if bracketed {
            self.typed(format!("\x1b[200~{text}\x1b[201~").into_bytes(), cx);
        } else {
            self.typed(text.into_bytes(), cx);
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(cell) = self.cell else { return };
        let delta = event.delta.pixel_delta(cell.height).y / cell.height;
        self.scroll_remainder += delta;
        let lines = self.scroll_remainder.trunc() as i32;
        if lines == 0 {
            return;
        }
        self.scroll_remainder -= lines as f32;
        let mode = *self.term.lock().mode();
        let shift = event.modifiers.shift;
        if mode.intersects(TermMode::MOUSE_MODE) && !shift {
            // The program (tmux with `mouse on`, vim, htop…) scrolls itself.
            let (column, row) = self.cell_at(event.position).0;
            let button = if lines > 0 { 64 } else { 65 };
            let report = mouse_report(mode, button, column, row, true, &event.modifiers);
            for _ in 0..lines.unsigned_abs() {
                self.write(report.clone());
            }
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) && !shift {
            // A full-screen program without the mouse (less, tmux without
            // `mouse on`) gets arrow keys, as other terminals do.
            let app = mode.contains(TermMode::APP_CURSOR);
            let key: &[u8] = match (lines > 0, app) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            self.write(key.repeat(lines.unsigned_abs() as usize));
        } else {
            self.term.lock().scroll_display(Scroll::Delta(lines));
            cx.notify();
        }
    }

    /// The viewport cell under `position` (column, row), and the half of
    /// that cell it is on.
    fn cell_at(&self, position: Point<Pixels>) -> ((usize, usize), Side) {
        let Some(cell) = self.cell else {
            return ((0, 0), Side::Left);
        };
        let x = ((position.x - self.origin.x) / cell.width).max(0.);
        let y = ((position.y - self.origin.y) / cell.height).max(0.);
        let column = (x.floor() as usize).min(self.grid.columns.saturating_sub(1));
        let row = (y.floor() as usize).min(self.grid.lines.saturating_sub(1));
        let side = if x.fract() > 0.5 {
            Side::Right
        } else {
            Side::Left
        };
        ((column, row), side)
    }

    /// The grid point (scrollback included) under `position`.
    fn point_at(&self, position: Point<Pixels>) -> (GridPoint, Side) {
        let ((column, row), side) = self.cell_at(position);
        let offset = self.term.lock().grid().display_offset() as i32;
        (
            GridPoint::new(Line(row as i32 - offset), Column(column)),
            side,
        )
    }

    fn has_selection(&self) -> bool {
        self.term
            .lock()
            .selection
            .as_ref()
            .is_some_and(|s| !s.is_empty())
    }

    /// Puts the selected text on the clipboard; returns whether there was any.
    fn copy_selection(&self, cx: &mut Context<Self>) -> bool {
        let text = self
            .term
            .lock()
            .selection_to_string()
            .filter(|t| !t.is_empty());
        match text {
            Some(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                cx.emit(TerminalEvent::Copied(text));
                true
            }
            None => false,
        }
    }

    /// Whether the program wants mouse clicks (Shift overrides, to select).
    fn wants_mouse(&self, modifiers: &Modifiers) -> Option<TermMode> {
        let mode = *self.term.lock().mode();
        (mode.intersects(TermMode::MOUSE_MODE) && !modifiers.shift && !self.exited).then_some(mode)
    }

    fn on_left_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        if let Some(mode) = self.wants_mouse(&event.modifiers) {
            let (column, row) = self.cell_at(event.position).0;
            self.reporting = true;
            self.write(mouse_report(mode, 0, column, row, true, &event.modifiers));
            return;
        }
        let (point, side) = self.point_at(event.position);
        let kind = match event.click_count {
            2 => SelectionType::Semantic,
            n if n >= 3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        self.term.lock().selection = Some(Selection::new(kind, point, side));
        self.selecting = true;
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if self.reporting {
            let mode = *self.term.lock().mode();
            if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                let (column, row) = self.cell_at(event.position).0;
                self.write(mouse_report(mode, 32, column, row, true, &event.modifiers));
            }
            return;
        }
        if !self.selecting {
            return;
        }
        let (point, side) = self.point_at(event.position);
        if let Some(selection) = self.term.lock().selection.as_mut() {
            selection.update(point, side);
        }
        cx.notify();
    }

    fn on_left_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.reporting) {
            let mode = *self.term.lock().mode();
            let (column, row) = self.cell_at(event.position).0;
            self.write(mouse_report(mode, 0, column, row, false, &event.modifiers));
            return;
        }
        if !std::mem::take(&mut self.selecting) {
            return;
        }
        if !self.has_selection() {
            self.term.lock().selection = None;
        } else if TerminalStyle::get(cx).copy_on_select {
            self.copy_selection(cx);
        }
        cx.notify();
    }

    /// Fits the grid to the space the element was given.
    fn fit(&mut self, size: Size<Pixels>, cx: &mut Context<Self>) {
        let Some(cell) = self.cell else { return };
        let columns = ((size.width / cell.width).floor() as usize).max(2);
        let lines = ((size.height / cell.height).floor() as usize).max(1);
        let grid = GridSize { columns, lines };
        if grid == self.grid {
            return;
        }
        self.grid = grid;
        self.term.lock().resize(grid);
        match &mut self.backend {
            Backend::Local(notifier) => notifier.on_resize(window_size(grid, Some(cell))),
            Backend::Remote { io, .. } => io.resize(columns as u16, lines as u16),
        }
        cx.notify();
    }

    fn measure(&mut self, window: &mut Window, theme: &Theme, font_size: Pixels) -> CellMetrics {
        let mono = font(theme.mono_font_family.clone());
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&mono);
        let width = text_system
            .advance(font_id, font_size, 'm')
            .map(|size| size.width)
            .unwrap_or(font_size * 0.6);
        let metrics = CellMetrics {
            width,
            height: (font_size * 1.35).round(),
        };
        self.cell = Some(metrics);
        metrics
    }

    fn rows(
        &self,
        theme: &Theme,
        scheme: Option<&'static Scheme>,
        focused: bool,
    ) -> Vec<Vec<Segment>> {
        let term = self.term.lock();
        let marks = self.marks(&term);
        let content = term.renderable_content();
        let palette = Palette::new(theme, content.colors, scheme);
        // A local Windows shell draws in the console's 16 colors.
        let console = cfg!(windows) && matches!(self.backend, Backend::Local(_));
        let regular = font(theme.mono_font_family.clone());
        let bold = Font {
            weight: FontWeight::BOLD,
            ..regular.clone()
        };
        let show_cursor = content.mode.contains(TermMode::SHOW_CURSOR) && !self.exited;
        let cursor = content.cursor.point;
        let selection = content.selection;
        let selected_bg = palette
            .resolve(Color::Named(NamedColor::Foreground))
            .opacity(0.3);
        let offset = content.display_offset as i32;

        let mut rows: Vec<Vec<Segment>> = vec![Vec::new(); self.grid.lines];
        for indexed in content.display_iter {
            let row = (indexed.point.line.0 + offset) as usize;
            let Some(segments) = rows.get_mut(row) else {
                continue;
            };
            let cell = indexed.cell;
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }

            // ASCII is monospaced in the terminal font, so it can flow as one
            // run. Anything else (icons, CJK, emoji) may come from a fallback
            // font with another advance, so it gets its own segment pinned to
            // its grid column and the text after it starts fresh.
            let wide = !cell.c.is_ascii();
            let column = indexed.point.column.0;
            if wide || segments.last().is_none_or(|last| last.pinned) {
                segments.push(Segment {
                    column,
                    pinned: wide,
                    text: String::new(),
                    runs: Vec::new(),
                });
            }
            #[expect(
                clippy::expect_used,
                reason = "a segment was pushed above when none fit"
            )]
            let Segment { text, runs, .. } = segments.last_mut().expect("pushed above");

            let mut fg = cell.fg;
            let mut bg = cell.bg;
            if console {
                fg = crate::palette::console(fg, false);
                bg = crate::palette::console(bg, true);
            }
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            let mut color = palette.resolve(fg);
            if cell.flags.contains(Flags::DIM) {
                color = color.opacity(0.7);
            }
            let mut background =
                (bg != Color::Named(NamedColor::Background)).then(|| palette.resolve(bg));

            let mark = marks
                .get(row)
                .and_then(|marks| marks.get(column).copied().flatten());
            // On a background the program chose, another text color could be
            // unreadable, so it keeps its own.
            if let Some(mark) = mark.filter(|_| background.is_none()) {
                color = palette.resolve(Color::Named(mark.color.named()));
            }

            if selection.is_some_and(|r| r.contains(indexed.point)) {
                background = Some(selected_bg);
            }

            if self
                .found
                .as_ref()
                .is_some_and(|m| m.contains(&indexed.point))
            {
                background = Some(palette.resolve(Color::Named(NamedColor::Yellow)));
                color = palette.background();
            }

            if show_cursor && indexed.point == cursor {
                if focused {
                    background = Some(palette.cursor());
                    color = palette.background();
                } else {
                    background = Some(palette.cursor().opacity(0.35));
                }
            }

            let start = text.len();
            if cell.flags.contains(Flags::HIDDEN) {
                text.push(' ');
            } else {
                text.push(cell.c);
                if let Some(extra) = cell.zerowidth() {
                    text.extend(extra);
                }
            }
            let len = text.len() - start;

            let underline = (cell.flags.intersects(Flags::ALL_UNDERLINES)
                || mark.is_some_and(|m| m.underline))
            .then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(color),
                wavy: cell.flags.contains(Flags::UNDERCURL),
            });
            let strikethrough = cell
                .flags
                .contains(Flags::STRIKEOUT)
                .then(|| StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(color),
                });
            let run = TextRun {
                len,
                font: if cell.flags.contains(Flags::BOLD) || mark.is_some_and(|m| m.bold) {
                    bold.clone()
                } else {
                    regular.clone()
                },
                color,
                background_color: background,
                underline,
                strikethrough,
            };

            match runs.last_mut() {
                Some(last)
                    if last.font == run.font
                        && last.color == run.color
                        && last.background_color == run.background_color
                        && last.underline == run.underline
                        && last.strikethrough == run.strikethrough =>
                {
                    last.len += run.len
                }
                _ => runs.push(run),
            }
        }
        if let Some(text) = self.suggestion()
            && show_cursor
            && let Some(row) = rows.get_mut((cursor.line.0 + offset).max(0) as usize)
        {
            let room = self.grid.columns.saturating_sub(cursor.column.0);
            let text: String = text.chars().take(room).collect();
            row.push(Segment {
                column: cursor.column.0,
                pinned: true,
                runs: vec![TextRun {
                    len: text.len(),
                    font: regular,
                    color: palette
                        .resolve(Color::Named(NamedColor::Foreground))
                        .opacity(0.45),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                text,
            });
        }
        rows
    }

    /// What the plugins' highlights mark, per row and column shown; empty
    /// when there are none.
    fn marks<T>(&self, term: &Term<T>) -> Vec<Vec<Option<Mark>>> {
        let highlights = crate::highlight::highlights();
        if highlights.is_empty() {
            return Vec::new();
        }
        let grid = term.grid();
        let offset = grid.display_offset() as i32;
        let mut rows: Vec<RowText> = Vec::new();
        rows.resize_with(self.grid.lines, RowText::default);
        for indexed in grid.display_iter() {
            let flags = indexed.cell.flags;
            if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            if let Some(row) = rows.get_mut((indexed.point.line.0 + offset) as usize) {
                let c = if flags.contains(Flags::HIDDEN) {
                    ' '
                } else {
                    indexed.cell.c
                };
                row.push(c, indexed.point.column.0);
            }
        }
        rows.iter()
            .map(|row| row.marks(&highlights, self.grid.columns))
            .collect()
    }
}

/// Receives committed text (typed characters, IME results) and forwards it to
/// the PTY. The terminal keeps no editable buffer, so ranges are ignored.
impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        _: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        None
    }

    fn marked_text_range(
        &self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.is_empty() {
            return;
        }
        self.term.lock().scroll_display(Scroll::Bottom);
        self.typed(text.as_bytes().to_vec(), cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        _: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Drop for TerminalView {
    fn drop(&mut self) {
        match &self.backend {
            Backend::Local(notifier) => {
                let _ = notifier.0.send(Msg::Shutdown);
            }
            Backend::Remote { io, .. } => io.close(),
        }
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut theme = cx.theme().clone();
        let mut style = TerminalStyle::shown(cx);
        if self.scheme.is_some() {
            style.scheme = self.scheme;
        }
        if let Some(family) = style.font_family.clone() {
            theme.mono_font_family = family;
        }
        let font_size = style.font_size(theme.mono_font_size);
        let cell = self.measure(window, &theme, font_size);
        let focused = self.focus_handle.is_focused(window);
        let rows = self.rows(&theme, style.scheme, focused);
        let this = cx.entity().downgrade();
        let entity = cx.entity();
        let focus_handle = self.focus_handle.clone();

        div()
            .id("terminal")
            .role(Role::Terminal)
            .aria_label(self.title.clone())
            .key_context("Terminal")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &SendTab, _, cx| this.send_key(b"	", cx)))
            .on_action(cx.listener(|this, _: &SendBackTab, _, cx| this.send_key(b"[Z", cx)))
            .on_action(cx.listener(|this, _: &gpui_kit::base::input::Copy, _, cx| {
                if this.has_selection() {
                    // Consumed: Ctrl+C must not fall through to SIGINT.
                    this.copy_and_clear_selection(cx);
                    cx.stop_propagation();
                } else {
                    // Nothing to copy (Edit-menu Copy with no selection): let
                    // the keystroke fall through so Ctrl+C still sends SIGINT.
                    cx.propagate();
                }
            }))
            .on_action(
                cx.listener(|this, _: &gpui_kit::base::input::Paste, _, cx| {
                    this.paste_clipboard(cx);
                    cx.stop_propagation();
                }),
            )
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_left_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_left_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_left_up))
            .cursor(CursorStyle::IBeam)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(style.scheme.map_or(theme.background, Scheme::background))
            .text_color(style.scheme.map_or(theme.foreground, Scheme::foreground))
            .font_family(theme.mono_font_family.clone())
            .text_size(font_size)
            .line_height(cell.height)
            .p_2()
            .child(
                div()
                    .relative()
                    .size_full()
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                if let Some(this) = this.upgrade() {
                                    this.update(cx, |view, cx| {
                                        view.origin = bounds.origin;
                                        view.fit(bounds.size, cx)
                                    });
                                }
                            },
                            move |bounds, _, window, cx| {
                                window.handle_input(
                                    &focus_handle,
                                    ElementInputHandler::new(bounds, entity),
                                    cx,
                                );
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .children(rows.into_iter().enumerate().map(|(ix, segments)| {
                        div()
                            .id(ix)
                            .relative()
                            .h(cell.height)
                            .children(segments.into_iter().map(|segment| {
                                div()
                                    .absolute()
                                    .top_0()
                                    .left(cell.width * segment.column as f32)
                                    .whitespace_nowrap()
                                    .child(StyledText::new(segment.text).with_runs(segment.runs))
                            }))
                    }))
                    .when(self.exited, |this| {
                        this.child(
                            div()
                                .text_color(theme.muted_foreground)
                                .child(self.exit_message.clone()),
                        )
                    }),
            )
    }
}

/// A mouse event as the program asked to get it: SGR (`ESC [ <`) when it
/// turned that on, the classic `ESC [ M` bytes otherwise.
fn mouse_report(
    mode: TermMode,
    button: u8,
    column: usize,
    row: usize,
    pressed: bool,
    modifiers: &Modifiers,
) -> Vec<u8> {
    let mut code = button;
    if modifiers.shift {
        code += 4;
    }
    if modifiers.alt {
        code += 8;
    }
    if modifiers.control {
        code += 16;
    }
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if pressed { 'M' } else { 'm' };
        return format!("\x1b[<{code};{};{}{end}", column + 1, row + 1).into_bytes();
    }
    // The old encoding has no release per button: it reports button 3.
    if !pressed {
        code = 3 + (code & !3);
    }
    let pos = |v: usize| (32 + 1 + v).min(255) as u8;
    vec![0x1b, b'[', b'M', 32 + code, pos(column), pos(row)]
}

fn window_size(grid: GridSize, cell: Option<CellMetrics>) -> WindowSize {
    let (w, h) = cell
        .map(|c| (c.width.as_f32() as u16, c.height.as_f32() as u16))
        .unwrap_or((8, 16));
    WindowSize {
        num_lines: grid.lines as u16,
        num_cols: grid.columns as u16,
        cell_width: w,
        cell_height: h,
    }
}

/// The bytes a queued piece stands for.
fn piece_bytes(piece: Piece) -> Vec<u8> {
    match piece {
        Piece::Keys(bytes) => bytes,
        Piece::Enter => vec![b'\r'],
        Piece::Interrupt => vec![0x03],
    }
}

/// Whether a cell is drawn the way shells draw their own suggestions:
/// dimmed or in a dark gray.
fn is_ghost(cell: &alacritty_terminal::term::cell::Cell) -> bool {
    cell.flags.contains(Flags::DIM)
        || matches!(
            cell.fg,
            Color::Named(NamedColor::BrightBlack) | Color::Indexed(8 | 232..=245)
        )
}

fn home() -> Option<std::path::PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(Into::into)
}

fn default_shell() -> Option<tty::Shell> {
    if cfg!(windows) {
        Some(tty::Shell::new(
            "powershell.exe".into(),
            vec!["-NoLogo".into()],
        ))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, AppContext as _, ClipboardItem, TestAppContext, VisualContext as _,
    };

    use super::{LineAction, LineText, LocalProgram, RemoteIo, TerminalEvent, TerminalView};
    use crate::guard;
    use alacritty_terminal::grid::Dimensions as _;

    struct RecordingIo(Rc<RefCell<Vec<u8>>>);

    impl RemoteIo for RecordingIo {
        fn write(&self, bytes: Vec<u8>) {
            self.0.borrow_mut().extend_from_slice(&bytes);
        }
        fn resize(&self, _: u16, _: u16) {}
        fn close(&self) {}
    }

    fn terminal(
        cx: &mut TestAppContext,
    ) -> (
        gpui_kit::Entity<TerminalView>,
        Rc<RefCell<Vec<u8>>>,
        AnyWindowHandle,
    ) {
        cx.update(|app| {
            gpui_kit::init(app);
            crate::init(app);
        });
        let sent = Rc::new(RefCell::new(Vec::new()));
        let io = RecordingIo(sent.clone());
        let terminal = cx.update(|app| TerminalView::remote(io, "test", app));
        let terminal_view = terminal.clone();
        let (_root, window) =
            cx.add_window_view(|window, cx| gpui_kit::base::Root::new(terminal_view, window, cx));
        let handle = window.window_handle();
        window.update(|win, cx| {
            let focus = terminal.read(cx).focus_handle.clone();
            focus.focus(win, cx);
            cx.write_to_clipboard(ClipboardItem::new_string("hello\nworld".to_string()));
        });
        (terminal, sent, handle)
    }

    fn press(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
        cx.update_window(window, |_, win, cx| {
            win.press(key, cx);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn output_tap_sees_fed_bytes_and_cursor_line(cx: &mut TestAppContext) {
        let (terminal, _sent, _window) = terminal(cx);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let tap_seen = seen.clone();
        terminal.update(cx, |view, cx| {
            view.set_output_tap(Some(std::sync::Arc::new(move |bytes: &[u8]| {
                tap_seen.lock().unwrap().extend_from_slice(bytes);
            })));
            view.feed(b"$ sudo ls\r\n[sudo] password for budi: ", cx);
        });
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            b"$ sudo ls\r\n[sudo] password for budi: "
        );
        let line = terminal.read_with(cx, |view, _| view.cursor_line());
        assert_eq!(line.trim_end(), "[sudo] password for budi:");
        terminal.update(cx, |view, cx| {
            view.set_output_tap(None);
            view.feed(b"x", cx);
        });
        assert_eq!(seen.lock().unwrap().len(), 37);
    }

    /// Lines the guard reported: `Some(id)` for an entered one.
    type Lines = Rc<RefCell<Vec<(Option<u32>, LineText)>>>;

    /// A guarded terminal showing the prompt `$ `.
    fn guarded(
        cx: &mut TestAppContext,
    ) -> (
        gpui_kit::Entity<TerminalView>,
        Rc<RefCell<Vec<u8>>>,
        AnyWindowHandle,
        Lines,
    ) {
        let (terminal, sent, window) = terminal(cx);
        let lines: Lines = Default::default();
        let seen = lines.clone();
        cx.update(|cx| {
            cx.subscribe(&terminal, move |_, event: &TerminalEvent, _| match event {
                TerminalEvent::LineChanged(line) => seen.borrow_mut().push((None, line.clone())),
                TerminalEvent::LineEntered { id, line } => {
                    seen.borrow_mut().push((Some(*id), line.clone()))
                }
                _ => {}
            })
            .detach();
        });
        terminal.update(cx, |view, cx| {
            view.feed(b"$ ", cx);
            view.set_line_guard(true, cx);
        });
        (terminal, sent, window, lines)
    }

    /// Types and echoes `text` the way a shell does.
    fn type_text(cx: &mut TestAppContext, terminal: &gpui_kit::Entity<TerminalView>, text: &str) {
        terminal.update(cx, |view, cx| {
            view.typed(text.as_bytes().to_vec(), cx);
            view.feed(text.as_bytes(), cx);
        });
        cx.executor().advance_clock(guard::SETTLE);
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn guarded_enter_waits_for_the_answer(cx: &mut TestAppContext) {
        let (terminal, sent, window, lines) = guarded(cx);
        type_text(cx, &terminal, "rm -rf /");
        let line = LineText {
            text: "$ rm -rf /".into(),
            input: Some("rm -rf /".into()),
        };
        assert_eq!(lines.borrow().as_slice(), [(None, line.clone())]);
        press(cx, window, "enter");
        assert_eq!(lines.borrow().last(), Some(&(Some(1), line)));
        assert_eq!(sent.borrow().as_slice(), b"rm -rf /");

        // Held far past the usual wait, then dropped: no Enter, and the
        // line can be entered again.
        terminal.update(cx, |v, cx| v.answer_line(1, LineAction::Hold, cx));
        cx.executor().advance_clock(guard::ANSWER_WAIT * 10);
        cx.run_until_parked();
        assert_eq!(sent.borrow().as_slice(), b"rm -rf /");
        terminal.update(cx, |v, cx| v.answer_line(1, LineAction::Drop, cx));
        assert_eq!(sent.borrow().as_slice(), b"rm -rf /");
        sent.borrow_mut().clear();
        press(cx, window, "enter");
        terminal.update(cx, |v, cx| {
            v.answer_line(2, LineAction::Replace("ls".into()), cx)
        });
        assert_eq!(sent.borrow().as_slice(), b"\x05\x15ls\r");
    }

    #[gpui_kit::test]
    fn guarded_enter_goes_through_without_an_answer(cx: &mut TestAppContext) {
        let (terminal, sent, window, _) = guarded(cx);
        type_text(cx, &terminal, "ls");
        press(cx, window, "enter");
        // Typing ahead keeps its order.
        terminal.update(cx, |v, cx| v.typed(b"pwd".to_vec(), cx));
        assert_eq!(sent.borrow().as_slice(), b"ls");
        cx.executor().advance_clock(guard::ANSWER_WAIT);
        cx.run_until_parked();
        assert_eq!(sent.borrow().as_slice(), b"ls\rpwd");
    }

    #[gpui_kit::test]
    fn guard_leaves_passwords_and_bare_enters_alone(cx: &mut TestAppContext) {
        let (terminal, sent, window, lines) = guarded(cx);
        press(cx, window, "enter");
        assert_eq!(sent.borrow().as_slice(), b"\r");
        terminal.update(cx, |v, cx| {
            v.feed(b"\r\nPassword: ", cx);
            v.typed(b"secret\r".to_vec(), cx);
        });
        cx.executor().advance_clock(guard::ECHO_WAIT);
        cx.run_until_parked();
        assert_eq!(sent.borrow().as_slice(), b"\rsecret\r");
        assert!(lines.borrow().is_empty(), "{:?}", lines.borrow());
    }

    #[gpui_kit::test]
    fn guard_joins_wrapped_rows_and_skips_ghost_text(cx: &mut TestAppContext) {
        let (terminal, _sent, _window, lines) = guarded(cx);
        let columns = terminal.read_with(cx, |v, _| v.size().0 as usize);
        let long = "x".repeat(columns + 5);
        type_text(cx, &terminal, &long);
        assert_eq!(lines.borrow()[0].1.input.as_deref(), Some(long.as_str()));
        // Gray text after the cursor is the shell's own suggestion.
        terminal.update(cx, |v, cx| v.feed(b"\x1b7\x1b[90mghost\x1b[0m\x1b8", cx));
        cx.executor().advance_clock(guard::SETTLE);
        cx.run_until_parked();
        assert_eq!(lines.borrow().len(), 1, "{:?}", lines.borrow());
    }

    #[gpui_kit::test]
    fn ctrl_c_frees_a_held_line(cx: &mut TestAppContext) {
        let (terminal, sent, window, _) = guarded(cx);
        type_text(cx, &terminal, "ls");
        press(cx, window, "enter");
        terminal.update(cx, |v, cx| v.answer_line(1, LineAction::Hold, cx));
        press(cx, window, "ctrl-c");
        assert_eq!(sent.borrow().as_slice(), b"ls\x03");
        terminal.update(cx, |v, cx| v.answer_line(1, LineAction::Send, cx));
        assert_eq!(sent.borrow().as_slice(), b"ls\x03");
    }

    #[gpui_kit::test]
    fn full_screen_programs_are_not_guarded(cx: &mut TestAppContext) {
        let (terminal, sent, _window, lines) = guarded(cx);
        terminal.update(cx, |v, cx| {
            v.feed(b"\x1b[?1049h", cx);
            v.typed(b":wq\r".to_vec(), cx);
        });
        assert_eq!(sent.borrow().as_slice(), b":wq\r");
        assert!(lines.borrow().is_empty());
    }

    #[gpui_kit::test]
    fn a_suggestion_is_taken_with_right(cx: &mut TestAppContext) {
        let (terminal, sent, window, _) = guarded(cx);
        type_text(cx, &terminal, "git st");
        terminal.update(cx, |v, cx| v.suggest(Some("atus".into()), cx));
        assert_eq!(
            terminal.read_with(cx, |v, _| v.suggestion().map(str::to_string)),
            Some("atus".into())
        );
        press(cx, window, "right");
        assert_eq!(sent.borrow().as_slice(), b"git status");
        // Taken: the next Right moves the cursor.
        press(cx, window, "right");
        assert_eq!(sent.borrow().as_slice(), b"git status\x1b[C");
    }

    #[gpui_kit::test]
    fn turning_the_guard_off_lets_input_through(cx: &mut TestAppContext) {
        let (terminal, sent, window, _) = guarded(cx);
        type_text(cx, &terminal, "ls");
        press(cx, window, "enter");
        terminal.update(cx, |v, cx| v.set_line_guard(false, cx));
        assert_eq!(sent.borrow().as_slice(), b"ls\r");
    }

    #[gpui_kit::test]
    async fn a_program_runs_in_its_own_terminal(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (name, args) = if cfg!(windows) {
            ("cmd.exe", ["/c", "echo %HEXA_TEST% & cd"])
        } else {
            ("sh", ["-c", "echo $HEXA_TEST; pwd"])
        };
        let path = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join(name))
            .find(|file| file.is_file())
            .unwrap();
        let program = LocalProgram {
            path,
            args: args.map(str::to_string).to_vec(),
            folder: Some(std::env::temp_dir()),
            env: vec![("HEXA_TEST".into(), "from plugin".into())],
        };
        let terminal = cx.update(|cx| TerminalView::program(program, cx)).unwrap();
        let started = std::time::Instant::now();
        while !terminal.read_with(cx, |v, _| v.has_exited()) {
            assert!(started.elapsed().as_secs() < 20, "the program didn't end");
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
        let shown = terminal.read_with(cx, |v, _| {
            let term = v.term.lock();
            term.bounds_to_string(
                alacritty_terminal::index::Point::new(term.topmost_line(), 0.into()),
                alacritty_terminal::index::Point::new(term.bottommost_line(), term.last_column()),
            )
        });
        assert!(shown.contains("from plugin"), "{shown}");
    }

    #[gpui_kit::test]
    fn terminal_paste_accepts_cmd_v_and_ctrl_shift_v(cx: &mut TestAppContext) {
        let (_terminal, sent, window) = terminal(cx);
        press(cx, window, "cmd-v");
        assert_eq!(sent.borrow().as_slice(), b"hello\rworld");
        sent.borrow_mut().clear();
        press(cx, window, "ctrl-shift-v");
        assert_eq!(sent.borrow().as_slice(), b"hello\rworld");
    }

    #[gpui_kit::test]
    fn terminal_paste_wraps_when_bracketed_paste_enabled(cx: &mut TestAppContext) {
        let (terminal, sent, window) = terminal(cx);
        terminal.update(cx, |view, cx| {
            view.feed(b"\x1b[?2004h", cx);
        });
        press(cx, window, "cmd-v");
        assert_eq!(sent.borrow().as_slice(), b"\x1b[200~hello\rworld\x1b[201~");
    }

    #[gpui_kit::test]
    fn terminal_handles_input_copy_and_paste_actions(cx: &mut TestAppContext) {
        let (terminal, sent, window) = terminal(cx);
        cx.dispatch_action(window, gpui_kit::base::input::Paste);
        assert_eq!(sent.borrow().as_slice(), b"hello\rworld");
        sent.borrow_mut().clear();

        terminal.update(cx, |view, cx| {
            view.feed(b"hello world", cx);
            use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
            use alacritty_terminal::selection::{Selection, SelectionType};
            let mut selection = Selection::new(
                SelectionType::Simple,
                GridPoint::new(Line(0), Column(0)),
                Side::Left,
            );
            selection.update(GridPoint::new(Line(0), Column(4)), Side::Right);
            view.term.lock().selection = Some(selection);
        });
        cx.dispatch_action(window, gpui_kit::base::input::Copy);
        let clipboard = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        assert_eq!(clipboard, "hello");
    }

    #[gpui_kit::test]
    fn terminal_cmd_c_without_selection_does_not_send_sigint(cx: &mut TestAppContext) {
        let (_terminal, sent, window) = terminal(cx);
        press(cx, window, "ctrl-c");
        assert_eq!(sent.borrow().as_slice(), &[0x03]);
        sent.borrow_mut().clear();
        press(cx, window, "cmd-c");
        assert!(
            sent.borrow().is_empty(),
            "cmd-c without selection sent {:?}",
            sent.borrow()
        );
    }
}

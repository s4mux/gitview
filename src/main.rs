//! gitview — read-only browser for branches, commits, diffs and submodules.

use anyhow::{Context, Result};
use gitview::app::{App, Key, Message, MouseInput, Options};
use gitview::{git, ui};
use clap::{Parser, ValueEnum};
use gitview::git::log::Order;
use gitview::highlight::ColorDepth;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::{Terminal, TerminalOptions, Viewport};
use std::io::{self, Stdout};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "gitview",
    version,
    about = "Browse branches, commits, diffs and submodules of a git repository"
)]
struct Cli {
    /// Repository to open; any path inside the work tree will do.
    #[arg(default_value = ".")]
    path: PathBuf,

    /// Maximum number of commits to load.
    #[arg(short = 'n', long, default_value_t = 2000)]
    limit: usize,

    /// Initial commit order.
    #[arg(long, value_enum, default_value_t = OrderArg::Topo)]
    order: OrderArg,

    /// Leave the mouse alone, keeping the terminal's own text selection.
    #[arg(long)]
    no_mouse: bool,

    /// Show diffs without syntax highlighting.
    #[arg(long)]
    no_highlight: bool,

    /// Colour scheme for the diff. Pass `list` to see the available ones.
    #[arg(long, default_value = gitview::highlight::DEFAULT_THEME)]
    theme: String,

    /// Columns a tab occupies in the diff.
    #[arg(long, default_value_t = 4)]
    tab_width: usize,

    /// Colour depth to emit. Detection relies on COLORTERM, which some
    /// terminals do not set even when they support true colour.
    #[arg(long, value_enum, default_value_t = ColorArg::Auto)]
    color: ColorArg,
}

#[derive(Clone, Copy, ValueEnum)]
enum ColorArg {
    /// Detect from COLORTERM and TERM.
    Auto,
    /// 24-bit colour.
    #[value(name = "24bit")]
    TrueColor,
    /// The xterm 256-colour palette.
    #[value(name = "256")]
    Ansi256,
    /// The 16 basic ANSI colours.
    #[value(name = "16")]
    Ansi16,
}

impl From<ColorArg> for ColorDepth {
    fn from(value: ColorArg) -> Self {
        match value {
            ColorArg::Auto => ColorDepth::detect(),
            ColorArg::TrueColor => ColorDepth::TrueColor,
            ColorArg::Ansi256 => ColorDepth::Ansi256,
            ColorArg::Ansi16 => ColorDepth::Ansi16,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum OrderArg {
    /// Keep each branch's commits together.
    Topo,
    /// Strict reverse chronological order.
    Date,
}

impl From<OrderArg> for Order {
    fn from(value: OrderArg) -> Self {
        match value {
            OrderArg::Topo => Order::Topo,
            OrderArg::Date => Order::Date,
        }
    }
}

type Backend = CrosstermBackend<Stdout>;

fn main() -> Result<()> {
    let cli = Cli::parse();

    if cli.limit == 0 {
        anyhow::bail!("--limit must be at least 1");
    }

    if cli.theme == "list" {
        for name in gitview::highlight::available_themes() {
            println!("{name}");
        }
        return Ok(());
    }

    let repo = git::discover(&cli.path).with_context(|| {
        format!(
            "could not find a git repository at {}",
            cli.path.display()
        )
    })?;
    let mut app = App::new(
        repo,
        Options {
            limit: cli.limit,
            order: cli.order.into(),
            highlight: !cli.no_highlight,
            theme: cli.theme,
            tab_width: cli.tab_width,
            depth: cli.color.into(),
        },
    )?;

    let mouse = !cli.no_mouse;
    let mut terminal = setup(mouse)?;
    let result = run(&mut terminal, &mut app);
    restore(mouse);
    result
}

fn setup(mouse: bool) -> Result<Terminal<Backend>> {
    enable_raw_mode().context("could not switch the terminal to raw mode")?;
    let mut out = io::stdout();
    execute!(out, EnterAlternateScreen)?;
    if mouse {
        execute!(out, EnableMouseCapture)?;
    }

    // Leave the terminal usable if we panic mid-draw.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore(mouse);
        previous(info);
    }));

    let terminal = Terminal::with_options(
        CrosstermBackend::new(out),
        TerminalOptions {
            viewport: Viewport::Fullscreen,
        },
    )?;
    Ok(terminal)
}

/// Best-effort terminal cleanup; called from both the happy path and the
/// panic hook, so failures here must not mask the original error.
fn restore(mouse: bool) {
    let mut out = io::stdout();
    if mouse {
        let _ = execute!(out, DisableMouseCapture);
    }
    let _ = execute!(out, LeaveAlternateScreen);
    let _ = disable_raw_mode();
}

fn run(terminal: &mut Terminal<Backend>, app: &mut App) -> Result<()> {
    let (tx, rx): (Sender<Message>, Receiver<Message>) = mpsc::channel();

    loop {
        terminal.draw(|frame| ui::draw(frame, app))?;

        // The timeout keeps the loop responsive to background fetches.
        if event::poll(Duration::from_millis(150))? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    if let Some(key) = translate_key(key) {
                        app.handle_key(key, &tx);
                    }
                }
                Event::Mouse(mouse) => {
                    if let Some(input) = translate_mouse(mouse) {
                        app.handle_mouse(input);
                    }
                }
                _ => {}
            }
        }

        while let Ok(message) = rx.try_recv() {
            app.handle_message(message);
        }

        if app.quit {
            return Ok(());
        }
    }
}

fn translate_key(key: KeyEvent) -> Option<Key> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let translated = match key.code {
        KeyCode::Char('c' | 'C') if ctrl => Key::Quit,
        KeyCode::Char('d' | 'D') if ctrl => Key::HalfPageDown,
        KeyCode::Char('u' | 'U') if ctrl => Key::HalfPageUp,
        KeyCode::Char('f' | 'F') if ctrl => Key::PageDown,
        KeyCode::Char('b' | 'B') if ctrl => Key::PageUp,
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Enter => Key::Enter,
        KeyCode::Esc => Key::Esc,
        KeyCode::Tab => Key::Tab,
        KeyCode::BackTab => Key::BackTab,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        _ => return None,
    };
    Some(translated)
}

fn translate_mouse(mouse: MouseEvent) -> Option<MouseInput> {
    match mouse.kind {
        MouseEventKind::ScrollDown => Some(MouseInput::ScrollDown(mouse.column, mouse.row)),
        MouseEventKind::ScrollUp => Some(MouseInput::ScrollUp(mouse.column, mouse.row)),
        MouseEventKind::Down(MouseButton::Left) => {
            Some(MouseInput::Click(mouse.column, mouse.row))
        }
        _ => None,
    }
}

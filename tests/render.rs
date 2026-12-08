//! Renders the UI against a purpose-built repository.
//!
//! These tests double as a visual check: run
//! `cargo test --test render -- --nocapture` to see the panes as the terminal
//! would draw them.

use gitview::app::{App, Options, View};
use gitview::git::log::Order;
use gitview::highlight::ColorDepth;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::Color;
use ratatui::Terminal;
use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

/// Runs git, failing loudly so a broken fixture is obvious.
fn git(repo: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Ada Lovelace")
        .env("GIT_AUTHOR_EMAIL", "ada@example.com")
        .env("GIT_COMMITTER_NAME", "Ada Lovelace")
        .env("GIT_COMMITTER_EMAIL", "ada@example.com")
        .env("GIT_AUTHOR_DATE", "2026-01-02T10:00:00+00:00")
        .env("GIT_COMMITTER_DATE", "2026-01-02T10:00:00+00:00")
        .output()
        .expect("git must be installed to run these tests");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn write(repo: &Path, name: &str, contents: &str) {
    std::fs::write(repo.join(name), contents).expect("could not write fixture file");
}

/// Builds a repository with a merge, a side branch and a tag:
///
/// ```text
///   merge feature        <- main
///   |\
///   | add login flow     <- feature
///   | parse tokens
///   bump dependencies
///   | hotfix typo        <- hotfix
///   initial commit       <- tag v0.1.0
/// ```
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("could not create a temporary directory");
    let repo = dir.path();

    git(repo, &["init", "--initial-branch=main", "--quiet"]);
    git(repo, &["config", "commit.gpgsign", "false"]);

    write(repo, "README.md", "# demo\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "initial commit", "--quiet"]);
    git(repo, &["tag", "v0.1.0"]);

    // A branch that never merges back, to force a third lane.
    git(repo, &["checkout", "-b", "hotfix", "--quiet"]);
    write(repo, "README.md", "# demo project\n");
    git(repo, &["commit", "-am", "hotfix typo in readme", "--quiet"]);

    git(repo, &["checkout", "main", "--quiet"]);
    write(repo, "deps.txt", "ratatui 0.30\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "bump dependencies", "--quiet"]);

    git(repo, &["checkout", "-b", "feature/auth", "--quiet"]);
    write(repo, "tokens.rs", "fn parse() {}\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "parse tokens", "--quiet"]);
    write(repo, "login.rs", "fn login() {}\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "add login flow", "--quiet"]);

    git(repo, &["checkout", "main", "--quiet"]);
    git(
        repo,
        &[
            "merge",
            "--no-ff",
            "feature/auth",
            "-m",
            "merge feature/auth",
            "--quiet",
        ],
    );

    dir
}

/// Draws the app and returns the screen as lines of text.
fn render(app: &mut App, width: u16, height: u16) -> Vec<String> {
    let mut terminal =
        Terminal::new(TestBackend::new(width, height)).expect("test backend must initialise");
    terminal
        .draw(|frame| gitview::ui::draw(frame, app))
        .expect("draw must succeed");

    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

fn open(repo: &Path) -> App {
    App::new(repo.to_path_buf(), options(100)).expect("repository must open")
}

/// Default options with a smaller history limit for the fixtures.
///
/// The colour depth is pinned because `Options::default()` detects it from the
/// environment: a CI runner with no `TERM` resolves to 16 colours, where
/// highlighting emits named colours only and the colour assertions below find
/// nothing. Build every test's options on top of this, not on `default()`.
fn options(limit: usize) -> Options {
    Options {
        limit,
        order: Order::Topo,
        depth: ColorDepth::TrueColor,
        ..Options::default()
    }
}

/// Renders and hands back the raw cells, for asserting on colours.
fn render_buffer(app: &mut App, width: u16, height: u16) -> Buffer {
    let mut terminal =
        Terminal::new(TestBackend::new(width, height)).expect("test backend must initialise");
    terminal
        .draw(|frame| gitview::ui::draw(frame, app))
        .expect("draw must succeed");
    terminal.backend().buffer().clone()
}

/// Distinct syntax foregrounds in the buffer.
///
/// The rest of gitview only uses named colours, so true-colour values and
/// palette indices are a reliable signal that highlighting ran.
fn syntax_colours(buffer: &Buffer) -> HashSet<String> {
    buffer
        .content()
        .iter()
        .filter(|cell| matches!(cell.fg, Color::Rgb(..) | Color::Indexed(_)))
        .map(|cell| format!("{:?}", cell.fg))
        .collect()
}

/// Counts cells whose foreground is of a given colour kind.
fn count_fg(buffer: &Buffer, kind: fn(&Color) -> bool) -> usize {
    buffer.content().iter().filter(|c| kind(&c.fg)).count()
}

#[test]
fn graph_view_shows_branches_commits_and_diff() {
    let dir = fixture();
    let mut app = open(dir.path());
    let screen = render(&mut app, 110, 34);

    println!("\n--- graph view ---");
    for line in &screen {
        println!("{line}");
    }

    let text = screen.join("\n");
    assert!(text.contains("gitview"), "title bar is drawn");
    assert!(
        text.contains("merge feature/auth"),
        "merge subject is listed"
    );
    assert!(text.contains("feature/auth"), "branch chip is listed");
    assert!(text.contains("hotfix"), "unmerged branch is listed");
    assert!(text.contains("v0.1.0"), "tag is listed");
    assert!(text.contains('\u{25c6}'), "merge marker is drawn");
    assert!(text.contains('\u{251c}'), "branch junction is drawn");
    assert!(text.contains("Files"), "files pane is drawn");
}

#[test]
fn selecting_a_commit_shows_its_files_and_patch() {
    let dir = fixture();
    let mut app = open(dir.path());

    // The merge is first; step down to "add login flow", which adds a file.
    let target = app
        .commits
        .iter()
        .position(|c| c.subject == "add login flow")
        .expect("fixture must contain the commit");
    app.select_commit(target);
    let screen = render(&mut app, 110, 34);

    println!("\n--- commit detail ---");
    for line in &screen {
        println!("{line}");
    }

    let text = screen.join("\n");
    assert!(text.contains("login.rs"), "changed file is listed");
    assert!(text.contains("added"), "status word is shown");
    assert!(text.contains("fn login"), "patch body is shown");
    assert_eq!(app.files.len(), 1, "exactly one file changed");
    assert_eq!(app.files[0].added, 1);
}

#[test]
fn merge_commits_are_diffed_against_the_first_parent() {
    let dir = fixture();
    let mut app = open(dir.path());

    let merge = app
        .commits
        .iter()
        .position(|c| c.is_merge())
        .expect("fixture must contain a merge");
    app.select_commit(merge);

    assert!(
        app.first_parent_only,
        "merge detail is relative to parent 1"
    );
    let names: Vec<&str> = app.files.iter().map(|f| f.path.as_str()).collect();
    assert!(names.contains(&"login.rs"), "merge brings in login.rs");
    assert!(names.contains(&"tokens.rs"), "merge brings in tokens.rs");
}

#[test]
fn search_jumps_to_a_matching_commit() {
    let dir = fixture();
    let mut app = open(dir.path());

    // Topological order puts the unmerged hotfix first, so search for a
    // commit that is definitely not the current selection.
    assert_eq!(app.selected, 0);
    app.search.last = "login".to_string();
    app.run_search(true);

    assert_eq!(
        app.selected_commit().map(|c| c.subject.as_str()),
        Some("add login flow")
    );
}

#[test]
fn search_wraps_around_and_reports_misses() {
    let dir = fixture();
    let mut app = open(dir.path());

    app.search.last = "parse tokens".to_string();
    app.run_search(true);
    let found = app.selected;
    // Searching again wraps all the way back to the same single match.
    app.run_search(true);
    assert_eq!(app.selected, found, "a single match is stable");

    app.search.last = "nothing matches this".to_string();
    app.run_search(true);
    assert_eq!(app.selected, found, "a miss leaves the selection alone");
}

#[test]
fn repository_without_submodules_reports_none() {
    let dir = fixture();
    let mut app = open(dir.path());
    assert!(!app.has_submodules());

    app.show_submodules();
    assert_eq!(
        app.view,
        View::Graph,
        "nothing to show, so the view stays put"
    );
    let screen = render(&mut app, 100, 24);
    let text = screen.join("\n");
    assert!(
        text.contains("no submodules"),
        "the status bar explains why nothing happened"
    );
}

#[test]
fn empty_repository_renders_an_empty_state() {
    let dir = tempfile::tempdir().expect("could not create a temporary directory");
    git(dir.path(), &["init", "--initial-branch=main", "--quiet"]);

    let mut app = App::new(dir.path().to_path_buf(), options(100))
        .expect("an empty repository must still open");
    assert!(app.commits.is_empty());
    assert!(app.selected_commit().is_none());

    let screen = render(&mut app, 90, 20);
    let text = screen.join("\n");
    assert!(text.contains("no commits yet"), "empty state is explained");
    assert!(text.contains("gitview"), "chrome is still drawn");
}

#[test]
fn tiny_and_odd_terminal_sizes_do_not_panic() {
    let dir = fixture();
    let mut app = open(dir.path());

    // Panes get clamped to nothing at these sizes; the draw code must cope
    // rather than index past the end of a line.
    for (width, height) in [(1, 1), (4, 3), (20, 8), (39, 10), (200, 60)] {
        let screen = render(&mut app, width, height);
        assert_eq!(screen.len(), height as usize);
    }

    // The help overlay is centred, which is the most size-sensitive part.
    app.show_help = true;
    for (width, height) in [(2, 2), (30, 6), (120, 40)] {
        let screen = render(&mut app, width, height);
        assert_eq!(screen.len(), height as usize);
    }
}

/// Builds a repository with one real submodule at `lib/child`.
///
/// Returns the temporary directory; the superproject is `<dir>/super`.
fn fixture_with_submodule() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("could not create a temporary directory");
    let child = dir.path().join("child");
    let parent = dir.path().join("super");
    std::fs::create_dir_all(&child).expect("could not create the child directory");
    std::fs::create_dir_all(&parent).expect("could not create the parent directory");

    git(&child, &["init", "--initial-branch=main", "--quiet"]);
    write(&child, "lib.rs", "pub fn helper() {}\n");
    git(&child, &["add", "."]);
    git(&child, &["commit", "-m", "add the helper", "--quiet"]);

    git(&parent, &["init", "--initial-branch=main", "--quiet"]);
    write(&parent, "main.rs", "fn main() {}\n");
    git(&parent, &["add", "."]);
    git(&parent, &["commit", "-m", "initial commit", "--quiet"]);
    // Submodules from a local path need explicit opt-in since git 2.38.
    git(
        &parent,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "--quiet",
            child.to_str().expect("path must be valid UTF-8"),
            "lib/child",
        ],
    );
    git(
        &parent,
        &["commit", "-m", "add lib/child submodule", "--quiet"],
    );

    dir
}

#[test]
fn entering_a_submodule_follows_it_and_shows_the_path() {
    let dir = fixture_with_submodule();
    let mut app = App::new(dir.path().join("super"), options(100)).expect("superproject must open");

    assert_eq!(app.trail(), vec!["super"]);
    assert!(!app.is_nested());

    app.show_submodules();
    assert_eq!(app.submodules.len(), 1);
    assert_eq!(app.submodules[0].path, "lib/child");

    app.enter_submodule();

    assert_eq!(app.trail(), vec!["super", "lib/child"]);
    assert!(app.is_nested());
    assert_eq!(
        app.view,
        View::Graph,
        "entering lands on the submodule graph"
    );
    let subjects: Vec<&str> = app.commits.iter().map(|c| c.subject.as_str()).collect();
    assert_eq!(
        subjects,
        vec!["add the helper"],
        "now showing child history"
    );

    let screen = render(&mut app, 110, 30);
    println!("\n--- inside the submodule ---");
    for line in &screen {
        println!("{line}");
    }
    assert!(
        screen[0].contains("super \u{203a} lib/child"),
        "breadcrumb is in the title bar, got: {}",
        screen[0]
    );
    assert!(
        screen.join("\n").contains("lib.rs"),
        "the submodule's own files are listed"
    );

    // Entering must not leave a message sitting on the status bar: the
    // breadcrumb says where we are, so the key hints are what belongs there.
    let status_bar = screen.last().expect("there is a status bar");
    assert!(
        status_bar.contains("Backspace leave submodule"),
        "the status bar offers the way back, got: {status_bar}"
    );
    assert!(
        !app.status.is_visible(),
        "no leftover message, got: {}",
        app.status.text
    );
}

#[test]
fn leaving_a_submodule_restores_where_you_were() {
    let dir = fixture_with_submodule();
    let mut app = App::new(dir.path().join("super"), options(100)).expect("superproject must open");

    app.show_submodules();
    app.enter_submodule();
    app.go_back();

    assert_eq!(app.trail(), vec!["super"]);
    assert!(!app.is_nested());
    assert_eq!(
        app.view,
        View::Submodules,
        "you land back on the overview you came from"
    );
    let subjects: Vec<&str> = app.commits.iter().map(|c| c.subject.as_str()).collect();
    assert!(
        subjects.contains(&"add lib/child submodule"),
        "superproject history is back, got {subjects:?}"
    );

    // Stepping back from the top level is a no-op, not a crash.
    app.go_back();
    assert_eq!(app.trail(), vec!["super"]);
}

#[test]
fn uninitialised_submodules_cannot_be_entered() {
    let dir = fixture_with_submodule();
    // A plain clone leaves the submodule unpopulated.
    git(dir.path(), &["clone", "--quiet", "super", "clone"]);

    let mut app = App::new(dir.path().join("clone"), options(100)).expect("clone must open");
    app.show_submodules();
    assert_eq!(app.submodules.len(), 1);

    app.enter_submodule();

    assert_eq!(app.trail(), vec!["clone"], "navigation did not happen");
    assert!(
        app.status.text.contains("not initialised"),
        "the reason is explained, got: {}",
        app.status.text
    );
}

/// A repository whose newest commit edits a Rust file and indents with a tab.
fn fixture_with_source() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("could not create a temporary directory");
    let repo = dir.path();

    git(repo, &["init", "--initial-branch=main", "--quiet"]);
    write(repo, "code.rs", "fn main() {\n}\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "add code", "--quiet"]);

    write(
        repo,
        "code.rs",
        "fn main() {\n\tlet answer = 42; // the meaning\n}\n",
    );
    git(repo, &["commit", "-am", "compute the answer", "--quiet"]);

    dir
}

#[test]
fn diffs_are_syntax_highlighted() {
    let dir = fixture_with_source();
    let mut app = App::new(dir.path().to_path_buf(), options(100)).expect("repo must open");
    assert!(app.highlighter.enabled());

    let buffer = render_buffer(&mut app, 110, 30);
    let colours = syntax_colours(&buffer);
    assert!(
        colours.len() >= 3,
        "keyword, number and comment should differ, got {} colours",
        colours.len()
    );
}

#[test]
fn highlighting_can_be_turned_off_and_back_on() {
    let dir = fixture_with_source();
    let mut app = App::new(
        dir.path().to_path_buf(),
        Options {
            highlight: false,
            ..options(100)
        },
    )
    .expect("repo must open");

    assert!(!app.highlighter.enabled());
    let plain = render_buffer(&mut app, 110, 30);
    assert!(
        syntax_colours(&plain).is_empty(),
        "nothing else in gitview uses true colour"
    );
    // The diff is still readable, just in one colour per line.
    let text: String = (0..30)
        .map(|y| {
            (0..110)
                .map(|x| plain[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect();
    assert!(text.contains("let answer = 42"), "the patch is still shown");

    app.highlighter.toggle();
    assert!(!syntax_colours(&render_buffer(&mut app, 110, 30)).is_empty());
}

#[test]
fn tabs_are_expanded_so_indented_code_stays_aligned() {
    let dir = fixture_with_source();

    for (tab_width, expected) in [(4usize, "+   let answer"), (8, "+       let answer")] {
        let mut app = App::new(
            dir.path().to_path_buf(),
            Options {
                tab_width,
                ..options(100)
            },
        )
        .expect("repo must open");

        let buffer = render_buffer(&mut app, 110, 30);
        assert!(
            buffer.content().iter().all(|cell| cell.symbol() != "\t"),
            "a literal tab would shift everything after it out of the pane"
        );

        let rows: Vec<String> = (0..30)
            .map(|y| {
                (0..110)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect();
        assert!(
            rows.iter().any(|row| row.contains(expected)),
            "tab-width {tab_width} should render {expected:?}"
        );
    }
}

#[test]
fn colour_depth_decides_what_the_terminal_is_sent() {
    // Apple Terminal reports TERM=xterm-256color but cannot render 24-bit
    // colour, and misreads the sequence as separate SGR parameters — so the
    // depth must actually change what is emitted, not just be recorded.
    let dir = fixture_with_source();
    let is_rgb = |c: &Color| matches!(c, Color::Rgb(..));
    let is_indexed = |c: &Color| matches!(c, Color::Indexed(_));

    let mut app = App::new(
        dir.path().to_path_buf(),
        Options {
            depth: ColorDepth::TrueColor,
            ..options(100)
        },
    )
    .expect("repo must open");
    let buffer = render_buffer(&mut app, 110, 30);
    assert!(count_fg(&buffer, is_rgb) > 0, "24-bit emits true colour");
    assert_eq!(count_fg(&buffer, is_indexed), 0);

    let mut app = App::new(
        dir.path().to_path_buf(),
        Options {
            depth: ColorDepth::Ansi256,
            ..options(100)
        },
    )
    .expect("repo must open");
    let buffer = render_buffer(&mut app, 110, 30);
    assert_eq!(
        count_fg(&buffer, is_rgb),
        0,
        "a 256-colour terminal must never be sent true colour"
    );
    assert!(count_fg(&buffer, is_indexed) > 0, "palette indices instead");

    let mut app = App::new(
        dir.path().to_path_buf(),
        Options {
            depth: ColorDepth::Ansi16,
            ..options(100)
        },
    )
    .expect("repo must open");
    let buffer = render_buffer(&mut app, 110, 30);
    assert_eq!(count_fg(&buffer, is_rgb), 0, "no true colour with 16");
    assert_eq!(
        count_fg(&buffer, is_indexed),
        0,
        "no palette indices with 16"
    );
    // And no tinted background either, since none is readable at that depth.
    assert_eq!(
        buffer
            .content()
            .iter()
            .filter(|c| matches!(c.bg, Color::Rgb(..) | Color::Indexed(_)))
            .count(),
        0,
        "16-colour terminals get a coloured marker, not a tint"
    );
}

/// Renders one of your own repositories, for eyeballing the real thing:
///
/// ```sh
/// GITVIEW_TEST_REPO=~/Projects/some-repo \
///   cargo test --test render real_repository -- --ignored --nocapture
/// ```
#[test]
#[ignore = "needs GITVIEW_TEST_REPO"]
fn real_repository() {
    let Ok(path) = std::env::var("GITVIEW_TEST_REPO") else {
        panic!("set GITVIEW_TEST_REPO to a repository path");
    };
    let repo = gitview::git::discover(Path::new(&path)).expect("must be a git repository");

    // Size is overridable so the output can be captured at README width.
    let cols: u16 = std::env::var("GITVIEW_TEST_COLS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(130);
    let rows: u16 = std::env::var("GITVIEW_TEST_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(40);

    let started = std::time::Instant::now();
    let mut app = App::new(repo, options(400)).expect("repository must open");
    let startup = started.elapsed();
    println!(
        "\nstartup: {:?} for {} commits, {} submodules",
        startup,
        app.commits.len(),
        app.submodules.len()
    );

    println!("\n--- graph: {path} ---");
    for line in render(&mut app, cols, rows) {
        println!("{line}");
    }

    // Land on a commit that actually touches source code, which is where
    // highlighting and tab expansion matter.
    if let Some(index) = app.commits.iter().position(|c| {
        c.parents.len() == 1
            && gitview::git::diff::load_files(&app.repo, c)
                .map(|f| {
                    f.files.iter().any(|file| {
                        matches!(
                            std::path::Path::new(&file.path)
                                .extension()
                                .and_then(|e| e.to_str()),
                            Some("c" | "cpp" | "h" | "hpp" | "rs")
                        )
                    })
                })
                .unwrap_or(false)
    }) {
        app.select_commit(index);
        app.pane = gitview::app::Pane::Diff;

        // Select the source file itself, not whatever happens to be first.
        if let Some(file) = app.files.iter().position(|f| {
            matches!(
                std::path::Path::new(&f.path)
                    .extension()
                    .and_then(|e| e.to_str()),
                Some("c" | "cpp" | "h" | "hpp" | "rs")
            )
        }) {
            app.file_selected = file;
            app.refresh_patch();
            // Scroll past the diff header into the actual code.
            app.patch_scroll = 5;
        }

        let buffer = render_buffer(&mut app, cols, rows);
        println!(
            "\n--- source diff ({} syntax colours in use) ---",
            syntax_colours(&buffer).len()
        );
        for y in 0..rows {
            let row: String = (0..cols)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect();
            println!("{}", row.trim_end());
        }

        let runs = 100;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            let _ = render_buffer(&mut app, cols, rows);
        }
        println!(
            "\nfull-screen redraw, highlighting on: {:?}",
            started.elapsed() / runs
        );

        app.highlighter.toggle();
        let started = std::time::Instant::now();
        for _ in 0..runs {
            let _ = render_buffer(&mut app, cols, rows);
        }
        println!(
            "full-screen redraw, highlighting off: {:?}",
            started.elapsed() / runs
        );
        app.highlighter.toggle();
    }

    if app.has_submodules() {
        let started = std::time::Instant::now();
        app.show_submodules();
        println!("submodule details: {:?}", started.elapsed());
        println!("\n--- submodules: {path} ---");
        for line in render(&mut app, cols, rows.min(24)) {
            println!("{line}");
        }
        // And step into the first submodule, which is the interesting part.
        app.enter_submodule();
        println!("\n--- entered: {} ---", app.trail().join(" > "));
        for line in render(&mut app, cols, rows.min(18)) {
            println!("{line}");
        }
    } else {
        println!("\n(no submodules in {path})");
    }
}

#[test]
fn local_changes_keep_staged_unstaged_and_untracked_separate() {
    use gitview::app::Key;
    use gitview::git::changes::Layer;

    let dir = fixture();
    let repo = dir.path();
    let mut app = open(repo);
    let (tx, _rx) = std::sync::mpsc::channel();

    app.handle_key(Key::Char('w'), &tx);
    assert!(render(&mut app, 110, 28)
        .join("\n")
        .contains("working tree is clean"));

    write(repo, ".git/info/exclude", "ignored.txt\n");
    write(repo, "ignored.txt", "should not show\n");
    write(repo, "README.md", "index version\n");
    git(repo, &["add", "README.md"]);
    write(repo, "README.md", "worktree version\n");
    write(repo, "new file.txt", "untracked version\n");
    let index = std::fs::read(repo.join(".git/index")).unwrap();

    app.handle_key(Key::Char('r'), &tx);
    assert_eq!(app.view, View::Changes);
    assert_eq!(
        app.change_layers,
        [Layer::Staged, Layer::Unstaged, Layer::Untracked]
    );
    assert_eq!(app.files[0].path, "README.md");
    assert_eq!(app.files[1].path, "README.md");
    let screen = render(&mut app, 110, 28).join("\n");
    for expected in [
        "Working tree (uncommitted)",
        "[staged]",
        "[unstaged]",
        "[untracked]",
        "+index version",
    ] {
        assert!(screen.contains(expected), "missing {expected}:\n{screen}");
    }
    assert!(!screen.contains("ignored.txt"));

    app.handle_key(Key::Tab, &tx);
    app.handle_key(Key::Down, &tx);
    assert!(app
        .patch
        .iter()
        .any(|line| line.text == "+worktree version"));
    assert!(app.patch.iter().any(|line| line.text == "-index version"));
    app.handle_key(Key::Down, &tx);
    assert!(app
        .patch
        .iter()
        .any(|line| line.text == "+untracked version"));
    assert_eq!(std::fs::read(repo.join(".git/index")).unwrap(), index);

    app.handle_key(Key::Esc, &tx);
    assert_eq!(app.view, View::Graph);
    assert!(app.change_layers.is_empty());
}

#[test]
fn local_changes_browse_stashes_without_applying_them() {
    use gitview::app::Key;
    use gitview::git::changes::Layer;

    let dir = fixture();
    let repo = dir.path();
    write(repo, "README.md", "older tracked snapshot\n");
    git(repo, &["stash", "push", "-m", "older snapshot"]);
    write(repo, "README.md", "newer tracked snapshot\n");
    write(repo, "saved note.txt", "newer untracked snapshot\n");
    git(repo, &["stash", "push", "-u", "-m", "newer snapshot"]);
    let stash_before = gitview::git::stdout(repo, &["stash", "list"]).unwrap();

    let mut app = open(repo);
    let (tx, _rx) = std::sync::mpsc::channel();
    app.handle_key(Key::Char('w'), &tx);
    assert_eq!(app.stashes[0].reference, "stash@{0}");
    assert!(app.stashes[0].message.ends_with("newer snapshot"));
    assert!(app.stashes[1].message.ends_with("older snapshot"));
    app.handle_key(Key::Down, &tx);

    let screen = render(&mut app, 110, 28).join("\n");
    assert!(screen.contains("stash@{0}"));
    assert!(screen.contains("+newer tracked snapshot"), "{screen}");
    assert_eq!(app.change_layers, [Layer::Stash, Layer::StashedUntracked]);

    app.handle_key(Key::Tab, &tx);
    app.handle_key(Key::Down, &tx);
    assert!(app
        .patch
        .iter()
        .any(|line| line.text == "+newer untracked snapshot"));
    assert!(!repo.join("saved note.txt").exists());
    assert_eq!(
        gitview::git::stdout(repo, &["stash", "list"]).unwrap(),
        stash_before
    );
    assert!(gitview::git::stdout(repo, &["status", "--porcelain"])
        .unwrap()
        .is_empty());
}

#[test]
fn working_tree_can_show_staged_files_before_the_first_commit() {
    use gitview::app::Key;
    use gitview::git::changes::Layer;

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    git(repo, &["init", "--quiet"]);
    write(repo, "first.txt", "not committed yet\n");
    git(repo, &["add", "first.txt"]);

    let mut app = open(repo);
    let (tx, _rx) = std::sync::mpsc::channel();
    app.handle_key(Key::Char('w'), &tx);
    assert_eq!(app.change_layers, [Layer::Staged]);
    assert!(app
        .patch
        .iter()
        .any(|line| line.text == "+not committed yet"));
}

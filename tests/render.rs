//! Renders the UI against a purpose-built repository.
//!
//! These tests double as a visual check: run
//! `cargo test --test render -- --nocapture` to see the panes as the terminal
//! would draw them.

use gitview::app::{App, View};
use gitview::git::log::Order;
use ratatui::backend::TestBackend;
use ratatui::Terminal;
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
        &["merge", "--no-ff", "feature/auth", "-m", "merge feature/auth", "--quiet"],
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
    App::new(repo.to_path_buf(), 100, Order::Topo).expect("repository must open")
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
    assert!(text.contains("merge feature/auth"), "merge subject is listed");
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

    assert!(app.first_parent_only, "merge detail is relative to parent 1");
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
    assert_eq!(app.view, View::Graph, "nothing to show, so the view stays put");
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

    let mut app = App::new(dir.path().to_path_buf(), 100, Order::Topo)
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

/// Renders one of your own repositories, for eyeballing the real thing:
///
/// ```sh
/// GITVIEW_TEST_REPO=~/Projects/webshop-engine \
///   cargo test --test render real_repository -- --ignored --nocapture
/// ```
#[test]
#[ignore = "needs GITVIEW_TEST_REPO"]
fn real_repository() {
    let Ok(path) = std::env::var("GITVIEW_TEST_REPO") else {
        panic!("set GITVIEW_TEST_REPO to a repository path");
    };
    let repo = gitview::git::discover(Path::new(&path)).expect("must be a git repository");

    let started = std::time::Instant::now();
    let mut app = App::new(repo, 400, Order::Topo).expect("repository must open");
    let startup = started.elapsed();
    println!(
        "\nstartup: {:?} for {} commits, {} submodules",
        startup,
        app.commits.len(),
        app.submodules.len()
    );

    println!("\n--- graph: {path} ---");
    for line in render(&mut app, 130, 40) {
        println!("{line}");
    }

    if app.has_submodules() {
        let started = std::time::Instant::now();
        app.show_submodules();
        println!("submodule details: {:?}", started.elapsed());
        println!("\n--- submodules: {path} ---");
        for line in render(&mut app, 130, 24) {
            println!("{line}");
        }
    } else {
        println!("\n(no submodules in {path})");
    }
}

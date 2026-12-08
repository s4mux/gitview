//! Application state and input handling.

use anyhow::Result;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use crate::git::{
    self,
    changes::{self, Layer, Stash},
    diff::{DiffLine, FileChange},
    log::{self, Commit, Order},
    submodule::{State, Submodule},
};
use crate::graph::{self, Graph};
use crate::highlight::{self, ColorDepth, Highlighter};
use ratatui::layout::Rect;

/// Everything the command line can configure.
pub struct Options {
    pub limit: usize,
    pub order: Order,
    pub highlight: bool,
    pub theme: String,
    pub tab_width: usize,
    pub depth: ColorDepth,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            limit: 2000,
            order: Order::Topo,
            highlight: true,
            theme: highlight::DEFAULT_THEME.to_string(),
            tab_width: 4,
            depth: ColorDepth::detect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Commits,
    Files,
    Diff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Graph,
    Changes,
    Submodules,
}

/// Messages from background work.
pub enum Message {
    FetchFinished(Result<String, String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Info,
    Error,
}

/// How long a message holds the status bar before the key hints return.
const INFO_LIFETIME: Duration = Duration::from_secs(4);
/// Errors linger longer — they are easy to miss and worth reading twice.
const ERROR_LIFETIME: Duration = Duration::from_secs(8);

pub struct Status {
    pub text: String,
    pub kind: StatusKind,
    shown_at: Instant,
}

impl Status {
    fn info(text: impl Into<String>) -> Self {
        Status {
            text: text.into(),
            kind: StatusKind::Info,
            shown_at: Instant::now(),
        }
    }

    fn error(text: impl Into<String>) -> Self {
        Status {
            text: text.into(),
            kind: StatusKind::Error,
            shown_at: Instant::now(),
        }
    }

    /// Whether this message should still be shown instead of the key hints.
    pub fn is_visible(&self) -> bool {
        !self.text.is_empty() && lives_on(self.kind, self.shown_at.elapsed())
    }
}

/// Split out from [`Status::is_visible`] so the policy is testable without
/// having to wait for the clock.
fn lives_on(kind: StatusKind, age: Duration) -> bool {
    age < match kind {
        StatusKind::Info => INFO_LIFETIME,
        StatusKind::Error => ERROR_LIFETIME,
    }
}

#[derive(Default)]
pub struct Search {
    /// `true` while the query is being typed.
    pub typing: bool,
    pub query: String,
    /// Last submitted query, reused by `n` and `N`.
    pub last: String,
}

/// A repository the user navigated out of.
///
/// The whole context is kept, not just the path, so stepping back out of a
/// submodule is instant and lands on the commit you came from.
struct Frame {
    repo: PathBuf,
    label: String,
    head: String,
    dirty: usize,
    commits: Vec<Commit>,
    graph: Graph,
    selected: usize,
    top_row: usize,
    view: View,
    pane: Pane,
    submodules: Vec<Submodule>,
    submodules_enriched: bool,
    submodule_selected: usize,
    submodules_top: usize,
}

/// Inner rectangles of the panes, refreshed on every draw so mouse clicks can
/// be routed without guessing the layout.
#[derive(Default, Clone, Copy)]
pub struct Areas {
    pub commits: Rect,
    pub files: Rect,
    pub diff: Rect,
    pub submodules: Rect,
}

pub struct App {
    pub repo: PathBuf,
    /// Display name of the repository currently open.
    pub repo_name: String,
    /// Repositories navigated out of, outermost first.
    stack: Vec<Frame>,
    pub head: String,
    pub dirty: usize,
    pub order: Order,
    pub limit: usize,
    pub highlighter: Highlighter,
    pub tab_width: usize,

    pub commits: Vec<Commit>,
    pub graph: Graph,
    /// Index into `commits`.
    pub selected: usize,
    /// First visible graph row.
    pub top_row: usize,

    pub files: Vec<FileChange>,
    pub first_parent_only: bool,
    pub change_layers: Vec<Layer>,
    pub stashes: Vec<Stash>,
    /// Zero selects the working tree; subsequent rows select stashes.
    pub change_selected: usize,
    pub changes_top: usize,
    pub changes_error: bool,
    pub file_selected: usize,
    pub files_top: usize,

    pub patch: Vec<DiffLine>,
    pub patch_scroll: usize,
    pub patch_hscroll: usize,

    pub submodules: Vec<Submodule>,
    /// Whether the per-submodule details have been read yet.
    submodules_enriched: bool,
    pub submodule_selected: usize,
    pub submodules_top: usize,

    pub pane: Pane,
    pub view: View,
    pub show_help: bool,
    pub status: Status,
    pub search: Search,
    pub fetching: bool,
    pub quit: bool,
    pub now: i64,

    /// Viewport heights from the last draw, used for paging.
    pub commit_rows_visible: usize,
    pub files_rows_visible: usize,
    pub patch_rows_visible: usize,
    pub submodule_rows_visible: usize,
    pub areas: Areas,

    files_cache: HashMap<String, (Vec<FileChange>, bool)>,
}

impl App {
    pub fn new(repo: PathBuf, options: Options) -> Result<Self> {
        let Options {
            limit,
            order,
            highlight,
            theme,
            tab_width,
            depth,
        } = options;
        let highlighter = Highlighter::new(&theme, highlight, depth)?;
        let commits = log::load(&repo, limit, order)?;
        let graph = graph::build(&commits);
        let repo_name = repo
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| repo.display().to_string());

        let mut app = App {
            head: git::head_label(&repo),
            dirty: git::dirty_count(&repo),
            submodules: git::submodule::list(&repo),
            repo,
            repo_name,
            stack: Vec::new(),
            order,
            limit,
            highlighter,
            tab_width,
            commits,
            graph,
            selected: 0,
            top_row: 0,
            files: Vec::new(),
            first_parent_only: false,
            change_layers: Vec::new(),
            stashes: Vec::new(),
            change_selected: 0,
            changes_top: 0,
            changes_error: false,
            file_selected: 0,
            files_top: 0,
            patch: Vec::new(),
            patch_scroll: 0,
            patch_hscroll: 0,
            submodules_enriched: false,
            submodule_selected: 0,
            submodules_top: 0,
            pane: Pane::Commits,
            view: View::Graph,
            show_help: false,
            status: Status::info(String::new()),
            search: Search::default(),
            fetching: false,
            quit: false,
            now: log::now(),
            commit_rows_visible: 0,
            files_rows_visible: 0,
            patch_rows_visible: 0,
            submodule_rows_visible: 0,
            areas: Areas::default(),
            files_cache: HashMap::new(),
        };
        app.refresh_detail();
        Ok(app)
    }

    /// Breadcrumb from the repository gitview was started on to the one open
    /// now, e.g. `["webshop", "lib/ui-kit"]`.
    pub fn trail(&self) -> Vec<&str> {
        let mut parts: Vec<&str> = self.stack.iter().map(|f| f.label.as_str()).collect();
        parts.push(&self.repo_name);
        parts
    }

    pub fn is_nested(&self) -> bool {
        !self.stack.is_empty()
    }

    /// Opens the selected submodule as if it were the repository.
    pub fn enter_submodule(&mut self) {
        let Some(submodule) = self.submodules.get(self.submodule_selected) else {
            return;
        };
        if submodule.state == State::Uninitialized {
            self.status = Status::error(format!(
                "{} is not initialised — run `git submodule update --init`",
                submodule.path
            ));
            return;
        }

        let label = submodule.path.clone();
        let path = self.repo.join(&label);
        let repo = match git::discover(&path) {
            Ok(repo) => repo,
            Err(err) => {
                self.status = Status::error(format!("cannot open {label}: {err}"));
                return;
            }
        };

        let frame = self.snapshot();
        self.stack.push(frame);
        self.repo = repo;
        self.repo_name = label.clone();
        // No status message: the breadcrumb in the title bar already says
        // where we landed, and the key hints are more useful here.
        self.load_repo();
    }

    /// Returns to the repository the current one was entered from.
    pub fn go_back(&mut self) {
        let Some(frame) = self.stack.pop() else {
            self.status = Status::info("already at the top-level repository");
            return;
        };
        self.repo = frame.repo;
        self.repo_name = frame.label;
        self.head = frame.head;
        self.dirty = frame.dirty;
        self.commits = frame.commits;
        self.graph = frame.graph;
        self.selected = frame.selected;
        self.top_row = frame.top_row;
        self.view = frame.view;
        self.pane = frame.pane;
        self.submodules = frame.submodules;
        self.submodules_enriched = frame.submodules_enriched;
        self.submodule_selected = frame.submodule_selected;
        self.submodules_top = frame.submodules_top;
        self.files_cache.clear();
        self.refresh_detail();
    }

    /// Moves the current context out of `self`, ready to be restored later.
    fn snapshot(&mut self) -> Frame {
        Frame {
            repo: self.repo.clone(),
            label: self.repo_name.clone(),
            head: std::mem::take(&mut self.head),
            dirty: self.dirty,
            commits: std::mem::take(&mut self.commits),
            graph: std::mem::replace(&mut self.graph, graph::build(&[])),
            selected: self.selected,
            top_row: self.top_row,
            view: self.view,
            pane: self.pane,
            submodules: std::mem::take(&mut self.submodules),
            submodules_enriched: self.submodules_enriched,
            submodule_selected: self.submodule_selected,
            submodules_top: self.submodules_top,
        }
    }

    /// Reads everything for `self.repo` and resets the view onto its graph.
    fn load_repo(&mut self) {
        match log::load(&self.repo, self.limit, self.order) {
            Ok(commits) => self.commits = commits,
            Err(err) => {
                self.status = Status::error(err.to_string());
                self.commits = Vec::new();
            }
        }
        self.graph = graph::build(&self.commits);
        self.head = git::head_label(&self.repo);
        self.dirty = git::dirty_count(&self.repo);
        self.submodules = git::submodule::list(&self.repo);
        self.submodules_enriched = false;
        self.submodule_selected = 0;
        self.submodules_top = 0;
        self.selected = 0;
        self.top_row = 0;
        self.view = View::Graph;
        self.pane = Pane::Commits;
        self.files_cache.clear();
        self.now = log::now();
        self.refresh_detail();
    }

    /// Opens the submodule overview, reading the details on first use.
    pub fn show_submodules(&mut self) {
        if !self.has_submodules() {
            self.status = Status::info("this repository has no submodules");
            return;
        }
        if !self.submodules_enriched {
            git::submodule::enrich(&self.repo, &mut self.submodules);
            self.submodules_enriched = true;
        }
        self.view = View::Submodules;
    }

    fn show_graph(&mut self) {
        self.view = View::Graph;
        self.pane = Pane::Commits;
        self.refresh_detail();
    }

    fn show_changes(&mut self) {
        self.view = View::Changes;
        self.pane = Pane::Commits;
        self.change_selected = 0;
        self.changes_top = 0;
        self.reload_changes();
    }

    fn reload_changes(&mut self) {
        let selection = self.selected_stash().map(|stash| stash.id.clone());
        self.dirty = git::dirty_count(&self.repo);
        self.stashes.clear();
        match changes::list_stashes(&self.repo) {
            Ok(stashes) => self.stashes = stashes,
            Err(err) => self.status = Status::error(format!("could not read stashes: {err}")),
        }
        self.change_selected = selection
            .and_then(|id| self.stashes.iter().position(|stash| stash.id == id))
            .map_or(0, |index| index + 1);
        self.ensure_change_visible();
        self.refresh_detail();
    }

    fn selected_stash(&self) -> Option<&Stash> {
        self.change_selected
            .checked_sub(1)
            .and_then(|i| self.stashes.get(i))
    }

    fn select_change(&mut self, index: usize) {
        if index <= self.stashes.len() && index != self.change_selected {
            self.change_selected = index;
            self.ensure_change_visible();
            self.refresh_detail();
        }
    }

    pub fn ensure_change_visible(&mut self) {
        let height = self.commit_rows_visible.max(1);
        let max_top = (self.stashes.len() + 1).saturating_sub(height);
        self.changes_top = self.changes_top.min(max_top).min(self.change_selected);
        if self.change_selected >= self.changes_top + height {
            self.changes_top = self.change_selected + 1 - height;
        }
    }

    fn move_change(&mut self, delta: isize) {
        let next = self
            .change_selected
            .saturating_add_signed(delta)
            .min(self.stashes.len());
        self.select_change(next);
    }

    pub fn selected_commit(&self) -> Option<&Commit> {
        self.commits.get(self.selected)
    }

    pub fn has_submodules(&self) -> bool {
        !self.submodules.is_empty()
    }

    /// Re-reads the commit list, keeping the selected commit if it survives.
    pub fn reload(&mut self) {
        let previous = self.selected_commit().map(|c| c.id.clone());
        match log::load(&self.repo, self.limit, self.order) {
            Ok(commits) => {
                self.commits = commits;
                self.graph = graph::build(&self.commits);
                self.files_cache.clear();
                self.selected = previous
                    .and_then(|id| self.commits.iter().position(|c| c.id == id))
                    .unwrap_or(0);
                self.head = git::head_label(&self.repo);
                self.dirty = git::dirty_count(&self.repo);
                self.submodules = git::submodule::list(&self.repo);
                self.submodules_enriched = false;
                self.clamp_submodule_selection();
                self.now = log::now();
                self.ensure_commit_visible();
                if self.view == View::Changes {
                    self.reload_changes();
                } else {
                    self.refresh_detail();
                }
            }
            Err(err) => self.status = Status::error(err.to_string()),
        }
    }

    /// Loads the file list and patch for the selected source.
    pub fn refresh_detail(&mut self) {
        self.files.clear();
        self.first_parent_only = false;
        self.change_layers.clear();
        self.changes_error = false;
        self.file_selected = 0;
        self.files_top = 0;
        self.patch.clear();
        self.patch_scroll = 0;
        self.patch_hscroll = 0;

        if self.view == View::Changes {
            let result = match self.selected_stash() {
                Some(stash) => changes::stash_files(&self.repo, stash),
                None => changes::working_tree(&self.repo),
            };
            match result {
                Ok((files, layers)) => {
                    self.files = files;
                    self.change_layers = layers;
                    self.refresh_patch();
                }
                Err(err) => {
                    self.changes_error = true;
                    self.status = Status::error(format!("could not read changes: {err}"));
                }
            }
            return;
        }

        let Some(commit) = self.commits.get(self.selected).cloned() else {
            return;
        };
        if let Some((files, first_parent_only)) = self.files_cache.get(&commit.id) {
            self.files = files.clone();
            self.first_parent_only = *first_parent_only;
        } else {
            match git::diff::load_files(&self.repo, &commit) {
                Ok(loaded) => {
                    // Keep the cache from growing without bound during long
                    // scrolling sessions.
                    if self.files_cache.len() > 256 {
                        self.files_cache.clear();
                    }
                    self.files_cache.insert(
                        commit.id.clone(),
                        (loaded.files.clone(), loaded.first_parent_only),
                    );
                    self.files = loaded.files;
                    self.first_parent_only = loaded.first_parent_only;
                }
                Err(err) => {
                    self.status = Status::error(format!("could not read changes: {err}"));
                    return;
                }
            }
        }
        self.refresh_patch();
    }

    pub fn refresh_patch(&mut self) {
        self.patch.clear();
        self.patch_scroll = 0;
        self.patch_hscroll = 0;
        let Some(file) = self.files.get(self.file_selected) else {
            return;
        };
        let result = if self.view == View::Changes {
            let Some(&layer) = self.change_layers.get(self.file_selected) else {
                return;
            };
            changes::patch(&self.repo, file, layer, self.selected_stash())
        } else {
            let Some(commit) = self.commits.get(self.selected) else {
                return;
            };
            git::diff::load_patch(&self.repo, commit, &file.path)
        };
        match result {
            Ok(patch) => self.patch = patch,
            Err(err) => self.status = Status::error(format!("could not read diff: {err}")),
        }
    }

    // --- commit list navigation ------------------------------------------

    pub fn select_commit(&mut self, index: usize) {
        if self.commits.is_empty() {
            return;
        }
        let index = index.min(self.commits.len() - 1);
        if index == self.selected && !self.files.is_empty() {
            return;
        }
        self.selected = index;
        self.ensure_commit_visible();
        self.refresh_detail();
    }

    fn move_commit(&mut self, delta: isize) {
        if self.commits.is_empty() {
            return;
        }
        let last = self.commits.len() as isize - 1;
        let next = (self.selected as isize + delta).clamp(0, last) as usize;
        if next != self.selected {
            self.selected = next;
            self.ensure_commit_visible();
            self.refresh_detail();
        }
    }

    /// Scrolls so the selected commit's row sits inside the viewport.
    pub fn ensure_commit_visible(&mut self) {
        let height = self.commit_rows_visible.max(1);
        let Some(&row) = self.graph.row_of_commit.get(self.selected) else {
            return;
        };
        if row < self.top_row {
            self.top_row = row;
        } else if row >= self.top_row + height {
            self.top_row = row + 1 - height;
        }
        let max_top = self.graph.rows.len().saturating_sub(height);
        self.top_row = self.top_row.min(max_top);
    }

    /// Selects the commit drawn at a viewport row, used for mouse clicks.
    fn select_commit_at_row(&mut self, viewport_row: usize) {
        let row = self.top_row + viewport_row;
        if row >= self.graph.rows.len() {
            return;
        }
        // Link rows belong to the commit above them.
        let index = (0..=row)
            .rev()
            .find_map(|r| self.graph.rows[r].commit_index());
        if let Some(index) = index {
            self.select_commit(index);
        }
    }

    // --- file list and patch ---------------------------------------------

    fn move_file(&mut self, delta: isize) {
        if self.files.is_empty() {
            return;
        }
        let last = self.files.len() as isize - 1;
        let next = (self.file_selected as isize + delta).clamp(0, last) as usize;
        if next != self.file_selected {
            self.file_selected = next;
            self.ensure_file_visible();
            self.refresh_patch();
        }
    }

    fn ensure_file_visible(&mut self) {
        let height = self.files_rows_visible.max(1);
        if self.file_selected < self.files_top {
            self.files_top = self.file_selected;
        } else if self.file_selected >= self.files_top + height {
            self.files_top = self.file_selected + 1 - height;
        }
    }

    fn scroll_patch(&mut self, delta: isize) {
        let height = self.patch_rows_visible.max(1);
        let max = self.patch.len().saturating_sub(height);
        let next = (self.patch_scroll as isize + delta).clamp(0, max as isize);
        self.patch_scroll = next as usize;
    }

    // --- submodules -------------------------------------------------------

    fn move_submodule(&mut self, delta: isize) {
        if self.submodules.is_empty() {
            return;
        }
        let last = self.submodules.len() as isize - 1;
        self.submodule_selected =
            (self.submodule_selected as isize + delta).clamp(0, last) as usize;
        let height = self.submodule_rows_visible.max(1);
        if self.submodule_selected < self.submodules_top {
            self.submodules_top = self.submodule_selected;
        } else if self.submodule_selected >= self.submodules_top + height {
            self.submodules_top = self.submodule_selected + 1 - height;
        }
    }

    fn clamp_submodule_selection(&mut self) {
        if self.submodules.is_empty() {
            self.submodule_selected = 0;
            self.submodules_top = 0;
        } else {
            self.submodule_selected = self.submodule_selected.min(self.submodules.len() - 1);
        }
    }

    // --- search -----------------------------------------------------------

    pub fn run_search(&mut self, forward: bool) {
        let query = self.search.last.to_lowercase();
        if query.is_empty() || self.commits.is_empty() {
            return;
        }
        let count = self.commits.len();
        let matches = |c: &Commit| {
            c.subject.to_lowercase().contains(&query)
                || c.author.to_lowercase().contains(&query)
                || c.id.starts_with(&query)
                || c.refs
                    .iter()
                    .any(|r| r.name.to_lowercase().contains(&query))
        };
        // Walk outwards from the current position, wrapping around.
        for step in 1..=count {
            let index = if forward {
                (self.selected + step) % count
            } else {
                (self.selected + count - step % count) % count
            };
            if matches(&self.commits[index]) {
                self.select_commit(index);
                self.status = Status::info(format!("/{}", self.search.last));
                return;
            }
        }
        self.status = Status::error(format!("no commit matches \"{}\"", self.search.last));
    }

    // --- actions ----------------------------------------------------------

    pub fn start_fetch(&mut self, tx: &Sender<Message>) {
        if self.fetching {
            return;
        }
        self.fetching = true;
        self.status = Status::info("fetching all remotes...");
        let repo = self.repo.clone();
        let tx = tx.clone();
        std::thread::spawn(move || {
            let result = git::fetch(&repo).map_err(|e| e.to_string());
            let _ = tx.send(Message::FetchFinished(result));
        });
    }

    pub fn handle_message(&mut self, message: Message) {
        match message {
            Message::FetchFinished(result) => {
                self.fetching = false;
                match result {
                    Ok(output) => {
                        let updated = output.lines().filter(|l| l.contains("->")).count();
                        self.reload();
                        self.status = Status::info(if updated == 0 {
                            "fetch: everything already up to date".to_string()
                        } else {
                            format!("fetch: {updated} ref(s) updated")
                        });
                    }
                    Err(err) => {
                        self.status =
                            Status::error(err.lines().next().unwrap_or("fetch failed").to_string())
                    }
                }
            }
        }
    }

    fn copy_selected_sha(&mut self) {
        let Some(commit) = self.selected_commit() else {
            return;
        };
        let id = commit.id.clone();
        self.status = match git::copy_to_clipboard(&id) {
            Ok(tool) => Status::info(format!(
                "copied {} to clipboard ({tool})",
                &id[..id.len().min(7)]
            )),
            Err(err) => Status::error(err.to_string()),
        };
    }

    // --- input ------------------------------------------------------------

    pub fn handle_key(&mut self, key: Key, tx: &Sender<Message>) {
        if self.search.typing {
            self.handle_search_key(key);
            return;
        }
        if self.show_help {
            // Any key closes the help overlay; quitting still works.
            match key {
                Key::Char('q') | Key::Esc | Key::Char('?') => self.show_help = false,
                Key::Quit => self.quit = true,
                _ => self.show_help = false,
            }
            return;
        }

        match key {
            Key::Quit => self.quit = true,
            Key::Char('q') => self.quit = true,
            Key::Esc => {
                if self.view != View::Graph {
                    self.show_graph();
                } else if self.is_nested() {
                    self.go_back();
                } else {
                    self.status = Status::info(String::new());
                }
            }
            Key::Char('?') => self.show_help = true,
            Key::Char('s') => match self.view {
                View::Graph => self.show_submodules(),
                View::Submodules => self.show_graph(),
                View::Changes if self.has_submodules() => {
                    self.show_graph();
                    self.show_submodules();
                }
                View::Changes => self.show_submodules(),
            },
            Key::Char('w') if self.view == View::Changes => self.show_graph(),
            Key::Char('w') => self.show_changes(),
            Key::Char('f') => self.start_fetch(tx),
            Key::Char('r') => {
                self.status = Status::info("reloaded");
                self.reload();
            }
            Key::Char('o') => {
                self.order = self.order.toggled();
                self.reload();
                self.status = Status::info(format!("order: {}", self.order.label()));
            }
            Key::Char('y') if self.view == View::Graph => self.copy_selected_sha(),
            Key::Char('H') => {
                let on = self.highlighter.toggle();
                self.status = Status::info(if on {
                    "syntax highlighting on"
                } else {
                    "syntax highlighting off"
                });
            }
            Key::Char('/') if self.view == View::Graph => {
                self.search.typing = true;
                self.search.query.clear();
            }
            Key::Char('g') => self.jump_to_edge(true),
            Key::Char('G') => self.jump_to_edge(false),
            Key::Char('n') if self.view == View::Graph => self.run_search(true),
            Key::Char('N') if self.view == View::Graph => self.run_search(false),
            Key::Tab => self.cycle_pane(true),
            Key::BackTab => self.cycle_pane(false),
            Key::Enter => match self.view {
                View::Submodules => self.enter_submodule(),
                _ if self.pane == Pane::Commits => self.pane = Pane::Files,
                _ => {}
            },
            Key::Down | Key::Char('j') => self.step(1),
            Key::Up | Key::Char('k') => self.step(-1),
            Key::Left | Key::Char('h') => self.horizontal(-1),
            Key::Right | Key::Char('l') => self.horizontal(1),
            Key::PageDown => self.page(1),
            Key::PageUp => self.page(-1),
            Key::HalfPageDown => self.page_half(1),
            Key::HalfPageUp => self.page_half(-1),
            Key::Home => self.jump_to_edge(true),
            Key::End => self.jump_to_edge(false),
            Key::Backspace => self.go_back(),
            // Unbound keys do nothing.
            Key::Char(_) => {}
        }
    }

    fn handle_search_key(&mut self, key: Key) {
        match key {
            Key::Quit => self.quit = true,
            Key::Esc => {
                self.search.typing = false;
                self.search.query.clear();
            }
            Key::Enter => {
                self.search.typing = false;
                self.search.last = self.search.query.clone();
                self.run_search(true);
            }
            Key::Char(c) => self.search.query.push(c),
            Key::Backspace => {
                self.search.query.pop();
            }
            _ => {}
        }
    }

    fn cycle_pane(&mut self, forward: bool) {
        if self.view == View::Submodules {
            return;
        }
        self.pane = match (self.pane, forward) {
            (Pane::Commits, true) => Pane::Files,
            (Pane::Files, true) => Pane::Diff,
            (Pane::Diff, true) => Pane::Commits,
            (Pane::Commits, false) => Pane::Diff,
            (Pane::Files, false) => Pane::Commits,
            (Pane::Diff, false) => Pane::Files,
        };
    }

    fn step(&mut self, delta: isize) {
        match self.view {
            View::Submodules => self.move_submodule(delta),
            View::Graph | View::Changes => match self.pane {
                Pane::Commits if self.view == View::Changes => self.move_change(delta),
                Pane::Commits => self.move_commit(delta),
                Pane::Files => self.move_file(delta),
                Pane::Diff => self.scroll_patch(delta),
            },
        }
    }

    fn horizontal(&mut self, delta: isize) {
        if self.view != View::Submodules && self.pane == Pane::Diff {
            let next = self.patch_hscroll as isize + delta * 8;
            self.patch_hscroll = next.clamp(0, 400) as usize;
        } else {
            self.cycle_pane(delta > 0);
        }
    }

    fn page(&mut self, direction: isize) {
        let amount = match self.view {
            View::Submodules => self.submodule_rows_visible,
            View::Graph | View::Changes => match self.pane {
                Pane::Commits => self.commit_rows_visible,
                Pane::Files => self.files_rows_visible,
                Pane::Diff => self.patch_rows_visible,
            },
        }
        .max(1) as isize;
        self.step(direction * amount);
    }

    fn page_half(&mut self, direction: isize) {
        let amount = match self.view {
            View::Submodules => self.submodule_rows_visible,
            View::Graph | View::Changes => match self.pane {
                Pane::Commits => self.commit_rows_visible,
                Pane::Files => self.files_rows_visible,
                Pane::Diff => self.patch_rows_visible,
            },
        }
        .max(2) as isize
            / 2;
        self.step(direction * amount.max(1));
    }

    fn jump_to_edge(&mut self, top: bool) {
        match self.view {
            View::Submodules => {
                self.submodule_selected = if top {
                    0
                } else {
                    self.submodules.len().saturating_sub(1)
                };
                self.move_submodule(0);
            }
            View::Graph | View::Changes => match self.pane {
                Pane::Commits if self.view == View::Changes => {
                    self.select_change(if top { 0 } else { self.stashes.len() });
                }
                Pane::Commits => {
                    let target = if top {
                        0
                    } else {
                        self.commits.len().saturating_sub(1)
                    };
                    self.select_commit(target);
                }
                Pane::Files => {
                    let target = if top {
                        0
                    } else {
                        self.files.len().saturating_sub(1)
                    };
                    if target != self.file_selected {
                        self.file_selected = target;
                        self.ensure_file_visible();
                        self.refresh_patch();
                    }
                }
                Pane::Diff => {
                    self.patch_scroll = if top {
                        0
                    } else {
                        self.patch
                            .len()
                            .saturating_sub(self.patch_rows_visible.max(1))
                    };
                }
            },
        }
    }

    pub fn handle_mouse(&mut self, event: MouseInput) {
        if self.show_help {
            return;
        }
        match event {
            MouseInput::ScrollDown(x, y) => self.scroll_at(x, y, 3),
            MouseInput::ScrollUp(x, y) => self.scroll_at(x, y, -3),
            MouseInput::Click(x, y) => self.click_at(x, y),
        }
    }

    fn scroll_at(&mut self, x: u16, y: u16, delta: isize) {
        if self.view == View::Submodules {
            if contains(self.areas.submodules, x, y) {
                self.move_submodule(delta.signum());
            }
            return;
        }
        if contains(self.areas.commits, x, y) {
            if self.view == View::Changes {
                self.move_change(delta.signum());
                return;
            }
            // Scroll the graph without moving the selection, so you can look
            // around the way you would with a scroll bar.
            let height = self.commit_rows_visible.max(1);
            let max_top = self.graph.rows.len().saturating_sub(height);
            let next = (self.top_row as isize + delta).clamp(0, max_top as isize);
            self.top_row = next as usize;
        } else if contains(self.areas.files, x, y) {
            self.move_file(delta.signum());
        } else if contains(self.areas.diff, x, y) {
            self.scroll_patch(delta);
        }
    }

    fn click_at(&mut self, x: u16, y: u16) {
        if self.view == View::Submodules {
            if contains(self.areas.submodules, x, y) {
                let row = (y - self.areas.submodules.y) as usize;
                let index = self.submodules_top + row;
                if index < self.submodules.len() {
                    self.submodule_selected = index;
                }
            }
            return;
        }
        if contains(self.areas.commits, x, y) {
            self.pane = Pane::Commits;
            let row = (y - self.areas.commits.y) as usize;
            if self.view == View::Changes {
                self.select_change(self.changes_top + row);
            } else {
                self.select_commit_at_row(row);
            }
        } else if contains(self.areas.files, x, y) {
            self.pane = Pane::Files;
            let row = (y - self.areas.files.y) as usize;
            let index = self.files_top + row;
            if index < self.files.len() && index != self.file_selected {
                self.file_selected = index;
                self.refresh_patch();
            }
        } else if contains(self.areas.diff, x, y) {
            self.pane = Pane::Diff;
        }
    }
}

fn contains(area: Rect, x: u16, y: u16) -> bool {
    area.width > 0
        && area.height > 0
        && x >= area.x
        && x < area.x + area.width
        && y >= area.y
        && y < area.y + area.height
}

/// Input events, decoupled from the terminal backend.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Esc,
    Tab,
    BackTab,
    Backspace,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    HalfPageUp,
    HalfPageDown,
    Home,
    End,
    /// Ctrl-C and friends: quit regardless of mode.
    Quit,
}

pub enum MouseInput {
    ScrollUp(u16, u16),
    ScrollDown(u16, u16),
    Click(u16, u16),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_status_never_shows() {
        assert!(!Status::info(String::new()).is_visible());
    }

    #[test]
    fn a_fresh_message_shows() {
        assert!(Status::info("fetched").is_visible());
        assert!(Status::error("boom").is_visible());
    }

    #[test]
    fn messages_give_the_hints_back() {
        assert!(lives_on(StatusKind::Info, Duration::from_secs(1)));
        assert!(!lives_on(StatusKind::Info, Duration::from_secs(5)));
    }

    #[test]
    fn errors_linger_longer_than_info() {
        let age = Duration::from_secs(6);
        assert!(!lives_on(StatusKind::Info, age));
        assert!(lives_on(StatusKind::Error, age));
        assert!(!lives_on(StatusKind::Error, Duration::from_secs(9)));
    }
}

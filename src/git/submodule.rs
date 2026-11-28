//! Submodule overview: what the superproject records versus what is actually
//! checked out.
//!
//! Reading the list is one git call, but filling in each submodule's branch,
//! dirty state and last commit costs several more *per submodule*. The two
//! steps are therefore separate: [`list`] runs at startup, [`enrich`] runs
//! when the overview is actually opened.

use super::{run, stdout, US};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Checked out commit matches the one the superproject records.
    InSync,
    /// Checked out commit differs from the recorded one.
    Moved,
    /// Not initialised — `git submodule update --init` has not run.
    Uninitialized,
    /// Merge conflict inside the submodule entry.
    Conflict,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::InSync => "in sync",
            State::Moved => "moved",
            State::Uninitialized => "not initialised",
            State::Conflict => "conflict",
        }
    }

    fn from_marker(marker: char) -> Self {
        match marker {
            '-' => State::Uninitialized,
            '+' => State::Moved,
            'U' => State::Conflict,
            _ => State::InSync,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Submodule {
    /// Path relative to the top-level repository.
    pub path: String,
    pub state: State,
    /// Commit currently checked out, as reported by `submodule status`.
    pub head: String,
    /// `git describe` output that `submodule status` appends, if any.
    pub describe: String,
    /// Nesting level, so nested submodules can be indented.
    pub depth: usize,

    // --- filled in by `enrich` ---
    pub url: String,
    /// Branch inside the submodule, or a detached-HEAD note.
    pub branch: String,
    /// Entries in the submodule's work tree that differ from its HEAD.
    pub dirty: usize,
    pub subject: String,
    pub author: String,
    pub timestamp: i64,
}

impl Submodule {
    pub fn short_head(&self) -> &str {
        let n = self.head.len().min(7);
        &self.head[..n]
    }
}

/// Reads the submodule list, nested ones included. One git call.
///
/// Returns an empty list when the repository has no submodules.
pub fn list(repo: &Path) -> Vec<Submodule> {
    let Ok(out) = run(repo, &["submodule", "status", "--recursive"]) else {
        return Vec::new();
    };
    if !out.success {
        // No .gitmodules, or submodules unusable — treat as "none".
        return Vec::new();
    }

    let mut submodules = parse_status(&out.stdout);
    let paths: Vec<String> = submodules.iter().map(|s| s.path.clone()).collect();
    for submodule in &mut submodules {
        submodule.depth = owner_path(&submodule.path, &paths).iter().count();
    }
    submodules
}

/// Fills in URL, branch, dirty count and last commit.
///
/// Costs a handful of git invocations per submodule, so call it on demand.
pub fn enrich(repo: &Path, submodules: &mut [Submodule]) {
    let paths: Vec<String> = submodules.iter().map(|s| s.path.clone()).collect();
    let mut url_cache: HashMap<PathBuf, HashMap<String, String>> = HashMap::new();

    for submodule in submodules.iter_mut() {
        // URLs live in the .gitmodules of whichever repository owns the entry,
        // which for a nested submodule is its parent submodule.
        let owner_relative = owner_path(&submodule.path, &paths);
        let owner = match &owner_relative {
            Some(parent) => repo.join(parent),
            None => repo.to_path_buf(),
        };
        let relative = match &owner_relative {
            Some(parent) => submodule.path[parent.len() + 1..].to_string(),
            None => submodule.path.clone(),
        };
        let urls = url_cache
            .entry(owner.clone())
            .or_insert_with(|| read_gitmodules(&owner));
        submodule.url = urls.get(&relative).cloned().unwrap_or_default();

        let full = repo.join(&submodule.path);
        if submodule.state == State::Uninitialized || !full.join(".git").exists() {
            continue;
        }

        if let Ok(branch) = stdout(&full, &["rev-parse", "--abbrev-ref", "HEAD"]) {
            let branch = branch.trim().to_string();
            submodule.branch = if branch == "HEAD" {
                "detached".to_string()
            } else {
                branch
            };
        }
        submodule.dirty = super::dirty_count(&full);

        let format = format!("--format=%s{US}%an{US}%at");
        if let Ok(line) = stdout(&full, &["log", "-1", &format]) {
            let mut fields = line.trim_end().split(US);
            submodule.subject = fields.next().unwrap_or_default().to_string();
            submodule.author = fields.next().unwrap_or_default().to_string();
            submodule.timestamp = fields.next().unwrap_or_default().parse().unwrap_or(0);
        }
    }
}

/// Parses `git submodule status --recursive`.
///
/// Each line is a marker character, the commit, the path, and optionally a
/// `git describe` value in parentheses.
fn parse_status(text: &str) -> Vec<Submodule> {
    let mut submodules = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let mut chars = line.chars();
        let marker = chars.next().unwrap_or(' ');
        let rest: String = chars.collect();
        let mut parts = rest.splitn(2, ' ');
        let head = parts.next().unwrap_or_default().trim().to_string();
        let tail = parts.next().unwrap_or_default();

        // The path runs up to an optional trailing "(describe)".
        let (path, describe) = match tail.rfind(" (") {
            Some(i) if tail.ends_with(')') => (
                tail[..i].to_string(),
                tail[i + 2..tail.len() - 1].to_string(),
            ),
            _ => (tail.trim().to_string(), String::new()),
        };

        submodules.push(Submodule {
            path,
            state: State::from_marker(marker),
            head,
            describe,
            depth: 0,
            url: String::new(),
            branch: String::new(),
            dirty: 0,
            subject: String::new(),
            author: String::new(),
            timestamp: 0,
        });
    }
    submodules
}

/// The longest other submodule path that `path` sits inside.
fn owner_path(path: &str, candidates: &[String]) -> Option<String> {
    candidates
        .iter()
        .filter(|c| c.as_str() != path && path.starts_with(&format!("{c}/")))
        .max_by_key(|c| c.len())
        .cloned()
}

/// Maps submodule path to URL by reading a repository's `.gitmodules`.
///
/// `--list` is used instead of `--get-regexp` to avoid depending on git's
/// regex dialect; submodule names may themselves contain dots.
fn read_gitmodules(repo: &Path) -> HashMap<String, String> {
    let Ok(text) = stdout(repo, &["config", "--file", ".gitmodules", "--list"]) else {
        return HashMap::new();
    };
    let mut paths: HashMap<String, String> = HashMap::new();
    let mut urls: HashMap<String, String> = HashMap::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let Some(key) = key.strip_prefix("submodule.") else {
            continue;
        };
        if let Some(name) = key.strip_suffix(".path") {
            paths.insert(name.to_string(), value.to_string());
        } else if let Some(name) = key.strip_suffix(".url") {
            urls.insert(name.to_string(), value.to_string());
        }
    }
    paths
        .into_iter()
        .map(|(name, path)| {
            let url = urls.get(&name).cloned().unwrap_or_default();
            (path, url)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_line_with_describe_is_parsed() {
        let text = " 1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b vendor/lib (v1.4.2)\n";
        let subs = parse_status(text);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].state, State::InSync);
        assert_eq!(subs[0].path, "vendor/lib");
        assert_eq!(subs[0].describe, "v1.4.2");
        assert_eq!(subs[0].short_head(), "1a2b3c4");
    }

    #[test]
    fn markers_map_to_states() {
        let text = concat!(
            "-aaaaaaa not/initialised\n",
            "+bbbbbbb moved/one (heads/main)\n",
            "Uccccccc conflicted/one\n",
        );
        let states: Vec<_> = parse_status(text).iter().map(|s| s.state).collect();
        assert_eq!(
            states,
            vec![State::Uninitialized, State::Moved, State::Conflict]
        );
    }

    #[test]
    fn status_line_without_describe_is_parsed() {
        let subs = parse_status(" abc123 plain/path\n");
        assert_eq!(subs[0].path, "plain/path");
        assert_eq!(subs[0].describe, "");
    }

    #[test]
    fn nesting_is_detected_from_paths() {
        let paths = vec!["vendor/a".to_string(), "vendor/a/inner".to_string()];
        assert_eq!(owner_path("vendor/a", &paths), None);
        assert_eq!(
            owner_path("vendor/a/inner", &paths),
            Some("vendor/a".to_string())
        );
    }

    #[test]
    fn a_submodule_is_not_its_own_parent() {
        // A path that merely shares a prefix must not be treated as the owner.
        let paths = vec!["lib/mbed".to_string(), "lib/mbedtls".to_string()];
        assert_eq!(owner_path("lib/mbedtls", &paths), None);
    }
}

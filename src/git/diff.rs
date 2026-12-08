//! Per-commit file lists and patches.

use super::{run, stdout};
use crate::git::log::Commit;
use anyhow::Result;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct FileChange {
    /// Git's status letter: M, A, D, R, C, T, U.
    pub status: char,
    pub path: String,
    /// Original path for renames and copies.
    pub old_path: Option<String>,
    pub added: usize,
    pub deleted: usize,
    pub binary: bool,
}

impl FileChange {
    /// What the files pane shows as the name.
    pub fn display_path(&self) -> &str {
        &self.path
    }

    pub fn status_word(&self) -> &'static str {
        match self.status {
            'A' => "added",
            'D' => "deleted",
            'M' => "modified",
            'R' => "renamed",
            'C' => "copied",
            'T' => "type changed",
            'U' => "unmerged",
            _ => "changed",
        }
    }
}

/// The changes a commit introduced.
pub struct CommitFiles {
    pub files: Vec<FileChange>,
    /// Merge commits are diffed against their first parent only; the UI says so.
    pub first_parent_only: bool,
}

/// Arguments that diff `commit` against its first parent, or against the empty
/// tree for a root commit.
fn diff_args<'a>(commit: &'a Commit, extra: &[&'a str]) -> Vec<&'a str> {
    let mut args: Vec<&str> = Vec::new();
    if commit.is_root() {
        args.push("show");
        args.push("--format=");
        args.extend_from_slice(extra);
        args.push(&commit.id);
    } else {
        args.push("diff");
        args.extend_from_slice(extra);
        args.push(&commit.parents[0]);
        args.push(&commit.id);
    }
    args
}

pub fn load_files(repo: &Path, commit: &Commit) -> Result<CommitFiles> {
    let name_status = stdout(
        repo,
        &diff_args(commit, &["-z", "--name-status", "--find-renames"]),
    )?;
    let numstat = stdout(
        repo,
        &diff_args(commit, &["-z", "--numstat", "--find-renames"]),
    )?;

    let mut files = parse_name_status(&name_status);
    apply_numstat(&mut files, &numstat);
    Ok(CommitFiles {
        files,
        first_parent_only: commit.is_merge(),
    })
}

/// Splits NUL-separated output into tokens.
fn tokens(text: &str) -> Vec<&str> {
    text.split('\0').filter(|t| !t.is_empty()).collect()
}

/// Parses `--name-status -z`: a status token followed by one path, or two
/// paths for renames and copies.
pub(super) fn parse_name_status(text: &str) -> Vec<FileChange> {
    let tokens = tokens(text);
    let mut files = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let status_token = tokens[i];
        let status = status_token.chars().next().unwrap_or('M');
        i += 1;
        let renamed = matches!(status, 'R' | 'C');
        let (old_path, path) = if renamed {
            if i + 1 >= tokens.len() {
                break;
            }
            let old = tokens[i].to_string();
            let new = tokens[i + 1].to_string();
            i += 2;
            (Some(old), new)
        } else {
            if i >= tokens.len() {
                break;
            }
            let path = tokens[i].to_string();
            i += 1;
            (None, path)
        };
        files.push(FileChange {
            status,
            path,
            old_path,
            added: 0,
            deleted: 0,
            binary: false,
        });
    }
    files
}

/// Fills in line counts from `--numstat -z`, matching on the new path.
///
/// git terminates each record itself: a normal change is a single
/// `added TAB deleted TAB path` token, while a rename or copy emits
/// `added TAB deleted TAB` with an empty path, followed by the preimage and
/// postimage as two separate tokens.
pub(super) fn apply_numstat(files: &mut [FileChange], text: &str) {
    let tokens = tokens(text);
    let mut i = 0;
    while i < tokens.len() {
        let mut parts = tokens[i].splitn(3, '\t');
        let added = parts.next().unwrap_or("0");
        let deleted = parts.next().unwrap_or("0");
        let inline_path = parts.next().unwrap_or("");
        i += 1;

        let path = if !inline_path.is_empty() {
            inline_path.to_string()
        } else {
            // Rename or copy: preimage then postimage.
            if i + 1 >= tokens.len() {
                break;
            }
            let postimage = tokens[i + 1].to_string();
            i += 2;
            postimage
        };

        let binary = added == "-" || deleted == "-";
        if let Some(file) = files.iter_mut().find(|f| f.path == path) {
            file.added = added.parse().unwrap_or(0);
            file.deleted = deleted.parse().unwrap_or(0);
            file.binary = binary;
        }
    }
}

/// One line of a patch, pre-classified so the UI does not re-parse it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// `diff --git`, `index`, `---`, `+++`, mode changes.
    Meta,
    /// `@@ ... @@`
    Hunk,
    Added,
    Removed,
    Context,
}

#[derive(Debug, Clone)]
pub struct DiffLine {
    pub kind: LineKind,
    pub text: String,
}

/// The patch for a single file of a commit.
pub fn load_patch(repo: &Path, commit: &Commit, path: &str) -> Result<Vec<DiffLine>> {
    let mut args = diff_args(
        commit,
        &["--patch", "--find-renames", "--no-color", "--no-ext-diff"],
    );
    args.push("--");
    args.push(path);
    let out = run(repo, &args)?;
    if !out.success {
        return Ok(vec![DiffLine {
            kind: LineKind::Meta,
            text: out.stderr.trim().to_string(),
        }]);
    }
    Ok(parse_patch(&out.stdout))
}

pub fn parse_patch(text: &str) -> Vec<DiffLine> {
    text.lines()
        .map(|line| {
            let kind = if line.starts_with("@@") {
                LineKind::Hunk
            } else if line.starts_with("+++") || line.starts_with("---") {
                LineKind::Meta
            } else if line.starts_with('+') {
                LineKind::Added
            } else if line.starts_with('-') {
                LineKind::Removed
            } else if line.starts_with("diff ")
                || line.starts_with("index ")
                || line.starts_with("new file")
                || line.starts_with("deleted file")
                || line.starts_with("old mode")
                || line.starts_with("new mode")
                || line.starts_with("similarity index")
                || line.starts_with("rename from")
                || line.starts_with("rename to")
                || line.starts_with("Binary files")
                || line.starts_with("\\ No newline")
            {
                LineKind::Meta
            } else {
                LineKind::Context
            };
            DiffLine {
                kind,
                text: line.to_string(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_status_parses_plain_changes() {
        let text = "M\0src/main.rs\0A\0src/new.rs\0D\0old.txt\0";
        let files = parse_name_status(text);
        assert_eq!(files.len(), 3);
        assert_eq!(files[0].status, 'M');
        assert_eq!(files[0].path, "src/main.rs");
        assert_eq!(files[2].status, 'D');
        assert_eq!(files[2].path, "old.txt");
    }

    #[test]
    fn name_status_parses_renames() {
        let text = "R100\0old/path.rs\0new/path.rs\0M\0other.rs\0";
        let files = parse_name_status(text);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].status, 'R');
        assert_eq!(files[0].old_path.as_deref(), Some("old/path.rs"));
        assert_eq!(files[0].path, "new/path.rs");
        assert_eq!(files[1].path, "other.rs");
    }

    #[test]
    fn numstat_fills_line_counts() {
        let mut files = parse_name_status("M\0src/main.rs\0A\0img.png\0");
        apply_numstat(&mut files, "12\t3\tsrc/main.rs\0-\t-\timg.png\0");
        assert_eq!(files[0].added, 12);
        assert_eq!(files[0].deleted, 3);
        assert!(!files[0].binary);
        assert!(files[1].binary);
    }

    #[test]
    fn numstat_handles_renames() {
        let mut files = parse_name_status("R100\0old.rs\0new.rs\0");
        apply_numstat(&mut files, "5\t2\t\0old.rs\0new.rs\0");
        assert_eq!(files[0].added, 5);
        assert_eq!(files[0].deleted, 2);
    }

    #[test]
    fn patch_lines_are_classified() {
        let patch = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n ctx\n-gone\n+new\n";
        let lines = parse_patch(patch);
        let kinds: Vec<_> = lines.iter().map(|l| l.kind).collect();
        assert_eq!(
            kinds,
            vec![
                LineKind::Meta,
                LineKind::Meta,
                LineKind::Meta,
                LineKind::Meta,
                LineKind::Hunk,
                LineKind::Context,
                LineKind::Removed,
                LineKind::Added,
            ]
        );
    }
}

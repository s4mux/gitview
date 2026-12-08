//! Thin wrapper around the `git` command line.
//!
//! Everything goes through the real `git` binary rather than a Rust Git
//! library: that way credential helpers, SSH agents and keychains all keep
//! working for `fetch`, and the output formats are stable and well documented.

pub mod changes;
pub mod diff;
pub mod log;
pub mod submodule;

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Field separator inside a record. Not valid in refs or filenames in practice.
pub const US: char = '\x1f';
/// Record separator between log entries.
pub const RS: char = '\x1e';

pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub success: bool,
}

/// Runs `git -C <repo> <args>` and captures both streams.
pub fn run(repo: &Path, args: &[&str]) -> Result<Output> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .context("could not run `git` — is it installed and on your PATH?")?;
    Ok(Output {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        success: out.status.success(),
    })
}

/// Like [`run`], but turns a non-zero exit status into an error.
pub fn stdout(repo: &Path, args: &[&str]) -> Result<String> {
    let out = run(repo, args)?;
    if !out.success {
        bail!("git {} failed: {}", args.join(" "), out.stderr.trim());
    }
    Ok(out.stdout)
}

/// Resolves the work tree root that `path` belongs to.
pub fn discover(path: &Path) -> Result<PathBuf> {
    let out = run(path, &["rev-parse", "--show-toplevel"])?;
    if !out.success {
        bail!("{} is not inside a git repository", path.display());
    }
    let root = out.stdout.trim();
    if root.is_empty() {
        // Bare repositories have no work tree; fall back to the git dir.
        let git_dir = stdout(path, &["rev-parse", "--absolute-git-dir"])?;
        return Ok(PathBuf::from(git_dir.trim()));
    }
    Ok(PathBuf::from(root))
}

/// `true` if the repository has at least one ref pointing at a commit.
pub fn has_commits(repo: &Path) -> bool {
    run(repo, &["rev-parse", "--verify", "--quiet", "HEAD"])
        .map(|o| o.success)
        .unwrap_or(false)
        || stdout(repo, &["for-each-ref", "--count=1"])
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
}

/// Current branch name, or a short description when HEAD is detached.
pub fn head_label(repo: &Path) -> String {
    if let Ok(out) = run(repo, &["symbolic-ref", "--short", "HEAD"]) {
        if out.success {
            return out.stdout.trim().to_string();
        }
    }
    match run(repo, &["rev-parse", "--short", "HEAD"]) {
        Ok(out) if out.success => format!("detached at {}", out.stdout.trim()),
        _ => "no commits".to_string(),
    }
}

pub fn remotes(repo: &Path) -> Vec<String> {
    stdout(repo, &["remote"])
        .map(|s| {
            s.lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Number of entries in the work tree that differ from HEAD.
pub fn dirty_count(repo: &Path) -> usize {
    stdout(repo, &["--no-optional-locks", "status", "--porcelain"])
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

/// Fetches every remote and prunes deleted branches.
///
/// Progress is written to stderr by git, so both streams are returned joined.
pub fn fetch(repo: &Path) -> Result<String> {
    let out = run(repo, &["fetch", "--all", "--prune", "--tags"])?;
    let mut msg = String::new();
    msg.push_str(out.stdout.trim());
    if !out.stderr.trim().is_empty() {
        if !msg.is_empty() {
            msg.push('\n');
        }
        msg.push_str(out.stderr.trim());
    }
    if !out.success {
        bail!("fetch failed: {}", msg);
    }
    Ok(msg)
}

/// Copies `text` to the system clipboard using whatever tool is available.
pub fn copy_to_clipboard(text: &str) -> Result<&'static str> {
    use std::io::Write;
    use std::process::Stdio;

    let candidates: &[(&str, &[&str])] = &[
        ("pbcopy", &[]),
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
        ("clip", &[]),
    ];
    for (prog, args) in candidates {
        let child = Command::new(prog)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else { continue };
        if let Some(stdin) = child.stdin.as_mut() {
            let _ = stdin.write_all(text.as_bytes());
        }
        if child.wait().map(|s| s.success()).unwrap_or(false) {
            return Ok(prog);
        }
    }
    bail!("no clipboard tool found (tried pbcopy, wl-copy, xclip, xsel, clip)")
}

//! Reading the commit list via `git log`.

use super::{remotes, run, stdout, RS, US};
use anyhow::Result;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Keeps each branch's commits together — easier to follow visually.
    Topo,
    /// Strict reverse chronological order, like GitKraken's default.
    Date,
}

impl Order {
    pub fn flag(self) -> &'static str {
        match self {
            Order::Topo => "--topo-order",
            Order::Date => "--date-order",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Order::Topo => "topo",
            Order::Date => "date",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Order::Topo => Order::Date,
            Order::Date => Order::Topo,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    /// Detached HEAD.
    Head,
    Local,
    Remote,
    Tag,
}

#[derive(Debug, Clone)]
pub struct RefName {
    pub kind: RefKind,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct Commit {
    pub id: String,
    pub parents: Vec<String>,
    pub refs: Vec<RefName>,
    pub author: String,
    pub email: String,
    pub timestamp: i64,
    pub date: String,
    pub subject: String,
    /// `true` when HEAD resolves to this commit.
    pub is_head: bool,
}

impl Commit {
    pub fn short(&self) -> &str {
        let n = self.id.len().min(7);
        &self.id[..n]
    }

    pub fn is_merge(&self) -> bool {
        self.parents.len() > 1
    }

    pub fn is_root(&self) -> bool {
        self.parents.is_empty()
    }
}

/// Loads up to `limit` commits from every ref in the repository.
pub fn load(repo: &Path, limit: usize, order: Order) -> Result<Vec<Commit>> {
    if !super::has_commits(repo) {
        return Ok(Vec::new());
    }
    let remotes = remotes(repo);
    let limit_arg = format!("-n{limit}");
    let format = format!("--format={RS}%H{US}%P{US}%D{US}%an{US}%ae{US}%at{US}%ad{US}%s");
    // `--all` covers every ref; HEAD is added explicitly so a detached HEAD
    // still shows up.
    let args = [
        "log",
        "--all",
        "HEAD",
        order.flag(),
        &limit_arg,
        "--date=format:%Y-%m-%d %H:%M",
        &format,
    ];
    let out = run(repo, &args)?;
    let text = if out.success {
        out.stdout
    } else {
        // A repository with refs but an unborn HEAD rejects the explicit HEAD.
        stdout(
            repo,
            &[
                "log",
                "--all",
                order.flag(),
                &limit_arg,
                "--date=format:%Y-%m-%d %H:%M",
                &format,
            ],
        )?
    };

    let mut commits = Vec::new();
    for record in text.split(RS) {
        let record = record.trim_start_matches('\n');
        if record.trim().is_empty() {
            continue;
        }
        let mut f = record.split(US);
        let id = f.next().unwrap_or_default().trim().to_string();
        if id.is_empty() {
            continue;
        }
        let parents = f
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let decoration = f.next().unwrap_or_default();
        let author = f.next().unwrap_or_default().to_string();
        let email = f.next().unwrap_or_default().to_string();
        let timestamp = f.next().unwrap_or_default().trim().parse().unwrap_or(0);
        let date = f.next().unwrap_or_default().to_string();
        // The subject is last, so it may legitimately contain anything except
        // our separators.
        let subject = f.next().unwrap_or_default().trim_end().to_string();

        let (refs, is_head) = parse_decoration(decoration, &remotes);
        commits.push(Commit {
            id,
            parents,
            refs,
            author,
            email,
            timestamp,
            date,
            subject,
            is_head,
        });
    }
    Ok(commits)
}

/// Splits the `%D` decoration into typed refs.
///
/// Examples: `HEAD -> main, origin/main, tag: v1.2, upstream/main`.
fn parse_decoration(decoration: &str, remotes: &[String]) -> (Vec<RefName>, bool) {
    let mut refs: Vec<RefName> = Vec::new();
    let mut is_head = false;

    for raw in decoration.split(", ") {
        let part = raw.trim();
        if part.is_empty() {
            continue;
        }
        if let Some(branch) = part.strip_prefix("HEAD -> ") {
            is_head = true;
            refs.push(RefName {
                kind: RefKind::Local,
                name: branch.to_string(),
            });
        } else if part == "HEAD" {
            is_head = true;
            refs.push(RefName {
                kind: RefKind::Head,
                name: "HEAD".to_string(),
            });
        } else if let Some(tag) = part.strip_prefix("tag: ") {
            refs.push(RefName {
                kind: RefKind::Tag,
                name: tag.to_string(),
            });
        } else if part == "grafted" || part == "replaced" {
            continue;
        } else if remotes.iter().any(|r| part.starts_with(&format!("{r}/"))) {
            refs.push(RefName {
                kind: RefKind::Remote,
                name: part.to_string(),
            });
        } else {
            refs.push(RefName {
                kind: RefKind::Local,
                name: part.to_string(),
            });
        }
    }

    // HEAD first, then local branches, tags, and finally remotes — the same
    // priority GitKraken uses for its ref chips.
    refs.sort_by_key(|r| match r.kind {
        RefKind::Head => 0,
        RefKind::Local => 1,
        RefKind::Tag => 2,
        RefKind::Remote => 3,
    });
    (refs, is_head)
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Compact relative age, e.g. `3d`, `7mo`. Keeps the commit list narrow.
pub fn relative(timestamp: i64, now: i64) -> String {
    let secs = (now - timestamp).max(0);
    const MIN: i64 = 60;
    const HOUR: i64 = 60 * MIN;
    const DAY: i64 = 24 * HOUR;
    const WEEK: i64 = 7 * DAY;
    const MONTH: i64 = 30 * DAY;
    const YEAR: i64 = 365 * DAY;
    match secs {
        s if s < MIN => format!("{s}s"),
        s if s < HOUR => format!("{}m", s / MIN),
        s if s < DAY => format!("{}h", s / HOUR),
        s if s < WEEK => format!("{}d", s / DAY),
        s if s < MONTH => format!("{}w", s / WEEK),
        s if s < YEAR => format!("{}mo", s / MONTH),
        s => format!("{}y", s / YEAR),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoration_splits_into_typed_refs() {
        let remotes = vec!["origin".to_string()];
        let (refs, is_head) = parse_decoration(
            "HEAD -> main, origin/main, tag: v1.0, origin/HEAD",
            &remotes,
        );
        assert!(is_head);
        let kinds: Vec<_> = refs.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            vec![
                RefKind::Local,
                RefKind::Tag,
                RefKind::Remote,
                RefKind::Remote
            ]
        );
        assert_eq!(refs[0].name, "main");
        assert_eq!(refs[1].name, "v1.0");
    }

    #[test]
    fn detached_head_is_recognised() {
        let (refs, is_head) = parse_decoration("HEAD", &[]);
        assert!(is_head);
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].kind, RefKind::Head);
    }

    #[test]
    fn empty_decoration_yields_nothing() {
        let (refs, is_head) = parse_decoration("", &[]);
        assert!(!is_head);
        assert!(refs.is_empty());
    }

    #[test]
    fn relative_ages_are_compact() {
        assert_eq!(relative(0, 30), "30s");
        assert_eq!(relative(0, 60 * 5), "5m");
        assert_eq!(relative(0, 3600 * 5), "5h");
        assert_eq!(relative(0, 86400 * 3), "3d");
        assert_eq!(relative(0, 86400 * 14), "2w");
        assert_eq!(relative(0, 86400 * 90), "3mo");
        assert_eq!(relative(0, 86400 * 365 * 2), "2y");
    }
}

//! Read-only comparisons of the working tree, index and stash snapshots.

use super::diff::{apply_numstat, parse_name_status, parse_patch, DiffLine, FileChange};
use super::{run, stdout};
use anyhow::{bail, Result};
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Layer {
    Staged,
    Unstaged,
    Untracked,
    Stash,
    StashedUntracked,
}

impl Layer {
    pub fn label(self) -> &'static str {
        match self {
            Self::Staged => "staged",
            Self::Unstaged => "unstaged",
            Self::Untracked | Self::StashedUntracked => "untracked",
            Self::Stash => "stash",
        }
    }
}

#[derive(Debug)]
pub struct Stash {
    pub reference: String,
    pub id: String,
    pub message: String,
}

pub fn list_stashes(repo: &Path) -> Result<Vec<Stash>> {
    let output = stdout(repo, &["stash", "list", "--format=%gd%x00%H%x00%gs"])?;
    Ok(output
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\0');
            Some(Stash {
                reference: fields.next()?.to_owned(),
                id: fields.next()?.to_owned(),
                message: fields.next()?.to_owned(),
            })
        })
        .collect())
}

type Changes = (Vec<FileChange>, Vec<Layer>);

fn collect(repo: &Path, args: &[&str]) -> Result<Vec<FileChange>> {
    let mut command = args.to_vec();
    command.extend(["-z", "--name-status"]);
    let mut files = parse_name_status(&stdout(repo, &command)?);
    *command.last_mut().unwrap() = "--numstat";
    apply_numstat(&mut files, &stdout(repo, &command)?);
    Ok(files)
}

fn append(target: &mut Changes, files: Vec<FileChange>, layer: Layer) {
    target.1.resize(target.0.len() + files.len(), layer);
    target.0.extend(files);
}

const DIFF: &[&str] = &[
    "--no-optional-locks",
    "--literal-pathspecs",
    "diff",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--find-renames",
    "--ignore-submodules=none",
];

pub fn working_tree(repo: &Path) -> Result<Changes> {
    let mut changes = Changes::default();
    let mut staged = DIFF.to_vec();
    staged.push("--cached");
    append(&mut changes, collect(repo, &staged)?, Layer::Staged);
    append(&mut changes, collect(repo, DIFF)?, Layer::Unstaged);

    let untracked = stdout(repo, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let files = untracked
        .split_terminator('\0')
        .filter(|path| !path.is_empty())
        .map(|path| FileChange {
            status: '?',
            path: path.to_owned(),
            old_path: None,
            added: 0,
            deleted: 0,
            binary: false,
        })
        .collect();
    append(&mut changes, files, Layer::Untracked);
    Ok(changes)
}

pub fn stash_files(repo: &Path, stash: &Stash) -> Result<Changes> {
    let base = format!("{}^1", stash.id);
    let mut args = DIFF.to_vec();
    args.extend([base.as_str(), stash.id.as_str()]);
    let mut changes = Changes::default();
    append(&mut changes, collect(repo, &args)?, Layer::Stash);

    // Git records untracked files in a separate root commit for stash -u/-a.
    let untracked = format!("{}^3", stash.id);
    if run(repo, &["rev-parse", "--verify", "--quiet", &untracked])?.success {
        let args = [
            "--literal-pathspecs",
            "diff-tree",
            "--root",
            "--no-commit-id",
            "-r",
            &untracked,
        ];
        append(&mut changes, collect(repo, &args)?, Layer::StashedUntracked);
    }
    Ok(changes)
}

pub fn patch(
    repo: &Path,
    file: &FileChange,
    layer: Layer,
    stash: Option<&Stash>,
) -> Result<Vec<DiffLine>> {
    if layer == Layer::Untracked {
        let path = format!("./{}", file.path);
        let out = run(
            repo,
            &[
                "--no-optional-locks",
                "diff",
                "--no-index",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--",
                "/dev/null",
                &path,
            ],
        )?;
        // git diff --no-index uses exit code 1 when there are differences.
        if !out.success && !out.stderr.is_empty() && out.stdout.is_empty() {
            bail!("{}", out.stderr.trim());
        }
        return Ok(parse_patch(&out.stdout));
    }

    let mut args = DIFF.to_vec();
    let revision;
    match (layer, stash) {
        (Layer::Staged, _) => args.push("--cached"),
        (Layer::Unstaged, _) => {}
        (Layer::Stash, Some(stash)) => {
            revision = format!("{}^1", stash.id);
            args.extend([revision.as_str(), stash.id.as_str()]);
        }
        (Layer::StashedUntracked, Some(stash)) => {
            revision = format!("{}^3", stash.id);
            args = vec![
                "--literal-pathspecs",
                "diff-tree",
                "--root",
                "--no-commit-id",
                "-r",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                &revision,
            ];
        }
        _ => bail!("no stash selected"),
    }
    args.extend(["--patch", "--"]);
    // Filtering only on the destination would turn a rename into an addition.
    if let Some(old) = &file.old_path {
        args.push(old);
    }
    args.push(&file.path);
    Ok(parse_patch(&stdout(repo, &args)?))
}

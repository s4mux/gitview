# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.0.2] - 2026-12-08

### Added

- Read-only working tree view (`w`) with separate rows and diffs for staged,
  unstaged and untracked files. Ignored files are excluded, and a clean tree
  has an explicit empty state.
- Browse stashes newest first by reference and message. Inspect files and
  diffs, including untracked files saved with the stash, without applying it.

## [0.0.1] - 2026-11-29

First release. A read-only browser for the handful of things that make a
graphical Git client worth opening.

### Added

- Commit graph across every ref, with a lane per branch. Junction glyphs are
  derived from an edge bitmask rather than hand-picked, so crossing lanes
  render correctly. Markers: `●` commit, `◆` merge, `○` root commit
- Ref chips coloured by kind: the checked-out branch filled, local branches
  green, remotes magenta, tags yellow
- A commit's changed files with status letter and `+`/`-` counts, and the patch
  for the selected file. Merges are diffed against their first parent, which
  the pane title states
- Syntax highlighting in the diff via syntect, with added and removed shown as
  a background tint. `H` toggles it, `--no-highlight` starts without it,
  `--theme` selects the colour scheme and `--theme list` shows the choices
- Submodule overview (`s`): state, checked-out commit, branch, uncommitted
  entries and last commit, with nested submodules indented under their parent
- `Enter` steps into a submodule, which becomes the repository with its own
  graph and history; `Backspace` steps back out. The title bar shows the path
  as a breadcrumb, and stepping back is instant because the parent's context
  is kept
- Search over subject, author, sha and ref names with `/`, `n` and `N`
- `f` runs `git fetch --all --prune` on a background thread, so the UI stays
  responsive
- `y` copies the full sha to the clipboard, via whichever of pbcopy, wl-copy,
  xclip, xsel or clip is present
- Mouse support: click to select a commit or file, wheel to scroll
- `o` toggles topological and date ordering; `--order` sets the initial one
- Colour depth detection, so terminals that cannot render 24-bit colour get
  the nearest palette entry instead. `--color` overrides it
- Tabs are expanded to spaces, since a literal tab shifts the rest of the line
  out of the pane. Width via `--tab-width`
- `--version` names the commit the binary was built from, and marks it
  `-dirty` when the work tree had uncommitted changes

### Notes

- Everything is read-only apart from `git fetch`, which makes the tool safe to
  point at a colleague's repository
- All data comes from the `git` binary rather than a Rust Git library, so
  `fetch` keeps working with SSH agents, keychains and credential helpers

[Unreleased]: https://github.com/s4mux/gitview/compare/v0.0.2...HEAD
[0.0.2]: https://github.com/s4mux/gitview/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/s4mux/gitview/releases/tag/v0.0.1

# gitview

[![CI](https://github.com/s4mux/gitview/actions/workflows/ci.yml/badge.svg)](https://github.com/s4mux/gitview/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

See what you and your colleagues have been working on — branches, commits,
diffs and submodules — without leaving the terminal.

```
 gitview  webshop  on main  1 uncommitted  7 commits  1 submodule
┌ Graph ───────────────────────────────────────────────────────────────────────────────┐
│●     ecc0c48 fix/typo Capitalise the project name             Ada Lovelace     2m    │
││ ●   58ece7e  main  ⚑v0.2.0 Vendor the shared UI kit          Ada Lovelace     2m    │
││ ◆   561bb9e Merge feature/checkout                           Ada Lovelace     2m    │
││ ├─╮                                                                                 │
││ │ ● 057fc9c feature/checkout Apply vouchers before tax       Ada Lovelace     2m    │
││ │ ● f84c485 Compute the cart total                           Ada Lovelace     2m    │
│├─╯ │                                                                                 │
│●   │ 24226bf Pin the dependency versions                      Ada Lovelace     2m    │
│├───╯                                                                                 │
│○     c1917cd ⚑v0.1.0 Initial commit                           Ada Lovelace     2m    │
│                                                                                      │
└──────────────────────────────────────────────────────────────────────────────────────┘
 057fc9c  Apply vouchers before tax
 Ada Lovelace <ada@example.com>  2026-11-28 23:55  (2m ago)  parents: f84c485
┌ Files (1) ───────────────┐┌ checkout.rs (modified) ──────────────────────────────────┐
│M checkout.rs        +1 -0││ pub fn total(items: &[Item]) -> Cents {                  │
│                          ││     items.iter().map(|i| i.price).sum()                  │
│                          ││ }                                                        │
│                          ││+pub fn apply_voucher() {}                                │
│                          ││                                                          │
│                          ││                                                          │
│                          ││                                                          │
└──────────────────────────┘└──────────────────────────────────────────────────────────┘
 j/k move   Tab pane   / search   w changes   s submodules   f fetch   y copy sha   ? help   q quit
```

`gitview` is deliberately small. It does the handful of things that make a
graphical Git client worth opening — a readable branch graph, a commit's files
and their diffs, and an honest submodule overview you can step into — and
nothing else.

## Scope

It reads. The only command that touches the network or the object store is
`git fetch`, bound to `f`, so you can see what your colleagues pushed. There is
no staging, no committing, no rebasing, no branch management. Use your normal
Git tooling for that.

## Install

`git` has to be on your `PATH`; that is the only runtime requirement.

**Pre-built binary** (no Rust toolchain needed):

Download the archive for your platform from the
[Releases page](https://github.com/s4mux/gitview/releases), extract it, and
move the binary onto your `$PATH`:

```sh
# Linux / macOS
tar -xzf gitview_<version>_<platform>.tar.gz
mv gitview_<version>_<platform>/gitview ~/.local/bin/   # or anywhere on your PATH

# Windows — extract the .zip and move gitview.exe to a directory in %PATH%
```

Archives are published for Linux (x86-64 glibc, x86-64 static, arm64), macOS
(Intel and Apple silicon) and Windows (x86-64), alongside a `SHA256SUMS` file.

The macOS binaries are not signed or notarised, so Gatekeeper quarantines them
on download. Clear the flag once:

```sh
xattr -d com.apple.quarantine gitview
```

**From source** (requires Rust 1.88 or newer):

```sh
cargo build --release
cp target/release/gitview ~/.local/bin/   # or anywhere on your PATH
```

A binary built from a work tree names the commit it came from, so a
self-built one is always identifiable:

```sh
$ gitview --version
gitview 0.1.0 (a1b2c3d)        # or 0.1.0 (a1b2c3d-dirty)
```

## Use

```sh
gitview                       # the repository you are standing in
gitview ~/Projects/some-repo  # any path inside a work tree
gitview -n 5000               # load more history (default: 2000 commits)
gitview --order date          # strict reverse chronological order
gitview --no-mouse            # leave the terminal's text selection alone
gitview --no-highlight        # diffs in plain red and green
gitview --theme list          # available colour schemes
gitview --theme InspiredGitHub   # pick one, e.g. for a light terminal
gitview --tab-width 8         # columns a tab occupies (default: 4)
gitview --color 256           # force a colour depth (auto, 24bit, 256, 16)
```

### Keys

| Key | What it does |
| --- | --- |
| `j` / `k`, arrows | move within the focused pane |
| `Tab` / `Shift-Tab` | cycle graph, files, diff |
| `Enter` | graph: focus the file list; overview: enter the submodule |
| `Backspace` | leave a submodule, back to its parent |
| `Ctrl-d` / `Ctrl-u` | half page down / up |
| `PgDn` / `PgUp` | full page down / up |
| `g` / `G`, `Home` / `End` | first / last entry |
| `h` / `l` | scroll the diff sideways |
| `/`, then `n` / `N` | search subject, author, sha or ref; next / previous match |
| `w` | working tree and stashes; press again to go back |
| `s` | submodule overview |
| `f` | `git fetch --all --prune` |
| `o` | toggle topological and date order |
| `r` | reload from disk |
| `y` | copy the full sha to the clipboard |
| `H` | toggle syntax highlighting |
| `?` | key help |
| `q`, `Ctrl-c` | quit |

The mouse works too: click a commit or file to select it, wheel to scroll.

## The graph

Each commit gets a lane. A lane lives as long as it is waiting for a specific
commit; when that commit appears, the lane continues with its first parent and
new lanes open for any further parents. Junctions are not hand-picked glyphs:
every cell records which of its four sides carry a line, and that bitmask is
mapped onto a box-drawing character. That is why crossings like `├─┼─╮` come
out right instead of approximately right.

Markers: `●` a commit, `◆` a merge, `○` a root commit. Lane colours cycle, and
ref chips are colour-coded — the checked-out branch is filled, local branches
are green, remotes magenta, tags yellow.

Only Unicode box-drawing characters are used, so the graph renders the same in
iTerm2, Terminal.app, Windows Terminal, tmux and over SSH.

## Diffs

Diffs are syntax highlighted, with the syntax colours in the foreground and
added/removed shown as a background tint — the marker column keeps its green
or red so a diff still scans at a glance. The tint follows the theme's own
brightness, so light themes get light tints.

Highlighting is per line, from a fresh parser state. A diff shows fragments
without the file that precedes them, so carrying parser state across hunk
boundaries would be wrong anyway; the cost is that a block comment or string
opened further up the file is not recognised. `delta` makes the same trade.

The reason it is on by default is that it is free. Measured on a 538-line C++
file:

| | cost |
| --- | --- |
| loading 75 grammars and 7 themes, once at startup | 1.0 ms |
| first use of a grammar (lazy regex compilation) | 20 ms |
| full-screen redraw, highlighting on | 0.97 ms |
| full-screen redraw, highlighting off | 0.20 ms |
| the `git show` that fetched the patch | 38 ms |

So highlighting adds under a millisecond to a redraw, against the ~38 ms
already spent getting the patch. There is no cache and no background thread
because at that scale there is nothing to hide. `H` or `--no-highlight` turns
it off, for taste rather than speed.

Lines longer than 1000 characters are passed through unhighlighted: on
generated or minified code the regex engine degrades by two orders of
magnitude (4 ms per line instead of 20 µs), and a 4 kB line is not something
anyone reads in a diff.

Tabs are expanded to spaces, because ratatui does not expand them and a
literal tab reaching the terminal shifts everything after it out of the pane.
Set the width with `--tab-width`.

### Colour depth

Theme colours are 24-bit, and not every terminal can show them, so they are
downsampled to whatever the terminal advertises: true colour as-is, otherwise
the nearest entry of the xterm 256-colour palette, otherwise the nearest of
the 16 ANSI colours — where the diff drops its background tint, because no
tint stays readable at that depth, and relies on the coloured marker column
instead.

Detection uses `COLORTERM`, which is the only trustworthy signal: Apple
Terminal reports `TERM=xterm-256color` but cannot render true colour, and it
does not ignore the sequence either — it reads `ESC[48;2;22;46;30m` as
separate SGR parameters, so `46` becomes "background cyan" and the whole diff
turns into a solid block. If your terminal supports true colour without
setting `COLORTERM`, pass `--color 24bit`.

## Working tree and stashes

Press `w` to inspect uncommitted changes. The file pane distinguishes staged,
unstaged and untracked changes and hides ignored files. If a file is both
staged and unstaged, select the corresponding row to see each diff separately.

The working tree is selected first, with stashes listed below it, newest first.
Select a stash to see its files and diffs (including untracked files saved with
`git stash -u` or `-a`). Use `Tab` to move between the list, files and diff,
`r` to reload after changing files externally, and `w` or `Esc` to return
to the graph. These views never stage files or change stashes.

## Submodules

`s` opens an overview: state, checked-out commit, branch, uncommitted entries
and the last commit of each submodule, nested ones indented under their parent.

| Marker | Meaning |
| --- | --- |
| `●` | checked-out commit matches what the superproject records |
| `◆` | moved — the submodule sits on a different commit |
| `○` | not initialised; run `git submodule update --init` |
| `✖` | conflict in the submodule entry |

`Enter` steps *into* the selected submodule: it becomes the repository, with
its own branch graph, commits, diffs and nested submodules. The title bar
tracks where you are, and `Backspace` takes you back out:

```
 gitview  webshop › lib/ui-kit  on main  1 commit
```

Stepping back out is instant — the parent's commit list, graph and scroll
position are kept, so you land on the commit you left from.

Reading the list is one `git` call and happens at startup; the per-submodule
details cost several calls each and are read the first time you open the
overview.

## Why it shells out to git

Every bit of data comes from the `git` binary rather than a Rust Git library.
That keeps `fetch` working with your SSH agent, keychain and credential
helpers — the usual sore point with libgit2 bindings — and relies only on
git's documented, stable output formats.

## Development

```sh
cargo test                    # unit tests plus rendered-UI tests
cargo clippy --all-targets

# Render one of your own repositories to stdout and eyeball it:
GITVIEW_TEST_REPO=~/Projects/some-repo \
  cargo test --test render real_repository -- --ignored --nocapture

# Check what actually reaches the terminal, which the buffer tests cannot see:
python3 scripts/ansi-check.py "256" "COLORTERM=,TERM=xterm-256color" \
  target/release/gitview /path/to/repo
```

## Platforms

Developed and used on macOS. Linux and Windows binaries are built and the unit
tests run on all three, but the integration tests — which construct fixture
repositories with `git submodule add` from a local path — only run on Linux and
macOS, so Windows is the least exercised of the three.

## License

[MIT](LICENSE) © Samuel Remy

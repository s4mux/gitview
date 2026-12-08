//! Drawing. All layout happens here; `App` only holds state.

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

use crate::app::{App, Pane, StatusKind, View};
use crate::git::changes::Layer;
use crate::git::diff::{DiffLine, LineKind};
use crate::git::log::{self, Commit, RefKind};
use crate::git::submodule::{State, Submodule};
use crate::graph::RowKind;
use crate::highlight::{Fragment, Highlighter};
use syntect::parsing::SyntaxReference;

/// Lane colours, cycled by lane index.
const LANES: [Color; 8] = [
    Color::Cyan,
    Color::Yellow,
    Color::Green,
    Color::Magenta,
    Color::Blue,
    Color::Red,
    Color::LightGreen,
    Color::LightMagenta,
];

/// Graph glyphs never take more than this many columns.
const MAX_GRAPH_WIDTH: usize = 40;
const AUTHOR_WIDTH: usize = 16;
const AGE_WIDTH: usize = 5;

fn lane_color(lane: usize) -> Color {
    LANES[lane % LANES.len()]
}

fn focused_border(focused: bool) -> Style {
    if focused {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default().fg(Color::DarkGray)
    }
}

/// Truncates to `width` display columns, appending an ellipsis when cut.
fn fit(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if text.width() <= width {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = ch.to_string().width();
        if used + w > width.saturating_sub(1) {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('\u{2026}'); // …
    out
}

/// `1 commit` but `2 commits`.
fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("{count} {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

fn pad_to(text: &str, width: usize) -> String {
    let w = text.width();
    if w >= width {
        text.to_string()
    } else {
        format!("{}{}", text, " ".repeat(width - w))
    }
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .split(frame.area());

    draw_title(frame, chunks[0], app);
    match app.view {
        View::Graph => draw_graph_view(frame, chunks[1], app),
        View::Changes => draw_changes_view(frame, chunks[1], app),
        View::Submodules => draw_submodule_view(frame, chunks[1], app),
    }
    draw_status(frame, chunks[2], app);

    if app.show_help {
        draw_help(frame, frame.area());
    }
}

fn draw_title(frame: &mut Frame, area: Rect, app: &App) {
    let mut spans = vec![
        Span::styled(
            " gitview ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ];

    // Breadcrumb: the repository gitview started on, then each submodule
    // entered from it. Only the innermost one is emphasised.
    let trail = app.trail();
    let last = trail.len() - 1;
    for (depth, part) in trail.iter().enumerate() {
        if depth > 0 {
            spans.push(Span::styled(
                " \u{203a} ",
                Style::default().fg(Color::DarkGray),
            ));
        }
        spans.push(Span::styled(
            *part,
            if depth == last {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::DarkGray)
            },
        ));
    }

    spans.push(Span::styled("  on ", Style::default().fg(Color::DarkGray)));
    spans.push(Span::styled(&app.head, Style::default().fg(Color::Green)));
    if app.dirty > 0 {
        spans.push(Span::styled(
            format!("  {} uncommitted", app.dirty),
            Style::default().fg(Color::Yellow),
        ));
    }
    spans.push(Span::styled(
        format!("  {}", plural(app.commits.len(), "commit")),
        Style::default().fg(Color::DarkGray),
    ));
    if app.has_submodules() {
        let out_of_sync = app
            .submodules
            .iter()
            .filter(|s| s.state != State::InSync)
            .count();
        let style = if out_of_sync > 0 {
            Style::default().fg(Color::Yellow)
        } else {
            Style::default().fg(Color::DarkGray)
        };
        spans.push(Span::styled(
            format!("  {}", plural(app.submodules.len(), "submodule")),
            style,
        ));
    }
    if app.view == View::Submodules {
        spans.push(Span::styled(
            "  [submodules]",
            Style::default().fg(Color::Cyan),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_graph_view(frame: &mut Frame, area: Rect, app: &mut App) {
    let chunks = Layout::vertical([
        Constraint::Percentage(55),
        Constraint::Length(2),
        Constraint::Fill(1),
    ])
    .split(area);

    draw_commits(frame, chunks[0], app);
    draw_commit_header(frame, chunks[1], app);

    let detail =
        Layout::horizontal([Constraint::Percentage(32), Constraint::Fill(1)]).split(chunks[2]);
    draw_files(frame, detail[0], app);
    draw_diff(frame, detail[1], app);
}

fn draw_changes_view(frame: &mut Frame, area: Rect, app: &mut App) {
    let rows = (app.stashes.len().saturating_add(3).min(8) as u16)
        .min(area.height / 2)
        .max(1);
    let chunks = Layout::vertical([Constraint::Length(rows), Constraint::Fill(1)]).split(area);
    let focused = app.pane == Pane::Commits;
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(focused_border(focused))
        .title(format!(" Local changes | Stashes ({}) ", app.stashes.len()));
    let inner = block.inner(chunks[0]);
    frame.render_widget(block, chunks[0]);
    app.areas.commits = inner;
    app.commit_rows_visible = inner.height as usize;
    app.ensure_change_visible();

    let lines: Vec<Line> = (app.changes_top..=app.stashes.len())
        .take(inner.height as usize)
        .map(|index| {
            let text = if index == 0 {
                "Working tree (uncommitted)".to_string()
            } else {
                let stash = &app.stashes[index - 1];
                format!("{}  {}", stash.reference, stash.message)
            };
            let mut line = Line::raw(fit(&text, inner.width as usize));
            if index == app.change_selected {
                line = line.style(
                    Style::default()
                        .bg(if focused {
                            Color::DarkGray
                        } else {
                            Color::Black
                        })
                        .add_modifier(Modifier::BOLD),
                );
            }
            line
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);

    let detail =
        Layout::horizontal([Constraint::Percentage(36), Constraint::Fill(1)]).split(chunks[1]);
    draw_files(frame, detail[0], app);
    draw_diff(frame, detail[1], app);
}

fn draw_commits(frame: &mut Frame, area: Rect, app: &mut App) {
    let focused = app.pane == Pane::Commits;
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(focused_border(focused))
        .title(Span::styled(
            " Graph ",
            Style::default().add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    app.areas.commits = inner;
    app.commit_rows_visible = inner.height as usize;
    app.ensure_commit_visible();

    if app.commits.is_empty() {
        frame.render_widget(
            Paragraph::new("no commits yet").style(Style::default().fg(Color::DarkGray)),
            inner,
        );
        return;
    }

    let graph_width = app.graph.width.min(MAX_GRAPH_WIDTH);
    let total = inner.width as usize;
    let selected_row = app.graph.row_of_commit.get(app.selected).copied();

    let mut lines: Vec<Line> = Vec::with_capacity(inner.height as usize);
    for row_index in app.top_row..(app.top_row + inner.height as usize) {
        let Some(row) = app.graph.rows.get(row_index) else {
            break;
        };
        let is_selected = Some(row_index) == selected_row;

        let mut spans: Vec<Span> = Vec::new();
        let mut used = 0;
        for cell in row.cells.iter().take(graph_width) {
            let style = Style::default().fg(lane_color(cell.lane));
            let style = if cell.marker.is_some() {
                style.add_modifier(Modifier::BOLD)
            } else {
                style
            };
            spans.push(Span::styled(cell.glyph().to_string(), style));
            used += 1;
        }
        while used < graph_width + 1 {
            spans.push(Span::raw(" "));
            used += 1;
        }

        if let RowKind::Commit(index) = row.kind {
            let commit = &app.commits[index];
            used += push_commit_spans(&mut spans, commit, app.now, total.saturating_sub(used));
        }

        // Pad the rest of the line so the selection highlight spans the pane.
        if used < total {
            spans.push(Span::raw(" ".repeat(total - used)));
        }

        let mut line = Line::from(spans);
        if is_selected {
            let bg = if focused {
                Color::DarkGray
            } else {
                Color::Black
            };
            line = line.style(Style::default().bg(bg).add_modifier(if focused {
                Modifier::BOLD
            } else {
                Modifier::empty()
            }));
        }
        lines.push(line);
    }

    frame.render_widget(Paragraph::new(lines), inner);
}

/// Appends sha, ref chips, subject and the right-aligned author/age columns.
/// Returns the number of columns consumed.
fn push_commit_spans(
    spans: &mut Vec<Span<'static>>,
    commit: &Commit,
    now: i64,
    available: usize,
) -> usize {
    if available == 0 {
        return 0;
    }
    let right_width = AUTHOR_WIDTH + 1 + AGE_WIDTH;
    let left_width = available.saturating_sub(right_width + 2);
    let mut used = 0;

    // Short sha.
    let sha = format!("{} ", commit.short());
    if sha.width() <= left_width {
        used += sha.width();
        spans.push(Span::styled(sha, Style::default().fg(Color::Yellow)));
    }

    // Ref chips: the checked-out branch gets a filled chip, everything else
    // is colour-coded by kind.
    for r in &commit.refs {
        let remaining = left_width.saturating_sub(used);
        if remaining < 6 {
            break;
        }
        let head_chip = Style::default()
            .fg(Color::Black)
            .bg(Color::Cyan)
            .add_modifier(Modifier::BOLD);
        let (text, style) = match r.kind {
            RefKind::Head => (format!(" {} ", r.name), head_chip),
            RefKind::Local if commit.is_head => (format!(" {} ", r.name), head_chip),
            RefKind::Local => (
                r.name.clone(),
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ),
            RefKind::Remote => (r.name.clone(), Style::default().fg(Color::Magenta)),
            RefKind::Tag => (
                format!("\u{2691}{}", r.name),
                Style::default().fg(Color::Yellow),
            ),
        };
        let text = fit(&text, remaining);
        used += text.width();
        spans.push(Span::styled(text, style));
        if used < left_width {
            spans.push(Span::raw(" "));
            used += 1;
        }
    }

    // Subject.
    let subject = fit(&commit.subject, left_width.saturating_sub(used));
    used += subject.width();
    spans.push(Span::raw(subject));

    // Right-aligned author and age.
    if available > used + right_width + 2 {
        let gap = available - used - right_width - 1;
        spans.push(Span::raw(" ".repeat(gap)));
        used += gap;

        let author = pad_to(&fit(&commit.author, AUTHOR_WIDTH), AUTHOR_WIDTH);
        used += author.width();
        spans.push(Span::styled(author, Style::default().fg(Color::DarkGray)));
        spans.push(Span::raw(" "));
        used += 1;

        let age = pad_to(&log::relative(commit.timestamp, now), AGE_WIDTH);
        used += age.width();
        spans.push(Span::styled(age, Style::default().fg(Color::DarkGray)));
    }

    used
}

fn draw_commit_header(frame: &mut Frame, area: Rect, app: &App) {
    let Some(commit) = app.selected_commit() else {
        frame.render_widget(Paragraph::new(""), area);
        return;
    };

    let first = Line::from(vec![
        Span::styled(
            format!(" {} ", commit.short()),
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(
            fit(&commit.subject, area.width as usize).to_string(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
    ]);

    let mut meta = vec![
        Span::styled(
            format!(" {} <{}>", commit.author, commit.email),
            Style::default().fg(Color::DarkGray),
        ),
        Span::styled(
            format!("  {}", commit.date),
            Style::default().fg(Color::DarkGray),
        ),
        Span::styled(
            format!("  ({} ago)", log::relative(commit.timestamp, app.now)),
            Style::default().fg(Color::DarkGray),
        ),
    ];
    if !commit.parents.is_empty() {
        let parents: Vec<String> = commit
            .parents
            .iter()
            .map(|p| p[..p.len().min(7)].to_string())
            .collect();
        meta.push(Span::styled(
            format!("  parents: {}", parents.join(" ")),
            Style::default().fg(Color::DarkGray),
        ));
    }

    frame.render_widget(Paragraph::new(vec![first, Line::from(meta)]), area);
}

fn draw_files(frame: &mut Frame, area: Rect, app: &mut App) {
    let focused = app.pane == Pane::Files;
    let mut title = format!(" Files ({}) ", app.files.len());
    if app.first_parent_only {
        title = format!(" Files ({}) vs first parent ", app.files.len());
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(focused_border(focused))
        .title(Span::styled(
            title,
            Style::default().add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    app.areas.files = inner;
    app.files_rows_visible = inner.height as usize;

    if app.files.is_empty() {
        let empty = if app.changes_error {
            "could not read changes"
        } else if app.view == View::Changes && app.change_selected == 0 {
            "working tree is clean"
        } else {
            "no file changes"
        };
        frame.render_widget(
            Paragraph::new(empty).style(Style::default().fg(Color::DarkGray)),
            inner,
        );
        return;
    }

    let width = inner.width as usize;
    let mut lines: Vec<Line> = Vec::new();
    for index in app.files_top..app.files.len().min(app.files_top + inner.height as usize) {
        let file = &app.files[index];
        let status_style = match file.status {
            'A' => Style::default().fg(Color::Green),
            'D' => Style::default().fg(Color::Red),
            'R' | 'C' => Style::default().fg(Color::Cyan),
            _ => Style::default().fg(Color::Yellow),
        };
        let layer = app.change_layers.get(index).copied();
        let prefix = match layer {
            Some(layer) => format!("[{}] {} ", layer.label(), file.status),
            None => format!("{} ", file.status),
        };
        let counts = if layer == Some(Layer::Untracked) {
            String::new()
        } else if file.binary {
            "bin".to_string()
        } else {
            format!("+{} -{}", file.added, file.deleted)
        };
        let name_width = width.saturating_sub(counts.width() + prefix.width() + 2);
        let name = fit(file.display_path(), name_width);
        let gap = width
            .saturating_sub(prefix.width() + name.width() + counts.width())
            .max(1);

        let mut spans = vec![
            Span::styled(prefix, status_style),
            Span::raw(name),
            Span::raw(" ".repeat(gap)),
        ];
        if file.binary {
            spans.push(Span::styled(counts, Style::default().fg(Color::DarkGray)));
        } else if !counts.is_empty() {
            spans.push(Span::styled(
                format!("+{}", file.added),
                Style::default().fg(Color::Green),
            ));
            spans.push(Span::raw(" "));
            spans.push(Span::styled(
                format!("-{}", file.deleted),
                Style::default().fg(Color::Red),
            ));
        }

        let mut line = Line::from(spans);
        if index == app.file_selected {
            line = line.style(
                Style::default()
                    .bg(if focused {
                        Color::DarkGray
                    } else {
                        Color::Black
                    })
                    .add_modifier(Modifier::BOLD),
            );
        }
        lines.push(line);
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_diff(frame: &mut Frame, area: Rect, app: &mut App) {
    let focused = app.pane == Pane::Diff;
    let mut title = match app.files.get(app.file_selected) {
        Some(file) => match &file.old_path {
            // Renames and copies are only legible with both paths.
            Some(old) => format!(
                " {} ({} from {}) ",
                fit(&file.path, 40),
                file.status_word(),
                fit(old, 40)
            ),
            None => format!(" {} ({}) ", fit(&file.path, 50), file.status_word()),
        },
        None => " Diff ".to_string(),
    };
    if let Some(layer) = app.change_layers.get(app.file_selected) {
        title = format!(" [{}]{}", layer.label(), title);
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(focused_border(focused))
        .title(Span::styled(
            title,
            Style::default().add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    app.areas.diff = inner;
    app.patch_rows_visible = inner.height as usize;

    if app.patch.is_empty() {
        frame.render_widget(
            Paragraph::new("no diff").style(Style::default().fg(Color::DarkGray)),
            inner,
        );
        return;
    }

    // Resolve the grammar once per redraw, not once per line.
    let syntax = app
        .files
        .get(app.file_selected)
        .and_then(|file| app.highlighter.syntax_for(&file.path));

    let width = inner.width as usize;
    let lines: Vec<Line> = app
        .patch
        .iter()
        .skip(app.patch_scroll)
        .take(inner.height as usize)
        .map(|line| {
            diff_line(
                line,
                syntax,
                &app.highlighter,
                app.patch_hscroll,
                width,
                app.tab_width,
            )
        })
        .collect();

    frame.render_widget(Paragraph::new(lines), inner);
}

fn diff_line(
    line: &DiffLine,
    syntax: Option<&SyntaxReference>,
    highlighter: &Highlighter,
    hscroll: usize,
    width: usize,
    tab_width: usize,
) -> Line<'static> {
    let text = expand_tabs(&line.text, tab_width);
    // `diff --git`, `index`, `@@` and friends are not source code.
    let structural = matches!(line.kind, LineKind::Meta | LineKind::Hunk);
    match syntax {
        Some(syntax) if !structural => {
            highlighted_diff_line(&text, line.kind, syntax, highlighter, hscroll, width)
        }
        _ => plain_diff_line(&text, line.kind, hscroll, width),
    }
}

/// The look without highlighting: the whole line in one colour.
fn plain_diff_line(text: &str, kind: LineKind, hscroll: usize, width: usize) -> Line<'static> {
    let style = match kind {
        LineKind::Meta => Style::default().fg(Color::DarkGray),
        LineKind::Hunk => Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
        LineKind::Added => Style::default().fg(Color::Green),
        LineKind::Removed => Style::default().fg(Color::Red),
        LineKind::Context => Style::default(),
    };
    let visible: String = text.chars().skip(hscroll).take(width).collect();
    Line::from(Span::styled(visible, style))
}

/// Syntax colours in the foreground, add/remove in the background — the marker
/// column keeps its green or red so the diff still scans at a glance.
fn highlighted_diff_line(
    text: &str,
    kind: LineKind,
    syntax: &SyntaxReference,
    highlighter: &Highlighter,
    hscroll: usize,
    width: usize,
) -> Line<'static> {
    // A 16-colour terminal gets no tint, so the marker carries the meaning.
    let (background, marker_color) = match kind {
        LineKind::Added => (highlighter.added_background(), Color::Green),
        LineKind::Removed => (highlighter.removed_background(), Color::Red),
        _ => (None, Color::DarkGray),
    };
    let base = match background {
        Some(bg) => Style::default().bg(bg),
        None => Style::default(),
    };

    let mut chars = text.chars();
    let marker = chars.next();
    let content: String = chars.collect();

    let mut spans: Vec<Span> = Vec::new();
    let mut used = 0;

    // The marker scrolls away with everything else.
    if hscroll == 0 {
        if let Some(marker) = marker {
            spans.push(Span::styled(
                marker.to_string(),
                base.fg(marker_color).add_modifier(Modifier::BOLD),
            ));
            used += 1;
        }
    }

    let content_skip = hscroll.saturating_sub(1);
    let room = width.saturating_sub(used);
    match highlighter.line(syntax, &content) {
        Some(fragments) => {
            let (mut coloured, consumed) = clip_fragments(&fragments, content_skip, room, base);
            spans.append(&mut coloured);
            used += consumed;
        }
        None => {
            // Too long to highlight; show it, just without colour.
            let visible: String = content.chars().skip(content_skip).take(room).collect();
            used += visible.width();
            spans.push(Span::styled(visible, base));
        }
    }

    // Carry the background to the edge so added and removed lines read as
    // blocks instead of ragged strips.
    if background.is_some() && used < width {
        spans.push(Span::styled(" ".repeat(width - used), base));
    }

    Line::from(spans)
}

/// Clips styled runs to a horizontal window, returning the columns used.
fn clip_fragments(
    fragments: &[Fragment],
    skip: usize,
    width: usize,
    base: Style,
) -> (Vec<Span<'static>>, usize) {
    let mut spans = Vec::new();
    let mut skipped = 0;
    let mut used = 0;

    for fragment in fragments {
        if used >= width {
            break;
        }
        let mut visible = String::new();
        for ch in fragment.text.chars() {
            if skipped < skip {
                skipped += 1;
                continue;
            }
            let w = ch.to_string().width().max(1);
            if used + w > width {
                break;
            }
            visible.push(ch);
            used += w;
        }
        if !visible.is_empty() {
            spans.push(Span::styled(visible, base.fg(fragment.color)));
        }
    }

    (spans, used)
}

/// Replaces tabs with spaces up to the next tab stop.
///
/// ratatui does not expand tabs: a literal `\t` reaches the terminal and moves
/// the cursor to its own tab stop, which shifts everything after it out of the
/// pane. Expanding here keeps indented code aligned.
fn expand_tabs(text: &str, tab_width: usize) -> String {
    if !text.contains('\t') {
        return text.to_string();
    }
    let stop = tab_width.max(1);
    let mut out = String::with_capacity(text.len() + stop);
    let mut column = 0;
    for ch in text.chars() {
        if ch == '\t' {
            let spaces = stop - (column % stop);
            out.push_str(&" ".repeat(spaces));
            column += spaces;
        } else {
            out.push(ch);
            column += ch.to_string().width().max(1);
        }
    }
    out
}

fn draw_submodule_view(frame: &mut Frame, area: Rect, app: &mut App) {
    let chunks = Layout::vertical([Constraint::Fill(1), Constraint::Length(7)]).split(area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(focused_border(true))
        .title(Span::styled(
            format!(" Submodules ({}) ", app.submodules.len()),
            Style::default().add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(chunks[0]);
    frame.render_widget(block, chunks[0]);

    app.areas.submodules = inner;
    app.submodule_rows_visible = inner.height as usize;

    if app.submodules.is_empty() {
        frame.render_widget(
            Paragraph::new("this repository has no submodules")
                .style(Style::default().fg(Color::DarkGray)),
            inner,
        );
    } else {
        let width = inner.width as usize;
        let mut lines: Vec<Line> = Vec::new();
        for index in app.submodules_top
            ..app
                .submodules
                .len()
                .min(app.submodules_top + inner.height as usize)
        {
            let sub = &app.submodules[index];
            let mut line = Line::from(submodule_spans(sub, width, app.now));
            if index == app.submodule_selected {
                line = line.style(
                    Style::default()
                        .bg(Color::DarkGray)
                        .add_modifier(Modifier::BOLD),
                );
            }
            lines.push(line);
        }
        frame.render_widget(Paragraph::new(lines), inner);
    }

    draw_submodule_detail(frame, chunks[1], app);
}

fn submodule_spans(sub: &Submodule, width: usize, now: i64) -> Vec<Span<'static>> {
    let (marker, marker_style) = match sub.state {
        State::InSync => ("\u{25cf}", Style::default().fg(Color::Green)),
        State::Moved => ("\u{25c6}", Style::default().fg(Color::Yellow)),
        State::Uninitialized => ("\u{25cb}", Style::default().fg(Color::DarkGray)),
        State::Conflict => ("\u{2716}", Style::default().fg(Color::Red)),
    };

    let indent = "  ".repeat(sub.depth);
    let path = format!("{indent}{}", sub.path);
    let path_width = 30usize.min(width / 3);
    let branch_width = 16;

    let mut spans = vec![
        Span::styled(format!(" {marker} "), marker_style),
        Span::styled(
            pad_to(&fit(&path, path_width), path_width),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(
            pad_to(sub.short_head(), 8),
            Style::default().fg(Color::Yellow),
        ),
        Span::styled(
            pad_to(&fit(&sub.branch, branch_width), branch_width),
            Style::default().fg(Color::Green),
        ),
    ];

    if sub.dirty > 0 {
        spans.push(Span::styled(
            pad_to(&format!("{} dirty", sub.dirty), 10),
            Style::default().fg(Color::Yellow),
        ));
    } else {
        spans.push(Span::raw(" ".repeat(10)));
    }

    let used: usize = spans.iter().map(|s| s.content.width()).sum();
    let age = if sub.timestamp == 0 {
        // Not initialised: there is no commit to date.
        String::new()
    } else {
        log::relative(sub.timestamp, now)
    };
    let subject_width = width.saturating_sub(used + age.width() + 2);
    let subject = fit(&sub.subject, subject_width);
    let gap = width
        .saturating_sub(used + subject.width() + age.width() + 1)
        .max(1);
    spans.push(Span::raw(pad_to(&subject, subject.width())));
    spans.push(Span::raw(" ".repeat(gap)));
    spans.push(Span::styled(age, Style::default().fg(Color::DarkGray)));
    spans
}

fn draw_submodule_detail(frame: &mut Frame, area: Rect, app: &App) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(" Details ");
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let Some(sub) = app.submodules.get(app.submodule_selected) else {
        return;
    };

    let label = |text: &str| Span::styled(pad_to(text, 10), Style::default().fg(Color::DarkGray));
    let lines = vec![
        Line::from(vec![label("path"), Span::raw(sub.path.clone())]),
        Line::from(vec![
            label("url"),
            Span::raw(if sub.url.is_empty() {
                "(not in .gitmodules)".to_string()
            } else {
                sub.url.clone()
            }),
        ]),
        Line::from(vec![
            label("state"),
            Span::styled(
                sub.state.label().to_string(),
                match sub.state {
                    State::InSync => Style::default().fg(Color::Green),
                    State::Moved => Style::default().fg(Color::Yellow),
                    State::Uninitialized => Style::default().fg(Color::DarkGray),
                    State::Conflict => Style::default().fg(Color::Red),
                },
            ),
            Span::raw(if sub.describe.is_empty() {
                String::new()
            } else {
                format!("   describe: {}", sub.describe)
            }),
        ]),
        Line::from(vec![
            label("commit"),
            Span::styled(sub.head.clone(), Style::default().fg(Color::Yellow)),
        ]),
        Line::from(vec![
            label("last"),
            if sub.subject.is_empty() {
                Span::styled(
                    "run `git submodule update --init` to populate".to_string(),
                    Style::default().fg(Color::DarkGray),
                )
            } else {
                Span::raw(format!("{}  by {}", sub.subject, sub.author))
            },
        ]),
    ];
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_status(frame: &mut Frame, area: Rect, app: &App) {
    if app.search.typing {
        let line = Line::from(vec![
            Span::styled("/", Style::default().fg(Color::Cyan)),
            Span::raw(app.search.query.clone()),
            Span::styled("\u{2588}", Style::default().fg(Color::Cyan)),
        ]);
        frame.render_widget(Paragraph::new(line), area);
        return;
    }

    let left = if app.status.is_visible() {
        let style = match app.status.kind {
            StatusKind::Info => Style::default().fg(Color::Cyan),
            StatusKind::Error => Style::default().fg(Color::Red),
        };
        Span::styled(format!(" {}", app.status.text), style)
    } else if app.view == View::Submodules {
        Span::styled(
            " j/k move   Enter enter   s graph   f fetch   r reload   ? help   q quit",
            Style::default().fg(Color::DarkGray),
        )
    } else if app.view == View::Changes {
        Span::styled(
            " j/k move   Tab pane   w/Esc graph   r reload   ? help   q quit",
            Style::default().fg(Color::DarkGray),
        )
    } else if app.is_nested() {
        Span::styled(
            " j/k move   Tab pane   Backspace leave submodule   w changes   s submodules   f fetch   ? help   q quit",
            Style::default().fg(Color::DarkGray),
        )
    } else {
        Span::styled(
            " j/k move   Tab pane   / search   w changes   s submodules   f fetch   y copy sha   ? help   q quit",
            Style::default().fg(Color::DarkGray),
        )
    };

    let right = match app.view {
        View::Changes => format!("{}/{} ", app.change_selected + 1, app.stashes.len() + 1),
        View::Submodules => format!(
            "{}/{} ",
            app.submodule_selected + 1,
            app.submodules.len().max(1)
        ),
        View::Graph => format!(
            "{}/{}  order:{}  {} ",
            app.selected + 1,
            app.commits.len().max(1),
            app.order.label(),
            if app.fetching { "fetching" } else { "" }
        ),
    };

    let total = area.width as usize;
    let gap = total
        .saturating_sub(left.content.width() + right.width())
        .max(1);
    let line = Line::from(vec![
        left,
        Span::raw(" ".repeat(gap)),
        Span::styled(right, Style::default().fg(Color::DarkGray)),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn draw_help(frame: &mut Frame, area: Rect) {
    let entries: &[(&str, &str)] = &[
        ("j / k, arrows", "move within the focused pane"),
        ("Tab / Shift-Tab", "cycle sources, files, diff"),
        ("Enter", "graph: focus the files; submodules: enter it"),
        ("Backspace", "leave a submodule, back to its parent"),
        ("Ctrl-d / Ctrl-u", "half page down / up"),
        ("PgDn / PgUp", "full page down / up"),
        ("Home / End, g / G", "jump to first / last entry"),
        ("h / l", "scroll the diff sideways"),
        ("/", "search subject, author, sha or ref"),
        ("n / N", "next / previous match"),
        ("w", "working tree and stashes"),
        ("s", "submodule overview"),
        ("f", "git fetch --all --prune"),
        ("o", "toggle topological and date order"),
        ("r", "reload from disk"),
        ("y", "copy the full sha to the clipboard"),
        ("H", "toggle syntax highlighting"),
        ("mouse", "click to select, wheel to scroll"),
        ("? ", "this help"),
        ("q / Ctrl-c", "quit"),
    ];

    let width = 56u16.min(area.width.saturating_sub(4));
    let height = (entries.len() as u16 + 4).min(area.height.saturating_sub(2));
    let popup = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };

    frame.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(Span::styled(
            " Keys ",
            Style::default().add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let lines: Vec<Line> = entries
        .iter()
        .map(|(keys, what)| {
            Line::from(vec![
                Span::styled(
                    pad_to(keys, 18),
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(*what),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_short_text() {
        assert_eq!(fit("abc", 10), "abc");
    }

    #[test]
    fn fit_truncates_with_ellipsis() {
        assert_eq!(fit("abcdefgh", 4), "abc\u{2026}");
    }

    #[test]
    fn fit_handles_zero_width() {
        assert_eq!(fit("abc", 0), "");
    }

    #[test]
    fn pad_to_fills_to_width() {
        assert_eq!(pad_to("ab", 4), "ab  ");
        assert_eq!(pad_to("abcd", 2), "abcd");
    }

    #[test]
    fn plural_agrees_with_the_count() {
        assert_eq!(plural(0, "commit"), "0 commits");
        assert_eq!(plural(1, "commit"), "1 commit");
        assert_eq!(plural(2, "submodule"), "2 submodules");
    }

    #[test]
    fn tabs_expand_to_the_next_stop() {
        // Column 0 is the diff marker, so a leading tab lands on column 4.
        assert_eq!(expand_tabs("+\tcode", 4), "+   code");
        assert_eq!(expand_tabs("+\tcode", 8), "+       code");
        // Two tabs from column 1 reach column 8.
        assert_eq!(expand_tabs(" \t\tdeep", 4), "        deep");
    }

    #[test]
    fn tab_free_text_is_untouched() {
        let text = "+    already spaces";
        assert_eq!(expand_tabs(text, 4), text);
    }

    #[test]
    fn a_zero_tab_width_does_not_divide_by_zero() {
        assert_eq!(expand_tabs("a\tb", 0), "a b", "a width of 0 behaves as 1");
    }

    #[test]
    fn lane_colors_cycle() {
        assert_eq!(lane_color(0), lane_color(LANES.len()));
    }
}

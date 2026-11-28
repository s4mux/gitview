//! Syntax highlighting for the diff pane.
//!
//! Every visible line is highlighted on its own, from a fresh parser state.
//! That is the compromise `delta` makes, and it is the right one here: a diff
//! shows fragments without the file that precedes them, so carrying parser
//! state across hunk boundaries would be wrong anyway. Highlighting only the
//! visible window costs well under a millisecond, which is why there is no
//! cache and no background thread — measured against the ~38 ms `git show`
//! already spends, it is noise.
//!
//! Lines longer than [`MAX_LINE`] are passed through untouched. On generated
//! or minified code the regex engine degrades by roughly two orders of
//! magnitude, and a 4 kB line is not something anyone reads in a diff anyway.

use anyhow::{bail, Result};
use ratatui::style::Color;
use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};

/// Lines above this length are not highlighted.
pub const MAX_LINE: usize = 1000;

pub const DEFAULT_THEME: &str = "base16-ocean.dark";

/// One styled run of characters within a line.
#[derive(Debug, Clone)]
pub struct Fragment {
    pub color: Color,
    pub text: String,
}

pub struct Highlighter {
    syntaxes: SyntaxSet,
    theme: Theme,
    enabled: bool,
    added_background: Color,
    removed_background: Color,
}

impl Highlighter {
    pub fn new(theme_name: &str, enabled: bool) -> Result<Self> {
        // The "nonewlines" set is the one for lines held without their
        // trailing newline, which is how the patch is stored.
        let syntaxes = SyntaxSet::load_defaults_nonewlines();
        let mut themes = ThemeSet::load_defaults();
        let Some(theme) = themes.themes.remove(theme_name) else {
            bail!(
                "unknown theme {theme_name:?} — available: {}",
                available_themes().join(", ")
            );
        };
        let (added_background, removed_background) = tints(&theme);
        Ok(Highlighter {
            syntaxes,
            theme,
            enabled,
            added_background,
            removed_background,
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Flips highlighting and reports the new state.
    pub fn toggle(&mut self) -> bool {
        self.enabled = !self.enabled;
        self.enabled
    }

    pub fn added_background(&self) -> Color {
        self.added_background
    }

    pub fn removed_background(&self) -> Color {
        self.removed_background
    }

    /// The grammar to use for a path, or `None` when highlighting is off.
    ///
    /// Resolve this once per redraw rather than once per line. Paths with no
    /// matching grammar fall back to plain text, so the diff still gets its
    /// added and removed backgrounds.
    pub fn syntax_for(&self, path: &str) -> Option<&SyntaxReference> {
        if !self.enabled {
            return None;
        }
        let path = std::path::Path::new(path);
        let by_extension = path
            .extension()
            .and_then(|e| e.to_str())
            .and_then(|e| self.syntaxes.find_syntax_by_extension(e));
        if let Some(syntax) = by_extension {
            return Some(syntax);
        }
        // Names like `Makefile` and `Dockerfile` are registered as extensions.
        let by_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| self.syntaxes.find_syntax_by_extension(n));
        Some(by_name.unwrap_or_else(|| self.syntaxes.find_syntax_plain_text()))
    }

    /// Styled runs for one line of source.
    ///
    /// Returns `None` when the line is too long to be worth highlighting, so
    /// the caller can fall back to a single plain span.
    pub fn line(&self, syntax: &SyntaxReference, text: &str) -> Option<Vec<Fragment>> {
        if text.len() > MAX_LINE {
            return None;
        }
        let mut highlighter = HighlightLines::new(syntax, &self.theme);
        let regions = highlighter.highlight_line(text, &self.syntaxes).ok()?;
        Some(
            regions
                .into_iter()
                .map(|(style, piece)| Fragment {
                    color: Color::Rgb(
                        style.foreground.r,
                        style.foreground.g,
                        style.foreground.b,
                    ),
                    text: piece.to_string(),
                })
                .collect(),
        )
    }
}

pub fn available_themes() -> Vec<String> {
    let mut names: Vec<String> = ThemeSet::load_defaults().themes.into_keys().collect();
    names.sort();
    names
}

/// Diff backgrounds that suit the theme's own background.
fn tints(theme: &Theme) -> (Color, Color) {
    let dark = theme
        .settings
        .background
        .map(|bg| luminance(bg.r, bg.g, bg.b) < 0.5)
        .unwrap_or(true);
    if dark {
        (Color::Rgb(22, 46, 30), Color::Rgb(60, 26, 28))
    } else {
        (Color::Rgb(214, 245, 220), Color::Rgb(253, 220, 220))
    }
}

fn luminance(r: u8, g: u8, b: u8) -> f32 {
    (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn highlighter() -> Highlighter {
        Highlighter::new(DEFAULT_THEME, true).expect("default theme must load")
    }

    #[test]
    fn unknown_themes_are_rejected_with_the_alternatives() {
        // `expect_err` would need Debug on a struct holding the whole syntax set.
        let err = match Highlighter::new("no-such-theme", true) {
            Ok(_) => panic!("a bogus theme must be rejected"),
            Err(err) => err.to_string(),
        };
        assert!(err.contains("unknown theme"));
        assert!(err.contains(DEFAULT_THEME), "the error lists real themes");
    }

    #[test]
    fn grammars_are_resolved_from_the_extension() {
        let h = highlighter();
        assert_eq!(h.syntax_for("src/main.rs").map(|s| s.name.as_str()), Some("Rust"));
        assert_eq!(h.syntax_for("a/b/thing.cpp").map(|s| s.name.as_str()), Some("C++"));
        assert_eq!(h.syntax_for("setup.py").map(|s| s.name.as_str()), Some("Python"));
    }

    #[test]
    fn unknown_extensions_fall_back_to_plain_text() {
        let h = highlighter();
        let syntax = h.syntax_for("data.unheardof").expect("falls back");
        assert_eq!(syntax.name, "Plain Text");
    }

    #[test]
    fn disabled_highlighting_resolves_no_grammar() {
        let h = Highlighter::new(DEFAULT_THEME, false).expect("theme must load");
        assert!(h.syntax_for("src/main.rs").is_none());
    }

    #[test]
    fn a_line_is_split_into_coloured_runs_without_losing_text() {
        let h = highlighter();
        let syntax = h.syntax_for("src/main.rs").expect("rust grammar");
        let source = "let answer = 42; // a comment";
        let fragments = h.line(syntax, source).expect("short line is highlighted");

        assert!(fragments.len() > 1, "more than one colour was used");
        let rejoined: String = fragments.iter().map(|f| f.text.as_str()).collect();
        assert_eq!(rejoined, source, "every character survives");
        let distinct: std::collections::HashSet<_> =
            fragments.iter().map(|f| format!("{:?}", f.color)).collect();
        assert!(distinct.len() > 1, "keyword and comment differ in colour");
    }

    #[test]
    fn pathological_lines_are_left_alone() {
        let h = highlighter();
        let syntax = h.syntax_for("generated.cpp").expect("cpp grammar");
        let long = "x".repeat(MAX_LINE + 1);
        assert!(
            h.line(syntax, &long).is_none(),
            "a {}-char line must not be highlighted",
            long.len()
        );
        let short = "x".repeat(MAX_LINE);
        assert!(h.line(syntax, &short).is_some(), "the cap is inclusive");
    }

    #[test]
    fn tints_follow_the_theme_brightness() {
        let themes = ThemeSet::load_defaults();
        let (dark_added, _) = tints(&themes.themes["base16-ocean.dark"]);
        let (light_added, _) = tints(&themes.themes["InspiredGitHub"]);
        assert_ne!(dark_added, light_added, "light themes get light tints");
    }

    #[test]
    fn toggling_turns_highlighting_off_and_on() {
        let mut h = highlighter();
        assert!(h.enabled());
        assert!(!h.toggle());
        assert!(h.syntax_for("src/main.rs").is_none());
        assert!(h.toggle());
        assert!(h.syntax_for("src/main.rs").is_some());
    }
}

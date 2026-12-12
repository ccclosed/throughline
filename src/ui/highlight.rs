//! Syntax highlighting for diffs and code blocks via syntect.

use gpui::{Rgba, rgba};
use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::SyntaxSet;

pub struct Highlighter {
    syntaxes: SyntaxSet,
    theme: Theme,
}

impl Highlighter {
    pub fn new() -> Self {
        let syntaxes = SyntaxSet::load_defaults_newlines();
        let mut themes = ThemeSet::load_defaults();
        let theme = match themes.themes.remove("base16-ocean.dark") {
            Some(theme) => theme,
            None => themes
                .themes
                .into_values()
                .next()
                .expect("syntect ships default themes"),
        };
        Self { syntaxes, theme }
    }

    /// Highlights one line, returning colored text runs. Unknown extensions
    /// fall back to plain text; errors fall back to the default foreground.
    pub fn spans(&self, line: &str, extension: &str) -> Vec<(String, Rgba)> {
        if line.is_empty() {
            return Vec::new();
        }
        let syntax = self
            .syntaxes
            .find_syntax_by_extension(extension)
            .unwrap_or_else(|| self.syntaxes.find_syntax_plain_text());
        let mut highlighter = HighlightLines::new(syntax, &self.theme);
        match highlighter.highlight_line(line, &self.syntaxes) {
            Ok(runs) => runs
                .into_iter()
                .filter(|(_, text)| !text.is_empty())
                .map(|(style, text)| {
                    let color = style.foreground;
                    let alpha = if color.a == 0 { 255 } else { color.a };
                    let packed = ((color.r as u32) << 24)
                        | ((color.g as u32) << 16)
                        | ((color.b as u32) << 8)
                        | alpha as u32;
                    (text.to_string(), rgba(packed))
                })
                .collect(),
            Err(_) => vec![(line.to_string(), rgba(0xabb2bfff))],
        }
    }
}

impl Default for Highlighter {
    fn default() -> Self {
        Self::new()
    }
}

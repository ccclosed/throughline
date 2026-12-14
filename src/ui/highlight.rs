//! Syntax highlighting for diffs and code blocks via syntect.

use gpui::{HighlightStyle, StyledText, rgba};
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

    /// Keep each line as a single text element so it wraps as one unit.
    pub fn line(&self, line: &str, extension: &str) -> StyledText {
        let text = StyledText::new(line.to_owned());
        if line.is_empty() || line.len() > 4096 {
            return text;
        }
        let syntax = self
            .syntaxes
            .find_syntax_by_extension(extension)
            .unwrap_or_else(|| self.syntaxes.find_syntax_plain_text());
        let mut highlighter = HighlightLines::new(syntax, &self.theme);
        let Ok(runs) = highlighter.highlight_line(line, &self.syntaxes) else {
            return text;
        };
        let mut offset = 0;
        text.with_highlights(runs.into_iter().map(|(style, span)| {
            let start = offset;
            offset += span.len();
            let c = style.foreground;
            let color = rgba(u32::from_be_bytes([c.r, c.g, c.b, 255]));
            (
                start..offset,
                HighlightStyle {
                    color: Some(color.into()),
                    ..Default::default()
                },
            )
        }))
    }
}

impl Default for Highlighter {
    fn default() -> Self {
        Self::new()
    }
}

//! Pluggable trace parsers with format auto-detection.

pub mod claude;
pub mod codex;
pub mod common;
pub mod opencode;

use std::io::Read;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};

use crate::model::{Session, SessionSource};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParserId {
    ClaudeCode,
    OpenCode,
    Codex,
}

impl ParserId {
    pub fn label(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::OpenCode => "OpenCode",
            Self::Codex => "Codex CLI",
        }
    }

    pub fn source(self) -> SessionSource {
        match self {
            Self::ClaudeCode => SessionSource::ClaudeCode,
            Self::OpenCode => SessionSource::OpenCode,
            Self::Codex => SessionSource::Codex,
        }
    }

    pub const ALL: [ParserId; 3] = [Self::ClaudeCode, Self::OpenCode, Self::Codex];
}

/// A file, directory or database to parse, plus an optional session selector.
#[derive(Debug, Clone, Default)]
pub struct TraceSource {
    pub path: PathBuf,
    /// Session id/slug for stores that hold many sessions (OpenCode DB, JSON export).
    pub session_id: Option<String>,
}

impl TraceSource {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            session_id: None,
        }
    }

    pub fn with_session(mut self, id: impl Into<String>) -> Self {
        self.session_id = Some(id.into());
        self
    }

    /// First `limit` bytes of a file, or the heads of a few JSON files in a directory.
    pub fn sample(&self, limit: usize) -> std::io::Result<String> {
        if self.path.is_file() {
            let mut buf = Vec::with_capacity(limit.min(64 * 1024));
            std::fs::File::open(&self.path)?.take(limit as u64).read_to_end(&mut buf)?;
            return Ok(String::from_utf8_lossy(&buf).into_owned());
        }
        if self.path.is_dir() {
            let mut out = String::new();
            let mut files = common::find_files_with_ext(&self.path, "jsonl");
            files.extend(common::find_files_with_ext(&self.path, "json"));
            for file in files.into_iter().take(4) {
                if out.len() >= limit {
                    break;
                }
                if let Ok(f) = std::fs::File::open(&file) {
                    let mut buf = Vec::new();
                    let _ = f.take(16 * 1024).read_to_end(&mut buf);
                    out.push_str(&String::from_utf8_lossy(&buf));
                    out.push('\n');
                }
            }
            return Ok(out);
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("path does not exist: {}", self.path.display()),
        ))
    }
}

pub trait TraceParser: Send + Sync {
    fn id(&self) -> ParserId;
    /// Confidence in `0.0..=1.0` that this parser understands `source`.
    fn detect(&self, source: &TraceSource, sample: &str) -> f32;
    fn parse(&self, source: &TraceSource) -> Result<Session>;
}

pub struct ParserRegistry {
    parsers: Vec<Box<dyn TraceParser>>,
}

impl Default for ParserRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ParserRegistry {
    pub fn new() -> Self {
        Self {
            parsers: vec![
                Box::new(claude::ClaudeParser),
                Box::new(opencode::OpenCodeParser),
                Box::new(codex::CodexParser),
            ],
        }
    }

    pub fn parser(&self, id: ParserId) -> Option<&dyn TraceParser> {
        self.parsers
            .iter()
            .find(|p| p.id() == id)
            .map(|p| p.as_ref())
    }

    /// Picks the parser with the highest detection score.
    pub fn detect_id(&self, source: &TraceSource) -> Result<ParserId> {
        let sample = source.sample(64 * 1024).unwrap_or_default();
        let mut best: Option<(f32, ParserId)> = None;
        for parser in &self.parsers {
            let score = parser.detect(source, &sample);
            if score > 0.0 && best.is_none_or(|(b, _)| score > b) {
                best = Some((score, parser.id()));
            }
        }
        match best {
            Some((score, id)) => {
                if score < 0.2 {
                    bail!(
                        "low-confidence format match ({score:.2}) for {}; expected a Claude Code JSONL, OpenCode store or Codex JSONL file",
                        source.path.display()
                    );
                }
                Ok(id)
            }
            None => bail!(
                "could not detect trace format of {}; supported: Claude Code JSONL, OpenCode SQLite/JSON, Codex CLI JSONL",
                source.path.display()
            ),
        }
    }

    pub fn parse(&self, source: &TraceSource) -> Result<Session> {
        let id = self.detect_id(source)?;
        let parser = self
            .parser(id)
            .with_context(|| format!("no parser registered for {}", id.label()))?;
        let mut session = parser.parse(source)?;
        if session.source_path.is_none() {
            session.source_path = Some(source.path.clone());
        }
        Ok(session)
    }
}

/// Convenience wrapper around [`ParserRegistry::new`].
pub fn parse_path(path: impl Into<PathBuf>) -> Result<Session> {
    ParserRegistry::new().parse(&TraceSource::new(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: &str = r#"{"type":"user","sessionId":"s","uuid":"u","parentUuid":null,"isSidechain":false,"message":{"role":"user","content":"hi"},"timestamp":"2025-01-01T00:00:00Z"}"#;
    const CODEX: &str = r#"{"timestamp":"2025-01-01T00:00:00Z","type":"session_meta","payload":{"id":"s","cwd":"/tmp","originator":"codex_cli_rs"}}
{"timestamp":"2025-01-01T00:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]}}"#;
    const OPENCODE: &str = r#"{"id":"ses_1","projectID":"p","directory":"/tmp","title":"t","time":{"created":1735689600000,"updated":1735689601000}}
{"id":"msg_1","sessionID":"ses_1","role":"assistant","modelID":"m","providerID":"p","tokens":{"input":1,"output":2},"time":{"created":1735689600000}}"#;

    fn source(path: &str) -> TraceSource {
        TraceSource::new(path)
    }

    #[test]
    fn detects_each_format() {
        let registry = ParserRegistry::new();
        let claude = registry.parsers[0].detect(&source("/tmp/s.jsonl"), CLAUDE);
        assert!(claude > 0.5, "claude score {claude}");
        assert!(registry.parsers[2].detect(&source("/tmp/c.jsonl"), CODEX) > 0.5);
        assert!(registry.parsers[1].detect(&source("/tmp/o.json"), OPENCODE) > 0.5);
    }

    #[test]
    fn highest_score_wins_for_real_files() {
        let dir = tempfile::tempdir().unwrap();
        let claude = dir.path().join("claude.jsonl");
        std::fs::write(&claude, CLAUDE).unwrap();
        let registry = ParserRegistry::new();
        assert_eq!(registry.detect_id(&source(claude.to_str().unwrap())).unwrap(), ParserId::ClaudeCode);
        let codex = dir.path().join("codex.jsonl");
        std::fs::write(&codex, CODEX).unwrap();
        assert_eq!(registry.detect_id(&source(codex.to_str().unwrap())).unwrap(), ParserId::Codex);
    }

    #[test]
    fn unknown_format_errors() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mystery.txt");
        std::fs::write(&file, "hello world").unwrap();
        let err = ParserRegistry::new()
            .detect_id(&source(file.to_str().unwrap()))
            .unwrap_err();
        assert!(err.to_string().contains("could not detect"));
    }

    #[test]
    fn missing_path_errors() {
        let err = ParserRegistry::new()
            .detect_id(&source("/definitely/not/here.jsonl"))
            .unwrap_err();
        assert!(err.to_string().contains("could not detect"));
    }
}

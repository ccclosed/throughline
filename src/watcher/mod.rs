//! Live session watching.
//!
//! [`TraceWatcher`] wraps `notify` and coalesces bursts of filesystem events.
//! [`SessionStream`] runs parsing on a background thread and delivers whole
//! [`Session`] snapshots through a channel, so the UI thread only ever swaps an
//! entity - it never touches the disk or the JSONL.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};

use crate::model::Session;
use crate::parsers::{ParserRegistry, TraceSource};

#[derive(Debug, Clone, Default)]
pub struct WatchBatch {
    pub paths: Vec<PathBuf>,
}

/// A thin, debouncing wrapper around `notify`.
pub struct TraceWatcher {
    _watcher: notify::RecommendedWatcher,
    rx: Receiver<notify::Result<notify::Event>>,
    watched: PathBuf,
    debounce: Duration,
}

impl TraceWatcher {
    pub fn new(path: &Path, debounce: Duration) -> notify::Result<Self> {
        let (tx, rx) = channel();
        let mut watcher = notify::recommended_watcher(move |event| {
            let _ = tx.send(event);
        })?;
        if path.is_dir() {
            watcher.watch(path, RecursiveMode::Recursive)?;
        } else {
            // Editors replace files atomically; watching the parent catches that.
            if let Some(parent) = path.parent() {
                watcher.watch(parent, RecursiveMode::NonRecursive)?;
            }
            let _ = watcher.watch(path, RecursiveMode::NonRecursive);
        }
        Ok(Self {
            _watcher: watcher,
            rx,
            watched: path.to_path_buf(),
            debounce,
        })
    }

    pub fn watched_path(&self) -> &Path {
        &self.watched
    }

    /// Blocks up to `timeout` for the first event, then coalesces a burst.
    pub fn next_batch(&self, timeout: Duration) -> Option<WatchBatch> {
        let mut batch = WatchBatch::default();
        match self.rx.recv_timeout(timeout) {
            Ok(Ok(event)) => batch.paths.extend(event.paths),
            Ok(Err(err)) => {
                eprintln!("throughline: watch error: {err}");
                batch.paths.push(self.watched.clone());
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return None,
        }
        let deadline = Instant::now() + self.debounce;
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            match self.rx.recv_timeout(remaining) {
                Ok(Ok(event)) => batch.paths.extend(event.paths),
                Ok(Err(_)) => batch.paths.push(self.watched.clone()),
                Err(_) => break,
            }
        }
        batch.paths.sort();
        batch.paths.dedup();
        Some(batch)
    }

    /// Non-blocking variant for callers that already have their own timer.
    pub fn try_batch(&self) -> Option<WatchBatch> {
        self.next_batch(Duration::ZERO)
    }
}

/// Messages produced by [`SessionStream`].
#[derive(Debug)]
pub enum LoadUpdate {
    /// Parsing started (initial load or after a change).
    Loading,
    /// A full, consistent snapshot. The consumer should replace its state.
    Loaded(Box<Session>),
    /// Parsing failed; the previous snapshot is still valid.
    Failed(String),
}

/// Owns a background thread that parses `source`, then re-parses whenever the
/// filesystem reports a change (debounced).
pub struct SessionStream {
    updates: Receiver<LoadUpdate>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl SessionStream {
    pub fn spawn(source: TraceSource) -> Self {
        let (tx, updates) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let handle = thread::Builder::new()
            .name("throughline-loader".into())
            .spawn(move || {
                let registry = ParserRegistry::new();
                let load = |source: &TraceSource| {
                    let _ = tx.send(LoadUpdate::Loading);
                    match registry.parse(source) {
                        Ok(session) => {
                            let _ = tx.send(LoadUpdate::Loaded(Box::new(session)));
                        }
                        Err(err) => {
                            let _ = tx.send(LoadUpdate::Failed(err.to_string()));
                        }
                    }
                };
                load(&source);
                let watcher = match TraceWatcher::new(&source.path, Duration::from_millis(250)) {
                    Ok(watcher) => watcher,
                    Err(err) => {
                        let _ = tx.send(LoadUpdate::Failed(format!(
                            "cannot watch {}: {err}",
                            source.path.display()
                        )));
                        return;
                    }
                };
                while !thread_stop.load(Ordering::Relaxed) {
                    if watcher.next_batch(Duration::from_millis(400)).is_some() {
                        if thread_stop.load(Ordering::Relaxed) {
                            break;
                        }
                        load(&source);
                    }
                }
            })
            .ok();
        Self {
            updates,
            stop,
            handle,
        }
    }

    /// Waits for the next update (blocking).
    pub fn recv(&self) -> Option<LoadUpdate> {
        self.updates.recv().ok()
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Option<LoadUpdate> {
        self.updates.recv_timeout(timeout).ok()
    }

    /// Drains all queued updates without blocking.
    pub fn drain(&self) -> Vec<LoadUpdate> {
        self.updates.try_iter().collect()
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for SessionStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn watcher_sees_appends() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("session.jsonl");
        std::fs::write(&file, "{}\n").unwrap();
        let watcher = TraceWatcher::new(&file, Duration::from_millis(50)).unwrap();
        // Give inotify a moment to register the watch.
        std::thread::sleep(Duration::from_millis(100));
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(&file).unwrap();
        writeln!(f, "{{\"more\":true}}").unwrap();
        f.flush().unwrap();
        let batch = watcher.next_batch(Duration::from_secs(3));
        assert!(batch.is_some(), "expected a filesystem event");
    }

    #[test]
    fn stream_loads_a_claude_fixture() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("s.jsonl");
        std::fs::write(
            &file,
            r#"{"type":"user","sessionId":"s1","uuid":"u1","parentUuid":null,"message":{"role":"user","content":"hello"},"timestamp":"2025-01-01T00:00:00Z"}
"#,
        )
        .unwrap();
        let stream = SessionStream::spawn(TraceSource::new(&file));
        let mut loaded = None;
        for _ in 0..10 {
            match stream.recv_timeout(Duration::from_secs(3)) {
                Some(LoadUpdate::Loaded(session)) => {
                    loaded = Some(session);
                    break;
                }
                Some(_) => continue,
                None => break,
            }
        }
        let session = loaded.expect("session should load");
        assert_eq!(session.id, "s1");
        assert_eq!(session.step_count(), 1);
    }
}

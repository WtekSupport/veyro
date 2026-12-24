use std::sync::Mutex;
use std::time::{Duration, Instant};

const PARTIAL_THROTTLE: Duration = Duration::from_millis(80);

#[derive(Default)]
struct Inner {
    committed: String,
    hypothesis: String,
    trailing_chars: u32,
    last_partial_at: Option<Instant>,
}

pub struct StreamingInjectSession {
    inner: Mutex<Inner>,
}

impl Default for StreamingInjectSession {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamingInjectSession {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
        }
    }

    pub fn reset(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            *inner = Inner::default();
        }
    }

    pub fn display_text(&self) -> String {
        self.inner
            .lock()
            .map(|inner| format!("{}{}", inner.committed, inner.hypothesis))
            .unwrap_or_default()
    }

    pub fn trailing_char_count(&self) -> u32 {
        self.inner
            .lock()
            .map(|inner| inner.trailing_chars)
            .unwrap_or(0)
    }

    pub fn set_trailing_char_count(&self, chars: u32) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.trailing_chars = chars;
        }
    }

    /// Returns `(previous_trailing_chars, full_display_text)` when a partial should be injected.
    pub fn on_partial(&self, hypothesis: &str) -> Option<(u32, String)> {
        let mut inner = self.inner.lock().ok()?;
        let now = Instant::now();
        if let Some(last) = inner.last_partial_at {
            if now.duration_since(last) < PARTIAL_THROTTLE && inner.hypothesis == hypothesis {
                return None;
            }
        }
        inner.hypothesis = hypothesis.to_string();
        inner.last_partial_at = Some(now);
        let display = format!("{}{}", inner.committed, inner.hypothesis);
        let prev = inner.trailing_chars;
        inner.trailing_chars = display.chars().count() as u32;
        Some((prev, display))
    }

    /// Returns `(previous_trailing_chars, committed_text_after_final)` when final text should replace tail.
    pub fn on_final(&self, final_text: &str) -> Option<(u32, String)> {
        let mut inner = self.inner.lock().ok()?;
        let piece = final_text.trim();
        if piece.is_empty() {
            inner.hypothesis.clear();
            inner.last_partial_at = None;
            return None;
        }
        if !inner.committed.is_empty() && !inner.committed.ends_with(' ') {
            inner.committed.push(' ');
        }
        inner.committed.push_str(piece);
        inner.hypothesis.clear();
        inner.last_partial_at = None;
        let prev = inner.trailing_chars;
        let display = inner.committed.clone();
        inner.trailing_chars = display.chars().count() as u32;
        Some((prev, display))
    }

    pub fn committed_snapshot(&self) -> String {
        self.inner
            .lock()
            .map(|inner| inner.committed.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_then_final_updates_committed() {
        let session = StreamingInjectSession::new();
        let (_, display) = session.on_partial("hel").expect("partial");
        assert_eq!(display, "hel");
        let (_, display) = session.on_final("hello").expect("final");
        assert_eq!(display, "hello");
        assert_eq!(session.committed_snapshot(), "hello");
    }
}

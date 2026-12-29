//! A Server-Sent Events reader: lines in, `(event, data)` pairs out.

/// One dispatched event.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SseEvent {
    /// The `event:` field, empty when the server sent none.
    pub event: String,
    /// The `data:` lines joined with `\n`.
    pub data: String,
}

/// Collects lines until a blank line dispatches an event.
#[derive(Debug, Default)]
pub struct SseReader {
    event: String,
    data: String,
    has_data: bool,
}

impl SseReader {
    /// Feeds one line (without its line ending). Returns the event a blank line completes.
    pub fn line(&mut self, line: &str) -> Option<SseEvent> {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            return self.flush();
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "event" => self.event = value.to_string(),
            "data" => {
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(value);
                self.has_data = true;
            }
            _ => {}
        }
        None
    }

    /// Dispatches what is pending, for a stream that ends without a final blank line.
    pub fn flush(&mut self) -> Option<SseEvent> {
        if !self.has_data {
            self.event.clear();
            return None;
        }
        self.has_data = false;
        Some(SseEvent { event: std::mem::take(&mut self.event), data: std::mem::take(&mut self.data) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_data_lines_and_skips_comments() {
        let mut r = SseReader::default();
        assert_eq!(r.line(": keep-alive"), None);
        assert_eq!(r.line("event: delta"), None);
        assert_eq!(r.line("data: {\"a\":"), None);
        assert_eq!(r.line("data:1}\r"), None);
        let e = r.line("").unwrap_or_default();
        assert_eq!(e.event, "delta");
        assert_eq!(e.data, "{\"a\":\n1}");
        assert_eq!(r.line(""), None, "a second blank line dispatches nothing");
    }
}

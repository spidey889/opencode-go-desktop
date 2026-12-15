//! Incremental Server-Sent Events (SSE) parser.
//!
//! Feed it arbitrary byte chunks (a single byte, half a UTF-8 sequence, a CRLF
//! split across chunk boundaries, ...) and it returns complete events. The
//! parser is deliberately forgiving: comments, unknown fields, lines without a
//! colon, stray carriage returns and invalid UTF-8 never panic or abort the
//! stream.
//!
//! Reference: <https://html.spec.whatwg.org/multipage/server-sent-events.html>

/// A single dispatched SSE event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    /// Value of the `event:` field, if one was set for this event.
    pub event: Option<String>,
    /// Joined `data:` lines.
    pub data: String,
    /// Most recent `id:` field seen on the stream (sticky per SSE spec).
    pub id: Option<String>,
}

/// Stateful, chunk-safe SSE parser.
#[derive(Debug, Default)]
pub struct SseParser {
    buffer: Vec<u8>,
    data_lines: Vec<String>,
    event_type: Option<String>,
    last_event_id: Option<String>,
    /// The previous chunk ended with a CR line terminator that was already
    /// processed. If the next chunk starts with LF it is the second half of a
    /// split CRLF and must be ignored.
    pending_cr: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds raw bytes and returns every event completed by this chunk.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        if chunk.is_empty() {
            return Vec::new();
        }
        let mut start = 0usize;
        if self.pending_cr {
            self.pending_cr = false;
            if chunk[0] == b'\n' {
                start = 1;
            }
        }
        if start < chunk.len() {
            self.buffer.extend_from_slice(&chunk[start..]);
        }

        let mut events = Vec::new();
        let mut line_start = 0usize;
        let mut i = 0usize;

        while i < self.buffer.len() {
            match self.buffer[i] {
                b'\n' => {
                    let line = self.buffer[line_start..i].to_vec();
                    self.process_line_bytes(&line, &mut events);
                    i += 1;
                    line_start = i;
                }
                b'\r' => {
                    // A CR always terminates the current line, even when it is
                    // the last byte of the chunk: the line (possibly empty, which
                    // dispatches the event) is complete now. A following LF is
                    // remembered and skipped via `pending_cr`.
                    let line = self.buffer[line_start..i].to_vec();
                    self.process_line_bytes(&line, &mut events);
                    if i + 1 < self.buffer.len() {
                        if self.buffer[i + 1] == b'\n' {
                            i += 2;
                        } else {
                            i += 1;
                        }
                    } else {
                        self.pending_cr = true;
                        i += 1;
                    }
                    line_start = i;
                }
                _ => i += 1,
            }
        }

        if line_start > 0 {
            self.buffer.drain(..line_start);
        }
        events
    }

    /// Flushes any buffered line and pending event at end-of-stream.
    ///
    /// Dispatching a final event even without a trailing blank line makes the
    /// client tolerant of servers that close the stream right after the last
    /// `data:` line.
    pub fn finish(&mut self) -> Vec<SseEvent> {
        self.pending_cr = false;
        let mut events = Vec::new();
        if !self.buffer.is_empty() {
            let mut line = std::mem::take(&mut self.buffer);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            self.process_line_bytes(&line, &mut events);
        }
        self.dispatch(&mut events);
        events
    }

    fn process_line_bytes(&mut self, bytes: &[u8], events: &mut Vec<SseEvent>) {
        let line = String::from_utf8_lossy(bytes);
        let line = line.strip_prefix('\u{feff}').unwrap_or(&line);
        self.process_line(line, events);
    }

    fn process_line(&mut self, line: &str, events: &mut Vec<SseEvent>) {
        if line.is_empty() {
            self.dispatch(events);
            return;
        }
        if line.starts_with(':') {
            // Comment / keep-alive.
            return;
        }
        let (field, value) = match line.find(':') {
            Some(index) => (&line[..index], &line[index + 1..]),
            None => (line, ""),
        };
        // Per spec, exactly one leading space after the colon is ignored.
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "data" => self.data_lines.push(value.to_string()),
            "event" => self.event_type = Some(value.to_string()),
            "id" => {
                if !value.contains('\0') {
                    self.last_event_id = Some(value.to_string());
                }
            }
            "retry" => {
                // Reconnection delay is irrelevant for a POST stream; ignore it.
            }
            _ => {
                // Unknown field names are ignored.
            }
        }
    }

    fn dispatch(&mut self, events: &mut Vec<SseEvent>) {
        let event = self.event_type.take();
        if self.data_lines.is_empty() {
            return;
        }
        let data = std::mem::take(&mut self.data_lines).join("\n");
        events.push(SseEvent {
            event,
            data,
            id: self.last_event_id.clone(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_all(parser: &mut SseParser, input: &[u8], chunk_size: usize) -> Vec<SseEvent> {
        let mut events = Vec::new();
        for chunk in input.chunks(chunk_size.max(1)) {
            events.extend(parser.push(chunk));
        }
        events.extend(parser.finish());
        events
    }

    #[test]
    fn parses_single_event_with_blank_line() {
        let mut parser = SseParser::new();
        let events = parser.push(b"data: hello\n\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "hello");
        assert_eq!(events[0].event, None);
    }

    #[test]
    fn parses_multiple_events_from_one_chunk() {
        let mut parser = SseParser::new();
        let events = parser.push(b"data: one\n\ndata: two\n\ndata: three\n\n");
        let data: Vec<_> = events.iter().map(|e| e.data.as_str()).collect();
        assert_eq!(data, vec!["one", "two", "three"]);
    }

    #[test]
    fn handles_crlf_and_cr_line_endings() {
        for (name, input) in [
            ("lf", "data: a\n\ndata: b\n\n"),
            ("crlf", "data: a\r\n\r\ndata: b\r\n\r\n"),
            ("cr", "data: a\r\rdata: b\r\r"),
            ("mixed", "data: a\r\n\ndata: b\n\r\n"),
        ] {
            let mut parser = SseParser::new();
            let events = collect_all(&mut parser, input.as_bytes(), 64);
            let data: Vec<_> = events.iter().map(|e| e.data.as_str()).collect();
            assert_eq!(data, vec!["a", "b"], "line ending case: {name}");
        }
    }

    #[test]
    fn handles_crlf_split_across_chunks() {
        let mut parser = SseParser::new();
        let first = parser.push(b"data: split\r");
        assert!(first.is_empty(), "trailing CR must wait for a possible LF");
        let second = parser.push(b"\ndata: still-same-event\r\n\r\n");
        assert_eq!(second.len(), 1);
        // First chunk's "data: split" and the second chunk's data line belong to
        // the same event until the blank line dispatches it.
        assert_eq!(second[0].data, "split\nstill-same-event");

        let mut parser = SseParser::new();
        assert!(parser.push(b"data: done\r").is_empty());
        let events = parser.push(b"\r");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "done");
    }

    #[test]
    fn joins_multiline_data_and_ignores_comments_and_unknown_fields() {
        let mut parser = SseParser::new();
        let events = parser.push(
            b": keep-alive comment\nevent: message\nid: 42\nretry: 1000\nfoo: bar\ndata: line one\ndata:line two\n\n",
        );
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event.as_deref(), Some("message"));
        assert_eq!(events[0].id.as_deref(), Some("42"));
        assert_eq!(events[0].data, "line one\nline two");
    }

    #[test]
    fn strips_at_most_one_leading_space_after_colon() {
        let mut parser = SseParser::new();
        let events = parser.push(b"data:  two spaces\n\ndata:no space\n\n");
        assert_eq!(events[0].data, " two spaces");
        assert_eq!(events[1].data, "no space");
    }

    #[test]
    fn blank_lines_without_data_are_ignored_and_reset_event_type() {
        let mut parser = SseParser::new();
        let events = parser.push(b"event: ping\n\n: comment\n\ndata: real\n\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "real");
        assert_eq!(events[0].event, None);
    }

    #[test]
    fn splits_arbitrarily_and_handles_multibyte_utf8() {
        let input = "data: héllo 👋 世界\r\n\r\n: comment\r\ndata: second — line\r\ndata: more 🚀\r\n\r\n";
        let bytes = input.as_bytes();

        let mut whole = SseParser::new();
        let expected = collect_all(&mut whole, bytes, bytes.len());

        assert_eq!(expected.len(), 2);
        assert_eq!(expected[0].data, "héllo 👋 世界");
        assert_eq!(expected[1].data, "second — line\nmore 🚀");

        for chunk_size in 1..=bytes.len() {
            let mut parser = SseParser::new();
            let events = collect_all(&mut parser, bytes, chunk_size);
            assert_eq!(events, expected, "mismatch for chunk size {chunk_size}");
        }
    }

    #[test]
    fn tolerates_malformed_and_invalid_utf8_lines() {
        let mut parser = SseParser::new();
        let mut chunk = Vec::new();
        chunk.extend_from_slice(b"data: before\n");
        chunk.extend_from_slice(&[0xff, 0xfe, b'\n']);
        chunk.extend_from_slice(b"data\n"); // field with no colon -> empty data line
        chunk.extend_from_slice(b"data: after\n\n");
        let events = parser.push(&chunk);
        assert_eq!(events.len(), 1);
        // "data: before", "", "after"
        assert_eq!(events[0].data, "before\n\nafter");
    }

    #[test]
    fn strips_utf8_bom() {
        let mut parser = SseParser::new();
        let events = parser.push(b"\xEF\xBB\xBFdata: bom\n\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "bom");
    }

    #[test]
    fn finish_flushes_event_without_trailing_blank_line() {
        let mut parser = SseParser::new();
        let pushed = parser.push(b"data: first\n\ndata: last");
        assert_eq!(pushed.len(), 1);
        assert_eq!(pushed[0].data, "first");
        let events = parser.finish();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "last");
        assert!(parser.finish().is_empty());
    }

    #[test]
    fn finish_flushes_trailing_cr_line() {
        let mut parser = SseParser::new();
        assert!(parser.push(b"data: tail\r").is_empty());
        let events = parser.finish();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "tail");
    }

    #[test]
    fn empty_push_is_a_noop() {
        let mut parser = SseParser::new();
        assert!(parser.push(b"").is_empty());
        assert!(parser.finish().is_empty());
    }
}

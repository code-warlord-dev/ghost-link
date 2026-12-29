//! Incremental Server-Sent Events parser and streaming adapter.

use std::collections::VecDeque;

use reqwest::Response;

use crate::client::Scrubber;
use crate::error::OpencodeError;
use crate::types::ServerEvent;

/// Incremental SSE parser for the JSON event envelopes emitted by `GET /api/event`.
///
/// The parser accepts arbitrary byte chunk boundaries, LF/CRLF line endings,
/// comment lines (heartbeats), multi-line `data:` fields, and ignores unknown
/// fields such as `id:`, `retry:`, and `event:`. Each dispatched data payload
/// is parsed as a [`ServerEvent`]; unknown event types remain representable in
/// [`ServerEvent::kind`].
///
/// Call [`SseParser::finish`] at end of input to flush a trailing event that
/// arrived without a final blank line.
pub struct SseParser {
    buffer: Vec<u8>,
    data_lines: Vec<String>,
}

impl Default for SseParser {
    fn default() -> Self {
        Self::new()
    }
}

impl SseParser {
    /// Creates an empty parser.
    pub fn new() -> Self {
        Self {
            buffer: Vec::new(),
            data_lines: Vec::new(),
        }
    }

    /// Feeds a chunk of bytes and returns every event completed by that chunk.
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<ServerEvent>, OpencodeError> {
        self.buffer.extend_from_slice(chunk);
        let mut events = Vec::new();
        while let Some((line_end, terminator_len)) = find_line_end(&self.buffer) {
            let line_bytes = self.buffer[..line_end].to_vec();
            self.buffer.drain(..line_end + terminator_len);
            let line = std::str::from_utf8(&line_bytes).map_err(|_| {
                OpencodeError::InvalidResponse("SSE stream contained invalid UTF-8".to_owned())
            })?;
            if let Some(event) = self.process_line(line)? {
                events.push(event);
            }
        }
        Ok(events)
    }

    /// Flushes any buffered trailing line and pending data at end of input.
    pub fn finish(&mut self) -> Result<Vec<ServerEvent>, OpencodeError> {
        let mut events = Vec::new();
        if !self.buffer.is_empty() {
            let mut line_bytes = std::mem::take(&mut self.buffer);
            if line_bytes.last() == Some(&b'\r') {
                line_bytes.pop();
            }
            if !line_bytes.is_empty() {
                let line = std::str::from_utf8(&line_bytes).map_err(|_| {
                    OpencodeError::InvalidResponse("SSE stream contained invalid UTF-8".to_owned())
                })?;
                if let Some(event) = self.process_line(line)? {
                    events.push(event);
                }
            }
        }
        if !self.data_lines.is_empty() {
            let data = std::mem::take(&mut self.data_lines).join("\n");
            events.push(parse_event_data(&data)?);
        }
        Ok(events)
    }

    fn process_line(&mut self, line: &str) -> Result<Option<ServerEvent>, OpencodeError> {
        if line.is_empty() {
            if self.data_lines.is_empty() {
                return Ok(None);
            }
            let data = std::mem::take(&mut self.data_lines).join("\n");
            return parse_event_data(&data).map(Some);
        }
        if line.starts_with(':') {
            return Ok(None);
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        if field == "data" {
            self.data_lines.push(value.to_owned());
        }
        Ok(None)
    }
}

fn find_line_end(buffer: &[u8]) -> Option<(usize, usize)> {
    for (index, &byte) in buffer.iter().enumerate() {
        if byte == b'\n' {
            return Some((index, 1));
        }
        if byte == b'\r' {
            if index + 1 == buffer.len() {
                // Wait for the next chunk to distinguish CRLF from a lone CR.
                return None;
            }
            if buffer[index + 1] == b'\n' {
                return Some((index, 2));
            }
            return Some((index, 1));
        }
    }
    None
}

fn parse_event_data(data: &str) -> Result<ServerEvent, OpencodeError> {
    serde_json::from_str(data).map_err(|_| {
        OpencodeError::InvalidResponse(
            "SSE event data is not a valid ServerEvent JSON envelope".to_owned(),
        )
    })
}

/// Live server-sent event stream from `GET /api/event`.
///
/// The stream is volatile: OpenCode does not replay missed events, and this
/// adapter intentionally performs no automatic reconnect, backoff, or
/// reconciliation (Phase 2.3 owns that policy). Callers drop the stream on
/// error and decide how to reconnect and reconcile.
pub struct EventStream {
    response: Response,
    parser: SseParser,
    pending: VecDeque<ServerEvent>,
    scrubber: Scrubber,
    eof: bool,
}

impl EventStream {
    pub(crate) fn new(response: Response, scrubber: Scrubber) -> Self {
        Self {
            response,
            parser: SseParser::new(),
            pending: VecDeque::new(),
            scrubber,
            eof: false,
        }
    }

    /// Returns the next event, skipping comments/heartbeats.
    ///
    /// Returns `Ok(None)` at end of stream. Transport, UTF-8, or JSON framing
    /// errors are sanitized and returned as [`OpencodeError`]; no retry or
    /// replay happens internally.
    pub async fn next_event(&mut self) -> Result<Option<ServerEvent>, OpencodeError> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Ok(Some(event));
            }
            if self.eof {
                return Ok(None);
            }
            match self
                .response
                .chunk()
                .await
                .map_err(|error| self.scrubber.transport(error))?
            {
                Some(chunk) => {
                    let events = self.parser.push(&chunk)?;
                    self.pending.extend(events);
                }
                None => {
                    self.eof = true;
                    let events = self.parser.finish()?;
                    self.pending.extend(events);
                }
            }
        }
    }
}

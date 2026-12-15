//! Chat request validation, streaming event types and the SSE -> chat decoder.
//!
//! This module is pure: it performs no I/O and is fully covered by unit tests.

use serde::de::Error as DeError;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{map_stream_error_payload, sanitize_server_message, ApiError, KIND_STREAM};
use crate::sse::{SseEvent, SseParser};

pub const SESSION_PREFIX: &str = "ses_";
/// Shortest accepted session id (`ses_` + 4 characters).
pub const MIN_SESSION_LEN: usize = 8;
/// Longest accepted session id.
pub const MAX_SESSION_LEN: usize = 80;
const MAX_REQUEST_ID_LEN: usize = 80;
const MAX_MODEL_LEN: usize = 128;
const MAX_MESSAGES: usize = 400;
const MAX_TOTAL_CONTENT_BYTES: usize = 4 * 1024 * 1024;

/// Chat request sent from the frontend. Field names are camelCase; snake_case
/// aliases are accepted for compatibility, including when both naming styles
/// are present with the same value.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChatRequest {
    pub request_id: String,
    pub session_id: String,
    pub model: String,
    pub messages: Vec<ChatMessage>,
}

impl<'de> Deserialize<'de> for ChatRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        let object = value
            .as_object()
            .ok_or_else(|| D::Error::custom("expected a chat request object"))?;

        let pick = |camel: &'static str, snake: &'static str| -> Result<String, D::Error> {
            match (object.get(camel), object.get(snake)) {
                (Some(a), Some(b)) if a != b => Err(D::Error::custom(format!(
                    "conflicting values for `{camel}` and `{snake}`"
                ))),
                (Some(a), _) => serde_json::from_value(a.clone()).map_err(D::Error::custom),
                (None, Some(b)) => serde_json::from_value(b.clone()).map_err(D::Error::custom),
                (None, None) => Err(D::Error::missing_field(camel)),
            }
        };
        let request_id = pick("requestId", "request_id")?;
        let session_id = pick("sessionId", "session_id")?;
        let model = object
            .get("model")
            .ok_or_else(|| D::Error::missing_field("model"))
            .and_then(|v| serde_json::from_value(v.clone()).map_err(D::Error::custom))?;
        let messages = object
            .get("messages")
            .ok_or_else(|| D::Error::missing_field("messages"))
            .and_then(|v| serde_json::from_value(v.clone()).map_err(D::Error::custom))?;

        Ok(ChatRequest {
            request_id,
            session_id,
            model,
            messages,
        })
    }
}

/// A plain text chat turn. Only `user` and `assistant` roles are accepted; the
/// app never sends tools, system prompts or agent payloads.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

/// Events emitted over the `Channel<StreamEvent>` while a response streams.
///
/// JSON shapes (agreed with the frontend):
/// * `{"type":"delta","content":"..."}`
/// * `{"type":"reasoning","content":"..."}`
/// * `{"type":"done"}`
/// * `{"type":"error","message":"..."}`
///
/// `error` events are followed by the `stream_chat` command rejecting with the
/// structured `ApiError` for the same failure.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum StreamEvent {
    Delta {
        content: String,
    },
    Reasoning {
        content: String,
    },
    Done,
    Error {
        message: String,
    },
}

/// Validated version of [`ChatRequest`] with a normalised model name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedChatRequest {
    pub request_id: String,
    pub session_id: String,
    pub model: String,
    pub messages: Vec<ChatMessage>,
}

fn is_safe_id_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
}

/// Validates the per-request cancellation key: 1-80 characters from
/// `[A-Za-z0-9_-]`.
pub fn validate_request_id(request_id: &str) -> Result<(), ApiError> {
    if request_id.is_empty() {
        return Err(ApiError::validation("Invalid request ID: it cannot be empty."));
    }
    if request_id.len() > MAX_REQUEST_ID_LEN {
        return Err(ApiError::validation(
            "Invalid request ID: it is too long.",
        ));
    }
    if !request_id.bytes().all(is_safe_id_byte) {
        return Err(ApiError::validation(
            "Invalid request ID: only letters, digits, '-' and '_' are allowed.",
        ));
    }
    Ok(())
}

/// Validates a conversation session id: the `ses_` prefix followed by 4-77
/// characters from `[A-Za-z0-9_-]` (total length 8-80).
///
/// The frontend generates `ses_` + 32 lowercase hex characters. Bounding the
/// length and character set prevents header injection and abusive values.
pub fn validate_session_id(session_id: &str) -> Result<(), ApiError> {
    if !session_id.starts_with(SESSION_PREFIX) {
        return Err(ApiError::validation(
            "Invalid session ID: expected the \"ses_\" prefix.",
        ));
    }
    if session_id.len() < MIN_SESSION_LEN || session_id.len() > MAX_SESSION_LEN {
        return Err(ApiError::validation(
            "Invalid session ID: length is out of bounds.",
        ));
    }
    let suffix = &session_id[SESSION_PREFIX.len()..];
    if !suffix.bytes().all(is_safe_id_byte) {
        return Err(ApiError::validation(
            "Invalid session ID: contains unsupported characters.",
        ));
    }
    Ok(())
}

/// Validates a model identifier and returns it trimmed.
pub fn validate_model(raw: &str) -> Result<String, ApiError> {
    if raw.chars().any(|c| c.is_control()) {
        return Err(ApiError::validation(
            "Invalid model ID: contains unsupported characters.",
        ));
    }
    let model = raw.trim();
    if model.is_empty() {
        return Err(ApiError::validation("Please select a model before sending."));
    }
    if model.len() > MAX_MODEL_LEN {
        return Err(ApiError::validation("Invalid model ID: it is too long."));
    }
    let allowed = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':' | b'/' | b'@' | b'+');
    if !model.bytes().all(allowed) {
        return Err(ApiError::validation(
            "Invalid model ID: contains unsupported characters.",
        ));
    }
    Ok(model.to_string())
}

/// Validates the message list: only `user`/`assistant` turns, non-empty
/// content, bounded size, and the final turn must be from the user.
pub fn validate_messages(messages: &[ChatMessage]) -> Result<Vec<ChatMessage>, ApiError> {
    if messages.is_empty() {
        return Err(ApiError::validation("There is nothing to send."));
    }
    if messages.len() > MAX_MESSAGES {
        return Err(ApiError::validation(
            "This conversation is too long to send. Start a new chat.",
        ));
    }
    let mut total_bytes = 0usize;
    let mut clean = Vec::with_capacity(messages.len());
    for (index, message) in messages.iter().enumerate() {
        if message.role != "user" && message.role != "assistant" {
            return Err(ApiError::validation(format!(
                "Invalid message role at position {}. Only user and assistant messages are supported.",
                index + 1
            )));
        }
        if message.content.trim().is_empty() {
            return Err(ApiError::validation(format!(
                "Message {} is empty.",
                index + 1
            )));
        }
        total_bytes = total_bytes.saturating_add(message.content.len());
        if total_bytes > MAX_TOTAL_CONTENT_BYTES {
            return Err(ApiError::validation(
                "This conversation is too large to send at once. Start a new chat.",
            ));
        }
        clean.push(message.clone());
    }
    if clean.last().map(|m| m.role.as_str()) != Some("user") {
        return Err(ApiError::validation(
            "The last message must be from the user.",
        ));
    }
    Ok(clean)
}

/// Validates a full chat request and returns a normalised copy.
pub fn validate_chat_request(request: &ChatRequest) -> Result<ValidatedChatRequest, ApiError> {
    validate_request_id(&request.request_id)?;
    validate_session_id(&request.session_id)?;
    let model = validate_model(&request.model)?;
    let messages = validate_messages(&request.messages)?;
    Ok(ValidatedChatRequest {
        request_id: request.request_id.clone(),
        session_id: request.session_id.clone(),
        model,
        messages,
    })
}

/// A semantic signal produced by [`ChatStreamDecoder`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamSignal {
    Content(String),
    Reasoning(String),
    Done { finish_reason: Option<String> },
    Error(ApiError),
}

/// Decodes an OpenAI-compatible chat completion SSE stream into
/// [`StreamSignal`]s.
///
/// Behaviour:
/// * `data: [DONE]` finishes the stream with `Done`.
/// * `choices[0].delta.content` becomes `Content`; `reasoning_content` (or
///   `reasoning`) becomes `Reasoning`.
/// * A stream that ends at EOF without `[DONE]` still finishes cleanly with
///   `Done` if any content, reasoning or `finish_reason` was seen. A stream
///   that ends with nothing at all yields a `stream_error`.
/// * Malformed JSON events and malformed SSE lines are skipped.
/// * Error payloads embedded in the stream (`{"error":{...}}`) become `Error`.
#[derive(Debug)]
pub struct ChatStreamDecoder {
    parser: SseParser,
    finished: bool,
    saw_finish_reason: bool,
    saw_output: bool,
    finish_reason: Option<String>,
    malformed_events: usize,
}

impl Default for ChatStreamDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatStreamDecoder {
    pub fn new() -> Self {
        Self {
            parser: SseParser::new(),
            finished: false,
            saw_finish_reason: false,
            saw_output: false,
            finish_reason: None,
            malformed_events: 0,
        }
    }

    /// Feeds raw response bytes and returns the signals produced by this chunk.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<StreamSignal> {
        if self.finished {
            return Vec::new();
        }
        let events = self.parser.push(chunk);
        self.handle_events(events)
    }

    /// Feeds an already-parsed JSON value (for non-streaming 2xx bodies).
    pub fn push_value(&mut self, value: &Value) -> Vec<StreamSignal> {
        if self.finished {
            return Vec::new();
        }
        let mut out = Vec::new();
        self.handle_value(value, &mut out);
        out
    }

    /// Finishes the stream at EOF, flushing buffered data and emitting a final
    /// `Done` or `Error`.
    pub fn finish(&mut self) -> Vec<StreamSignal> {
        if self.finished {
            return Vec::new();
        }
        let events = self.parser.finish();
        let mut out = self.handle_events(events);
        if self.finished {
            return out;
        }
        self.finished = true;
        if self.saw_output || self.saw_finish_reason {
            out.push(StreamSignal::Done {
                finish_reason: self.finish_reason.clone(),
            });
        } else {
            out.push(StreamSignal::Error(ApiError::new(
                KIND_STREAM,
                None,
                "The response stream ended before any content arrived. Please try again.",
            )));
        }
        out
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    pub fn malformed_events(&self) -> usize {
        self.malformed_events
    }

    pub fn finish_reason(&self) -> Option<&str> {
        self.finish_reason.as_deref()
    }

    fn handle_events(&mut self, events: Vec<SseEvent>) -> Vec<StreamSignal> {
        let mut out = Vec::new();
        for event in events {
            if self.finished {
                break;
            }
            self.handle_event(&event, &mut out);
        }
        out
    }

    fn handle_event(&mut self, event: &SseEvent, out: &mut Vec<StreamSignal>) {
        let data = event.data.trim();
        if data.is_empty() {
            return;
        }
        if data == "[DONE]" {
            self.finished = true;
            out.push(StreamSignal::Done {
                finish_reason: self.finish_reason.clone(),
            });
            return;
        }
        match serde_json::from_str::<Value>(data) {
            Ok(value) => self.handle_value(&value, out),
            Err(_) => {
                if event.event.as_deref() == Some("error") {
                    let cleaned = sanitize_server_message(data);
                    let message = if cleaned.is_empty() {
                        "OpenCode Go reported an error while generating the response.".to_string()
                    } else {
                        format!("OpenCode Go reported an error while generating the response: {cleaned}")
                    };
                    self.finished = true;
                    out.push(StreamSignal::Error(ApiError::new(KIND_STREAM, None, message)));
                } else {
                    self.malformed_events += 1;
                }
            }
        }
    }

    fn handle_value(&mut self, value: &Value, out: &mut Vec<StreamSignal>) {
        if self.finished {
            return;
        }
        // An error object can arrive in-band on an HTTP 200 stream.
        if let Some(error) = map_stream_error_payload(value) {
            self.finished = true;
            out.push(StreamSignal::Error(error));
            return;
        }
        let Some(choice) = value
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|choices| choices.first())
        else {
            // Usage-only or role-only chunks without choices are valid; ignore.
            return;
        };

        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            if !reason.is_empty() {
                self.saw_finish_reason = true;
                self.finish_reason = Some(reason.to_string());
            }
        }

        if let Some(delta) = choice.get("delta").and_then(Value::as_object) {
            self.emit_parts(delta, out);
        }
        // Fallback for non-streaming completions: choices[0].message.
        if let Some(message) = choice.get("message").and_then(Value::as_object) {
            self.emit_parts(message, out);
        }
        // Legacy completions shape: choices[0].text.
        if let Some(text) = choice.get("text").and_then(Value::as_str) {
            if !text.is_empty() {
                self.saw_output = true;
                out.push(StreamSignal::Content(text.to_string()));
            }
        }
    }

    fn emit_parts(&mut self, part: &Map<String, Value>, out: &mut Vec<StreamSignal>) {
        if let Some(reasoning) = extract_reasoning(part) {
            self.saw_output = true;
            out.push(StreamSignal::Reasoning(reasoning));
        }
        if let Some(content) = part.get("content").and_then(Value::as_str) {
            if !content.is_empty() {
                self.saw_output = true;
                out.push(StreamSignal::Content(content.to_string()));
            }
        }
    }
}

fn extract_reasoning(part: &Map<String, Value>) -> Option<String> {
    for key in ["reasoning_content", "reasoning"] {
        if let Some(text) = part.get(key).and_then(Value::as_str) {
            if !text.is_empty() {
                return Some(text.to_string());
            }
        }
    }
    None
}

/// Heuristic used only for 2xx responses that lack an `text/event-stream`
/// content type: does the body look like SSE framing rather than JSON?
pub fn looks_like_sse(text: &str) -> bool {
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return false;
    }
    text.lines().any(|line| {
        let line = line.trim_start_matches('\u{feff}');
        line.starts_with("data:")
            || line.starts_with("event:")
            || line.starts_with("id:")
            || line.starts_with("retry:")
            || line.starts_with(':')
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{
        KIND_FORBIDDEN, KIND_RATE_LIMITED, KIND_SERVER, KIND_UNAUTHORIZED,
    };

    fn decode_in_chunks(input: &[u8], chunk_size: usize) -> Vec<StreamSignal> {
        let mut decoder = ChatStreamDecoder::new();
        let mut signals = Vec::new();
        for chunk in input.chunks(chunk_size.max(1)) {
            signals.extend(decoder.push(chunk));
        }
        signals.extend(decoder.finish());
        signals
    }

    fn sse_body() -> String {
        [
            r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{"role":"assistant","reasoning_content":"Let me think"},"finish_reason":null}]}"#,
            "",
            r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{"reasoning":" more"},"finish_reason":null}]}"#,
            "",
            r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{"content":"Hello"},"finish_reason":null}]}"#,
            "",
            r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{"content":" world 👋"},"finish_reason":null}]}"#,
            "",
            r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
            "",
            r#"data: {"id":"chatcmpl-1","choices":[],"usage":{"prompt_tokens":10,"completion_tokens":4}}"#,
            "",
            "data: [DONE]",
            "",
            "",
        ]
        .join("\n")
    }

    #[test]
    fn decodes_content_reasoning_finish_and_done() {
        let signals = decode_in_chunks(sse_body().as_bytes(), 4096);
        assert_eq!(
            signals,
            vec![
                StreamSignal::Reasoning("Let me think".to_string()),
                StreamSignal::Reasoning(" more".to_string()),
                StreamSignal::Content("Hello".to_string()),
                StreamSignal::Content(" world 👋".to_string()),
                StreamSignal::Done {
                    finish_reason: Some("stop".to_string())
                },
            ]
        );
    }

    #[test]
    fn split_chunks_at_every_single_byte_give_identical_signals() {
        let body = sse_body().replace('\n', "\r\n");
        let bytes = body.as_bytes();
        let expected = decode_in_chunks(bytes, bytes.len());
        assert_eq!(expected.len(), 5);
        for chunk_size in 1..=bytes.len() {
            let signals = decode_in_chunks(bytes, chunk_size);
            assert_eq!(signals, expected, "mismatch at chunk size {chunk_size}");
        }
    }

    #[test]
    fn handles_crlf_comments_and_keepalives() {
        let body = ": keep-alive\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"A\"}}]}\r\n\r\n: ping\r\n\r\ndata: [DONE]\r\n\r\n";
        let signals = decode_in_chunks(body.as_bytes(), 3);
        assert_eq!(
            signals,
            vec![
                StreamSignal::Content("A".to_string()),
                StreamSignal::Done { finish_reason: None },
            ]
        );
    }

    #[test]
    fn skips_malformed_json_events_and_continues() {
        let body = "data: {not json}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: [DONE]\n\n";
        let mut decoder = ChatStreamDecoder::new();
        let mut signals = decoder.push(body.as_bytes());
        signals.extend(decoder.finish());
        assert_eq!(decoder.malformed_events(), 1);
        assert_eq!(
            signals,
            vec![
                StreamSignal::Content("ok".to_string()),
                StreamSignal::Done { finish_reason: None },
            ]
        );
    }

    #[test]
    fn decodes_multiline_data_fields_as_one_json_payload() {
        let body = "data: {\"choices\":[{\"delta\":\ndata: {\"content\":\"multi\"}}]}\n\ndata: [DONE]\n\n";
        let signals = decode_in_chunks(body.as_bytes(), 5);
        assert_eq!(
            signals,
            vec![
                StreamSignal::Content("multi".to_string()),
                StreamSignal::Done { finish_reason: None },
            ]
        );
    }

    #[test]
    fn stream_without_done_but_with_content_finishes_cleanly() {
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"},\"finish_reason\":null}]}\n\n";
        let signals = decode_in_chunks(body.as_bytes(), 7);
        assert_eq!(
            signals,
            vec![
                StreamSignal::Content("partial".to_string()),
                StreamSignal::Done { finish_reason: None },
            ]
        );
    }

    #[test]
    fn stream_without_done_but_with_finish_reason_finishes_cleanly() {
        let body = "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}";
        let signals = decode_in_chunks(body.as_bytes(), 4);
        assert_eq!(
            signals,
            vec![StreamSignal::Done {
                finish_reason: Some("length".to_string())
            }]
        );
    }

    #[test]
    fn empty_stream_without_done_is_a_stream_error() {
        let signals = decode_in_chunks(b"", 8);
        assert_eq!(signals.len(), 1);
        match &signals[0] {
            StreamSignal::Error(err) => {
                assert_eq!(err.kind, KIND_STREAM);
                assert!(err.message.contains("ended before any content"));
            }
            other => panic!("unexpected signal: {other:?}"),
        }
    }

    #[test]
    fn role_only_stream_without_done_is_a_stream_error() {
        let body = "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"},\"finish_reason\":null}]}\n\n";
        let signals = decode_in_chunks(body.as_bytes(), 16);
        assert!(matches!(&signals[..], [StreamSignal::Error(err)] if err.kind == KIND_STREAM));
    }

    #[test]
    fn events_after_done_are_ignored() {
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\ndata: [DONE]\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"b\"}}]}\n\n";
        let signals = decode_in_chunks(body.as_bytes(), 4096);
        assert_eq!(
            signals,
            vec![
                StreamSignal::Content("a".to_string()),
                StreamSignal::Done { finish_reason: None },
            ]
        );
    }

    #[test]
    fn in_stream_error_payload_ends_stream_with_error() {
        let body = r#"data: {"type":"error","error":{"type":"EntitlementError","message":"OpenCode Go subscription required."}}"#.to_string() + "\n\n";
        let signals = decode_in_chunks(body.as_bytes(), 11);
        assert_eq!(signals.len(), 1);
        match &signals[0] {
            StreamSignal::Error(err) => {
                assert_eq!(err.kind, KIND_FORBIDDEN);
                assert!(err.message.contains("subscription required"));
            }
            other => panic!("unexpected signal: {other:?}"),
        }
    }

    #[test]
    fn in_stream_rate_limit_error_is_classified() {
        let body = "data: {\"error\":{\"type\":\"rate_limit_exceeded\",\"message\":\"slow down\"}}\n\n";
        let signals = decode_in_chunks(body.as_bytes(), 4096);
        assert!(matches!(&signals[..], [StreamSignal::Error(err)] if err.kind == KIND_RATE_LIMITED));
    }

    #[test]
    fn in_stream_server_and_auth_errors_are_classified() {
        let server = "data: {\"error\":{\"type\":\"server_error\",\"message\":\"overloaded\"}}\n\n";
        assert!(matches!(
            &decode_in_chunks(server.as_bytes(), 4096)[..],
            [StreamSignal::Error(err)] if err.kind == KIND_SERVER
        ));
        let auth = "data: {\"error\":{\"type\":\"authentication_error\",\"message\":\"bad key\"}}\n\n";
        assert!(matches!(
            &decode_in_chunks(auth.as_bytes(), 4096)[..],
            [StreamSignal::Error(err)] if err.kind == KIND_UNAUTHORIZED
        ));
    }

    #[test]
    fn error_event_with_plain_text_is_surfaced() {
        let body = "event: error\ndata: upstream exploded\n\n";
        let signals = decode_in_chunks(body.as_bytes(), 4096);
        assert!(matches!(&signals[..], [StreamSignal::Error(err)] if err.kind == KIND_STREAM && err.message.contains("upstream exploded")));
    }

    #[test]
    fn non_stream_message_payload_is_supported() {
        let value: Value = serde_json::from_str(
            r#"{"id":"x","choices":[{"index":0,"message":{"role":"assistant","content":"Hi there","reasoning_content":"hmm"},"finish_reason":"stop"}]}"#,
        )
        .unwrap();
        let mut decoder = ChatStreamDecoder::new();
        let mut signals = decoder.push_value(&value);
        signals.extend(decoder.finish());
        assert_eq!(
            signals,
            vec![
                StreamSignal::Reasoning("hmm".to_string()),
                StreamSignal::Content("Hi there".to_string()),
                StreamSignal::Done {
                    finish_reason: Some("stop".to_string())
                },
            ]
        );
    }

    #[test]
    fn reasoning_aliases_are_both_supported() {
        let body = "data: {\"choices\":[{\"delta\":{\"reasoning\":\"r1\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"reasoning_content\":\"r2\"}}]}\n\ndata: [DONE]\n\n";
        let signals = decode_in_chunks(body.as_bytes(), 4096);
        assert_eq!(
            signals,
            vec![
                StreamSignal::Reasoning("r1".to_string()),
                StreamSignal::Reasoning("r2".to_string()),
                StreamSignal::Done { finish_reason: None },
            ]
        );
    }

    #[test]
    fn empty_content_deltas_are_not_emitted() {
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\ndata: [DONE]\n\n";
        let signals = decode_in_chunks(body.as_bytes(), 4096);
        assert_eq!(
            signals,
            vec![
                StreamSignal::Content("x".to_string()),
                StreamSignal::Done { finish_reason: None },
            ]
        );
    }

    #[test]
    fn looks_like_sse_distinguishes_json_from_sse() {
        assert!(looks_like_sse("data: {\"a\":1}\n\n"));
        assert!(looks_like_sse(": comment\ndata: x\n\n"));
        assert!(looks_like_sse("\u{feff}event: message\ndata: x\n\n"));
        assert!(!looks_like_sse("{\"error\":{\"message\":\"data: nope\"}}"));
        assert!(!looks_like_sse("  [1,2,3]"));
        assert!(!looks_like_sse("plain text"));
        assert!(!looks_like_sse(""));
    }

    #[test]
    fn stream_event_json_shapes() {
        let delta = serde_json::to_value(StreamEvent::Delta {
            content: "hi".to_string(),
        })
        .unwrap();
        assert_eq!(delta, serde_json::json!({"type":"delta","content":"hi"}));

        let reasoning = serde_json::to_value(StreamEvent::Reasoning {
            content: "hmm".to_string(),
        })
        .unwrap();
        assert_eq!(
            reasoning,
            serde_json::json!({"type":"reasoning","content":"hmm"})
        );

        let done = serde_json::to_value(StreamEvent::Done).unwrap();
        assert_eq!(done, serde_json::json!({"type":"done"}));

        let error = serde_json::to_value(StreamEvent::Error {
            message: "Something went wrong.".to_string(),
        })
        .unwrap();
        assert_eq!(
            error,
            serde_json::json!({"type":"error","message":"Something went wrong."})
        );

        // Only the documented keys are present.
        assert_eq!(delta.as_object().unwrap().len(), 2);
        assert_eq!(done.as_object().unwrap().len(), 1);
        assert_eq!(error.as_object().unwrap().len(), 2);
    }

    #[test]
    fn session_id_validation_accepts_generated_ids() {
        assert!(validate_session_id("ses_0123456789abcdef0123456789abcdef").is_ok());
        assert!(validate_session_id("ses_abcd").is_ok());
        assert!(validate_session_id("ses_A-b_1234").is_ok());
        let longest = format!("ses_{}", "a".repeat(MAX_SESSION_LEN - 4));
        assert!(validate_session_id(&longest).is_ok());
    }

    #[test]
    fn session_id_validation_rejects_unsafe_values() {
        let cases = [
            "",
            "ses_",
            "ses_abc",                               // too short
            "0123456789abcdef0123456789abcdef",      // missing prefix
            "SES_0123456789abcdef0123456789abcdef",  // wrong case
            "ses_0123456789abcdef0123456789abcde ",  // space
            "ses_0123456789abcdef0123456789abcde\n", // newline / header injection
            "ses_0123456789abcdef\r\nX-Evil: 1",     // CRLF injection
            "ses_0123/4567",                         // slash
            "ses_0123.4567",                         // dot
            "ses_é3456789",                          // non-ASCII
            "ses_0123456789abcdef0123456789abcdef_extra_trailing_characters_that_are_too_long_to_be_allowed",
        ];
        for case in cases {
            assert!(
                validate_session_id(case).is_err(),
                "expected rejection for {case:?}"
            );
        }
        let too_long = format!("ses_{}", "a".repeat(MAX_SESSION_LEN));
        assert!(validate_session_id(&too_long).is_err());
    }

    #[test]
    fn request_id_validation() {
        assert!(validate_request_id("req_123-abc").is_ok());
        assert!(validate_request_id("550e8400-e29b-41d4-a716-446655440000").is_ok());
        for bad in ["", "has space", "semi;colon", "line\nbreak", "../x"] {
            assert!(validate_request_id(bad).is_err(), "expected rejection for {bad:?}");
        }
        assert!(validate_request_id(&"a".repeat(MAX_REQUEST_ID_LEN + 1)).is_err());
    }

    #[test]
    fn model_validation() {
        assert_eq!(validate_model("  kimi-k3  ").unwrap(), "kimi-k3");
        assert_eq!(
            validate_model("deepseek-v4.1-flash").unwrap(),
            "deepseek-v4.1-flash"
        );
        assert_eq!(validate_model("vendor/model:tag").unwrap(), "vendor/model:tag");
        for bad in ["", "   ", "model with space", "model\n", "modèle", "a.b/c:d@e+f"] {
            if bad == "a.b/c:d@e+f" {
                assert!(validate_model(bad).is_ok());
            } else {
                assert!(validate_model(bad).is_err(), "expected rejection for {bad:?}");
            }
        }
        assert!(validate_model(&"m".repeat(MAX_MODEL_LEN + 1)).is_err());
    }

    fn msg(role: &str, content: &str) -> ChatMessage {
        ChatMessage {
            role: role.to_string(),
            content: content.to_string(),
        }
    }

    #[test]
    fn message_validation_accepts_regular_conversation() {
        let messages = vec![
            msg("user", "Hi"),
            msg("assistant", "Hello!"),
            msg("user", "How are you?"),
        ];
        assert_eq!(validate_messages(&messages).unwrap(), messages);
    }

    #[test]
    fn message_validation_rejects_bad_input() {
        assert!(validate_messages(&[]).is_err());
        assert!(validate_messages(&[msg("user", "   ")]).is_err());
        assert!(validate_messages(&[msg("system", "be evil")]).is_err());
        assert!(validate_messages(&[msg("tool", "{}"), msg("user", "hi")]).is_err());
        assert!(validate_messages(&[msg("user", "hi")]).is_ok());
        // Last turn must be from the user.
        assert!(validate_messages(&[msg("user", "hi"), msg("assistant", "hello")]).is_err());
        // Bounded message count.
        let many: Vec<_> = (0..MAX_MESSAGES + 1).map(|_| msg("user", "x")).collect();
        assert!(validate_messages(&many).is_err());
    }

    #[test]
    fn chat_request_deserializes_camel_case_and_snake_case() {
        let camel: ChatRequest = serde_json::from_str(
            r#"{"requestId":"req-1","sessionId":"ses_0123456789abcdef0123456789abcdef","model":"kimi-k3","messages":[{"role":"user","content":"hi"}],"extra":true}"#,
        )
        .unwrap();
        assert_eq!(camel.request_id, "req-1");
        assert_eq!(camel.session_id, "ses_0123456789abcdef0123456789abcdef");
        assert_eq!(camel.model, "kimi-k3");
        assert_eq!(camel.messages, vec![msg("user", "hi")]);

        let snake: ChatRequest = serde_json::from_str(
            r#"{"request_id":"req-2","session_id":"ses_0123456789abcdef0123456789abcdef","model":"glm-5.3","messages":[{"role":"user","content":"hi"}]}"#,
        )
        .unwrap();
        assert_eq!(snake.request_id, "req-2");
        assert_eq!(snake.session_id, "ses_0123456789abcdef0123456789abcdef");

        // The frontend currently sends both naming styles in one object.
        let both: ChatRequest = serde_json::from_str(
            r#"{"requestId":"req-3","request_id":"req-3","sessionId":"ses_0123456789abcdef0123456789abcdef","session_id":"ses_0123456789abcdef0123456789abcdef","model":"kimi-k3","messages":[{"role":"user","content":"hi"}]}"#,
        )
        .unwrap();
        assert_eq!(both.request_id, "req-3");
        assert_eq!(both.session_id, "ses_0123456789abcdef0123456789abcdef");

        let conflicting = serde_json::from_str::<ChatRequest>(
            r#"{"requestId":"req-3","request_id":"req-4","sessionId":"ses_0123456789abcdef0123456789abcdef","model":"kimi-k3","messages":[{"role":"user","content":"hi"}]}"#,
        );
        assert!(conflicting.is_err());
    }

    #[test]
    fn validate_chat_request_normalises_model() {
        let request = ChatRequest {
            request_id: "req-1".to_string(),
            session_id: "ses_0123456789abcdef0123456789abcdef".to_string(),
            model: "  glm-5.3 ".to_string(),
            messages: vec![msg("user", "hi")],
        };
        let validated = validate_chat_request(&request).unwrap();
        assert_eq!(validated.model, "glm-5.3");
        assert_eq!(validated.messages, vec![msg("user", "hi")]);
    }
}

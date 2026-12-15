//! OpenCode Go Desktop - Tauri v2 backend.
//!
//! Security boundary:
//! * Only the documented OpenCode Go endpoints under
//!   `https://opencode.ai/inference/go` are ever contacted.
//! * The API key lives in the OS keychain, is read only inside this Rust
//!   process, and is never returned to the webview or included in errors.
//! * Chat requests honestly identify the app via `User-Agent`
//!   (`opencode-go-desktop/<version>`) and send a per-conversation
//!   `x-opencode-session` header. No tools, system prompts or agent payloads
//!   are added by the backend.

pub mod catalog;
pub mod chat;
pub mod error;
pub mod keychain;
pub mod sse;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{HeaderMap, ACCEPT, CONTENT_TYPE, USER_AGENT};
use reqwest::Url;
use serde_json::{json, Value};
use tauri::ipc::Channel;
use tauri::State;
use tokio_util::sync::CancellationToken;

use catalog::{parse_models, parse_usage, ModelInfo, UsageResponse};
use chat::{
    looks_like_sse, validate_chat_request, ChatRequest, ChatStreamDecoder, StreamEvent,
    StreamSignal, ValidatedChatRequest,
};
use error::{
    map_http_error, map_reqwest_error, map_stream_error_payload, retry_after_from_headers,
    ApiError, KIND_INVALID_RESPONSE, KIND_KEYCHAIN, KIND_NO_KEY, KIND_STREAM,
};
use keychain::{keychain_clear_key, keychain_get_key, keychain_has_key, keychain_save_key};

/// Documented OpenCode Go API base. All network calls in this app are built
/// from this prefix; no other host is contacted by the backend.
pub const API_BASE: &str = "https://opencode.ai/inference/go";
pub const CHAT_URL: &str = "https://opencode.ai/inference/go/openai/v1/chat/completions";
pub const MODELS_URL: &str = "https://opencode.ai/inference/go/v1/models";
pub const USAGE_URL: &str = "https://opencode.ai/inference/go/v1/usage";

/// Honest application identifier sent as `User-Agent` (never an SDK or the
/// official OpenCode client name).
pub const USER_AGENT_VALUE: &str = concat!("opencode-go-desktop/", env!("CARGO_PKG_VERSION"));
/// Stable per-conversation session header requested by the Go docs.
pub const SESSION_HEADER: &str = "x-opencode-session";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Maximum time to wait for response headers after sending the chat request.
const RESPONSE_START_TIMEOUT: Duration = Duration::from_secs(60);
/// Maximum silence between two chunks of a streaming response.
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(90);
/// Timeout for the small metadata endpoints (models, usage).
const METADATA_TIMEOUT: Duration = Duration::from_secs(30);
/// Error bodies are read up to this many bytes and no further.
const ERROR_BODY_LIMIT: usize = 64 * 1024;
/// Models, usage and non-SSE success bodies are read up to this many bytes.
const RESPONSE_BODY_LIMIT: usize = 2 * 1024 * 1024;
/// Raw prefix kept to detect a JSON body sent with an SSE content type.
const RAW_SNIFF_LIMIT: usize = 8 * 1024;

/// Managed Tauri state: one shared HTTP client and the cancellation tokens of
/// in-flight chat requests keyed by `request_id`.
pub struct AppState {
    client: reqwest::Client,
    active: Arc<Mutex<HashMap<String, CancellationToken>>>,
}

impl AppState {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            client,
            active: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

fn lock_active(
    active: &Mutex<HashMap<String, CancellationToken>>,
) -> MutexGuard<'_, HashMap<String, CancellationToken>> {
    active.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Removes the cancellation token when the request finishes, errors, or is
/// dropped because the frontend went away.
struct ActiveRequestGuard {
    active: Arc<Mutex<HashMap<String, CancellationToken>>>,
    request_id: String,
}

impl Drop for ActiveRequestGuard {
    fn drop(&mut self) {
        let mut active = lock_active(&self.active);
        active.remove(&self.request_id);
    }
}

async fn load_key_from_keychain() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(keychain_get_key)
        .await
        .map_err(|err| format!("Keychain task failed: {err}"))?
}

// ---------------------------------------------------------------------------
// Keychain commands
// ---------------------------------------------------------------------------

/// Returns whether an OpenCode API key is stored in the OS keychain.
#[tauri::command]
async fn has_api_key() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(keychain_has_key)
        .await
        .map_err(|err| format!("Keychain task failed: {err}"))?
}

/// Validates, trims and saves an API key in the OS keychain. Never echoes the
/// key in any error message.
#[tauri::command]
async fn save_api_key(api_key: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || keychain_save_key(&api_key))
        .await
        .map_err(|err| format!("Keychain task failed: {err}"))?
}

/// Removes the saved API key from the OS keychain (idempotent).
#[tauri::command]
async fn clear_api_key() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(keychain_clear_key)
        .await
        .map_err(|err| format!("Keychain task failed: {err}"))?
}

// ---------------------------------------------------------------------------
// Metadata commands
// ---------------------------------------------------------------------------

/// Fetches the Go chat model catalog from `GET /inference/go/v1/models`.
///
/// The saved key is attached when available; the endpoint also serves the
/// public Go catalog without one.
#[tauri::command]
async fn fetch_models(state: State<'_, AppState>) -> Result<Vec<ModelInfo>, ApiError> {
    fetch_models_impl(&state.client).await
}

async fn fetch_models_impl(client: &reqwest::Client) -> Result<Vec<ModelInfo>, ApiError> {
    let key = load_key_from_keychain().await.ok().flatten();

    let mut builder = client
        .get(MODELS_URL)
        .header(USER_AGENT, USER_AGENT_VALUE)
        .header(ACCEPT, "application/json")
        .timeout(METADATA_TIMEOUT);
    if let Some(key) = key {
        builder = builder.bearer_auth(key);
    }

    let response = builder.send().await.map_err(|err| map_reqwest_error(&err))?;
    let status = response.status();
    let headers = response.headers().clone();

    let body = read_body_limited(
        response,
        RESPONSE_BODY_LIMIT,
        None,
        METADATA_TIMEOUT + Duration::from_secs(5),
    )
    .await?
    .unwrap_or_default();
    let text = String::from_utf8_lossy(&body);

    if !status.is_success() {
        return Err(map_http_error(
            status.as_u16(),
            retry_after_from_headers(&headers).as_deref(),
            &text,
        ));
    }

    parse_models(&text).map_err(|detail| {
        ApiError::new(
            KIND_INVALID_RESPONSE,
            Some(status.as_u16()),
            format!("OpenCode Go returned an unexpected model list ({detail})."),
        )
    })
}

/// Fetches Go usage limits from `GET /inference/go/v1/usage`.
#[tauri::command]
async fn fetch_usage(state: State<'_, AppState>) -> Result<UsageResponse, ApiError> {
    fetch_usage_impl(&state.client).await
}

async fn fetch_usage_impl(client: &reqwest::Client) -> Result<UsageResponse, ApiError> {
    let api_key = match load_key_from_keychain().await {
        Ok(Some(key)) => key,
        Ok(None) => {
            return Err(ApiError::new(
                KIND_NO_KEY,
                None,
                "No OpenCode API key is saved. Add your key in Settings to see Go usage.",
            ))
        }
        Err(message) => return Err(ApiError::new(KIND_KEYCHAIN, None, message)),
    };

    let response = client
        .get(USAGE_URL)
        .bearer_auth(api_key)
        .header(USER_AGENT, USER_AGENT_VALUE)
        .header(ACCEPT, "application/json")
        .timeout(METADATA_TIMEOUT)
        .send()
        .await
        .map_err(|err| map_reqwest_error(&err))?;
    let status = response.status();
    let headers = response.headers().clone();

    let body = read_body_limited(
        response,
        RESPONSE_BODY_LIMIT,
        None,
        METADATA_TIMEOUT + Duration::from_secs(5),
    )
    .await?
    .unwrap_or_default();
    let text = String::from_utf8_lossy(&body);

    if !status.is_success() {
        return Err(map_http_error(
            status.as_u16(),
            retry_after_from_headers(&headers).as_deref(),
            &text,
        ));
    }

    parse_usage(&text).map_err(|detail| {
        ApiError::new(
            KIND_INVALID_RESPONSE,
            Some(status.as_u16()),
            format!("OpenCode Go returned an unexpected usage response ({detail})."),
        )
    })
}

// ---------------------------------------------------------------------------
// Chat streaming
// ---------------------------------------------------------------------------

/// Streams a chat completion from the Go Chat Completions endpoint.
///
/// Emits `delta`, `reasoning`, `done` and (on failure) `error` events on
/// `on_event`. Failures also reject the command with a structured [`ApiError`].
/// Cancellation via [`cancel_chat`] stops the request promptly and resolves
/// with `Ok(())`; the caller keeps whatever partial content was already emitted.
#[tauri::command]
async fn stream_chat(
    request: ChatRequest,
    on_event: Channel<StreamEvent>,
    state: State<'_, AppState>,
) -> Result<(), ApiError> {
    let result = stream_chat_inner(request, &on_event, &state).await;
    if let Err(err) = &result {
        // Notify listeners on the channel, then reject with the structured error.
        let _ = on_event.send(StreamEvent::Error {
            message: err.message.clone(),
        });
    }
    result
}

/// Cancels an in-flight chat request by its `request_id`. Unknown ids are
/// ignored so completion/cancellation races are harmless.
#[tauri::command]
fn cancel_chat(request_id: String, state: State<'_, AppState>) -> Result<(), ApiError> {
    chat::validate_request_id(&request_id)?;
    let active = lock_active(&state.active);
    if let Some(token) = active.get(&request_id) {
        token.cancel();
    }
    Ok(())
}

fn build_chat_payload(validated: &ValidatedChatRequest) -> Value {
    let messages: Vec<Value> = validated
        .messages
        .iter()
        .map(|message| json!({ "role": message.role, "content": message.content }))
        .collect();
    json!({
        "model": validated.model,
        "messages": messages,
        "stream": true
    })
}

fn is_event_stream(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_ascii_lowercase().contains("text/event-stream"))
        .unwrap_or(false)
}

/// Reads at most `limit` bytes from a response body.
///
/// Returns `Ok(None)` if `token` fired before the body finished (only possible
/// when a token is supplied). A timeout produces a structured `timeout` error.
async fn read_body_limited(
    response: reqwest::Response,
    limit: usize,
    token: Option<&CancellationToken>,
    timeout: Duration,
) -> Result<Option<Vec<u8>>, ApiError> {
    let work = async {
        let mut stream = response.bytes_stream();
        let mut out: Vec<u8> = Vec::new();
        while out.len() < limit {
            match stream.next().await {
                Some(Ok(chunk)) => {
                    let remaining = limit - out.len();
                    let take = chunk.len().min(remaining);
                    out.extend_from_slice(&chunk[..take]);
                    if take < chunk.len() {
                        break;
                    }
                }
                Some(Err(err)) => return Err(map_reqwest_error(&err)),
                None => break,
            }
        }
        Ok::<Vec<u8>, ApiError>(out)
    };

    match token {
        Some(token) => {
            tokio::select! {
                biased;
                _ = token.cancelled() => Ok(None),
                result = tokio::time::timeout(timeout, work) => match result {
                    Ok(Ok(body)) => Ok(Some(body)),
                    Ok(Err(err)) => Err(err),
                    Err(_) => Err(ApiError::timeout(
                        "OpenCode Go took too long to respond. Please try again.",
                    )),
                }
            }
        }
        None => match tokio::time::timeout(timeout, work).await {
            Ok(Ok(body)) => Ok(Some(body)),
            Ok(Err(err)) => Err(err),
            Err(_) => Err(ApiError::timeout(
                "OpenCode Go took too long to respond. Please try again.",
            )),
        },
    }
}

async fn stream_chat_inner(
    request: ChatRequest,
    on_event: &Channel<StreamEvent>,
    state: &AppState,
) -> Result<(), ApiError> {
    let validated = validate_chat_request(&request)?;

    // Register the cancellation token before any await so an early cancel_chat
    // call always finds it.
    let token = CancellationToken::new();
    {
        let mut active = lock_active(&state.active);
        if active.contains_key(&validated.request_id) {
            return Err(ApiError::validation(
                "A chat request with this ID is already in progress.",
            ));
        }
        active.insert(validated.request_id.clone(), token.clone());
    }
    let _guard = ActiveRequestGuard {
        active: Arc::clone(&state.active),
        request_id: validated.request_id.clone(),
    };

    let api_key = match load_key_from_keychain().await {
        Ok(Some(key)) => key,
        Ok(None) => {
            return Err(ApiError::new(
                KIND_NO_KEY,
                None,
                "No OpenCode API key is saved. Add your key in Settings before chatting.",
            ))
        }
        Err(message) => return Err(ApiError::new(KIND_KEYCHAIN, None, message)),
    };
    if token.is_cancelled() {
        return Ok(());
    }

    // Explicit JSON body: only {model, messages, stream}. No tools, no system
    // prompt, no agent-specific fields.
    let payload = build_chat_payload(&validated);
    let builder = state
        .client
        .post(CHAT_URL)
        .bearer_auth(api_key)
        .header(CONTENT_TYPE, "application/json")
        .header(ACCEPT, "text/event-stream")
        .header(USER_AGENT, USER_AGENT_VALUE)
        .header(SESSION_HEADER, validated.session_id.as_str())
        .json(&payload);

    let response = tokio::select! {
        biased;
        _ = token.cancelled() => return Ok(()),
        result = tokio::time::timeout(RESPONSE_START_TIMEOUT, builder.send()) => match result {
            Ok(Ok(response)) => response,
            Ok(Err(err)) => return Err(map_reqwest_error(&err)),
            Err(_) => {
                return Err(ApiError::timeout(
                    "OpenCode Go did not respond in time. Check your connection and try again.",
                ))
            }
        }
    };

    let status = response.status();
    let headers = response.headers().clone();

    if !status.is_success() {
        let retry_after = retry_after_from_headers(&headers);
        let body = match read_body_limited(
            response,
            ERROR_BODY_LIMIT,
            Some(&token),
            Duration::from_secs(15),
        )
        .await
        {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Ok(()),
            // Even if reading the error body fails, report the HTTP failure.
            Err(_) => Vec::new(),
        };
        let text = String::from_utf8_lossy(&body);
        return Err(map_http_error(
            status.as_u16(),
            retry_after.as_deref(),
            &text,
        ));
    }

    if is_event_stream(&headers) {
        return stream_sse_response(response, on_event, token).await;
    }

    // 2xx without `text/event-stream`: might be a JSON error payload, a regular
    // JSON completion, or an SSE stream with a missing content type.
    let body = match read_body_limited(
        response,
        RESPONSE_BODY_LIMIT,
        Some(&token),
        STREAM_IDLE_TIMEOUT,
    )
    .await
    {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(()),
        Err(err) => return Err(err),
    };
    handle_non_sse_body(&body, on_event, &token)
}

enum Dispatch {
    Continue,
    Stop,
}

fn send_event(on_event: &Channel<StreamEvent>, event: StreamEvent) -> Dispatch {
    match on_event.send(event) {
        Ok(()) => Dispatch::Continue,
        // The webview or channel is gone; stop consuming the upstream stream.
        Err(_) => Dispatch::Stop,
    }
}

fn dispatch_signal(
    signal: StreamSignal,
    on_event: &Channel<StreamEvent>,
    token: &CancellationToken,
) -> Result<Dispatch, ApiError> {
    if token.is_cancelled() {
        return Ok(Dispatch::Stop);
    }
    match signal {
        StreamSignal::Content(content) => Ok(send_event(
            on_event,
            StreamEvent::Delta { content },
        )),
        StreamSignal::Reasoning(content) => Ok(send_event(
            on_event,
            StreamEvent::Reasoning { content },
        )),
        StreamSignal::Done { .. } => {
            let _ = on_event.send(StreamEvent::Done);
            Ok(Dispatch::Stop)
        }
        // Returning the error makes `stream_chat` emit an `error` event and
        // reject with the structured ApiError.
        StreamSignal::Error(err) => Err(err),
    }
}

fn drive_signals(
    signals: impl IntoIterator<Item = StreamSignal>,
    on_event: &Channel<StreamEvent>,
    token: &CancellationToken,
) -> Result<(), ApiError> {
    for signal in signals {
        if let Dispatch::Stop = dispatch_signal(signal, on_event, token)? {
            break;
        }
    }
    Ok(())
}

fn parse_json_object(bytes: &[u8]) -> Option<Value> {
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim().trim_start_matches('\u{feff}').trim_start();
    if !trimmed.starts_with('{') {
        return None;
    }
    let value: Value = serde_json::from_str(trimmed).ok()?;
    if value.is_object() {
        Some(value)
    } else {
        None
    }
}

/// Handles a non-streaming JSON body: error payloads become `Err`, regular
/// completions (`choices[0].message`) are emitted as deltas plus `done`.
fn emit_json_response(
    value: &Value,
    on_event: &Channel<StreamEvent>,
    token: &CancellationToken,
) -> Result<(), ApiError> {
    if token.is_cancelled() {
        return Ok(());
    }
    if let Some(err) = map_stream_error_payload(value) {
        return Err(err);
    }
    if value.get("choices").and_then(Value::as_array).is_none() {
        return Err(ApiError::invalid_response(
            "OpenCode Go returned an unexpected response. Please try again.",
        ));
    }
    let mut decoder = ChatStreamDecoder::new();
    let mut signals = decoder.push_value(value);
    signals.extend(decoder.finish());
    drive_signals(signals, on_event, token)
}

fn handle_non_sse_body(
    body: &[u8],
    on_event: &Channel<StreamEvent>,
    token: &CancellationToken,
) -> Result<(), ApiError> {
    if token.is_cancelled() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(body);
    let trimmed = text
        .trim()
        .trim_start_matches('\u{feff}')
        .trim_start();
    if trimmed.is_empty() {
        return Err(ApiError::new(
            KIND_STREAM,
            None,
            "OpenCode Go returned an empty response. Please try again.",
        ));
    }
    if looks_like_sse(trimmed) {
        let mut decoder = ChatStreamDecoder::new();
        let mut signals = decoder.push(body);
        signals.extend(decoder.finish());
        return drive_signals(signals, on_event, token);
    }
    let value: Value = serde_json::from_str(trimmed).map_err(|_| {
        ApiError::invalid_response(
            "OpenCode Go returned a response that couldn't be understood. Please try again.",
        )
    })?;
    emit_json_response(&value, on_event, token)
}

async fn stream_sse_response(
    response: reqwest::Response,
    on_event: &Channel<StreamEvent>,
    token: CancellationToken,
) -> Result<(), ApiError> {
    let mut stream = response.bytes_stream();
    let mut decoder = ChatStreamDecoder::new();
    let mut raw_prefix: Vec<u8> = Vec::new();
    let mut saw_progress = false;

    loop {
        if decoder.is_finished() {
            return Ok(());
        }
        let next = tokio::select! {
            biased;
            _ = token.cancelled() => return Ok(()),
            result = tokio::time::timeout(STREAM_IDLE_TIMEOUT, stream.next()) => match result {
                Ok(item) => item,
                Err(_) => {
                    return Err(ApiError::timeout(
                        "The response stalled: OpenCode Go stopped sending data. Please try again.",
                    ))
                }
            }
        };
        let Some(chunk_result) = next else {
            break;
        };
        let chunk = chunk_result.map_err(|err| map_reqwest_error(&err))?;

        if !saw_progress && raw_prefix.len() < RAW_SNIFF_LIMIT {
            let take = chunk.len().min(RAW_SNIFF_LIMIT - raw_prefix.len());
            raw_prefix.extend_from_slice(&chunk[..take]);
        }

        for signal in decoder.push(&chunk) {
            let progresses = !matches!(signal, StreamSignal::Error(_));
            match dispatch_signal(signal, on_event, &token)? {
                Dispatch::Continue => {
                    if progresses {
                        saw_progress = true;
                    }
                }
                Dispatch::Stop => return Ok(()),
            }
        }
    }

    // Connection closed without a [DONE] marker. `finish()` emits `done` when
    // content or a finish_reason was received, and a `stream_error` otherwise.
    for signal in decoder.finish() {
        match signal {
            StreamSignal::Error(err) => {
                // Tolerate a plain JSON body sent with an SSE content type.
                if !saw_progress && err.kind == KIND_STREAM {
                    if let Some(value) = parse_json_object(&raw_prefix) {
                        return emit_json_response(&value, on_event, &token);
                    }
                }
                return Err(err);
            }
            other => {
                saw_progress = true;
                match dispatch_signal(other, on_event, &token)? {
                    Dispatch::Continue => {}
                    Dispatch::Stop => return Ok(()),
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// External links
// ---------------------------------------------------------------------------

/// Validates that a URL is an https link on `opencode.ai` (or a subdomain),
/// without embedded credentials, before handing it to the OS browser.
pub fn validate_external_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let url = Url::parse(trimmed).map_err(|_| "That link isn't valid.".to_string())?;
    if url.scheme() != "https" {
        return Err("Only https links can be opened.".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Links containing credentials cannot be opened.".to_string());
    }
    let host = url
        .host_str()
        .ok_or_else(|| "That link isn't valid.".to_string())?
        .to_ascii_lowercase();
    if host != "opencode.ai" && !host.ends_with(".opencode.ai") {
        return Err("Only opencode.ai links can be opened from this app.".to_string());
    }
    Ok(url.to_string())
}

/// Opens an opencode.ai documentation or console link in the system browser.
#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    let url = validate_external_url(&url)?;
    open::that_detached(url)
        .map_err(|err| format!("Could not open the link in your browser: {err}"))
}

// ---------------------------------------------------------------------------
// App entry point
// ---------------------------------------------------------------------------

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState::new())
        .invoke_handler(tauri::generate_handler![
            has_api_key,
            save_api_key,
            clear_api_key,
            fetch_models,
            fetch_usage,
            stream_chat,
            cancel_chat,
            open_external_url
        ])
        .run(tauri::generate_context!())
        .expect("error while running OpenCode Go Desktop");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_request() -> ChatRequest {
        ChatRequest {
            request_id: "req-1".to_string(),
            session_id: "ses_0123456789abcdef0123456789abcdef".to_string(),
            model: "glm-5.3".to_string(),
            messages: vec![
                chat::ChatMessage {
                    role: "user".to_string(),
                    content: "Hello".to_string(),
                },
                chat::ChatMessage {
                    role: "assistant".to_string(),
                    content: "Hi!".to_string(),
                },
                chat::ChatMessage {
                    role: "user".to_string(),
                    content: "Explain SSE".to_string(),
                },
            ],
        }
    }

    #[test]
    fn endpoints_are_go_only() {
        assert_eq!(API_BASE, "https://opencode.ai/inference/go");
        assert_eq!(
            CHAT_URL,
            "https://opencode.ai/inference/go/openai/v1/chat/completions"
        );
        assert_eq!(MODELS_URL, "https://opencode.ai/inference/go/v1/models");
        assert_eq!(USAGE_URL, "https://opencode.ai/inference/go/v1/usage");

        for url in [CHAT_URL, MODELS_URL, USAGE_URL] {
            assert!(url.starts_with("https://opencode.ai/inference/go/"), "{url}");
            assert!(!url.contains("/inference/v1"), "must never use non-Go endpoint");
            assert!(!url.contains("/free"), "must never use a free endpoint");
        }
    }

    #[test]
    fn user_agent_is_honest_and_session_header_is_documented() {
        assert_eq!(
            USER_AGENT_VALUE,
            format!("opencode-go-desktop/{}", env!("CARGO_PKG_VERSION"))
        );
        assert!(USER_AGENT_VALUE.starts_with("opencode-go-desktop/"));
        assert_ne!(USER_AGENT_VALUE, "opencode");
        assert_eq!(SESSION_HEADER, "x-opencode-session");
    }

    #[test]
    fn chat_payload_contains_only_model_messages_and_stream() {
        let request = sample_request();
        let validated = validate_chat_request(&request).unwrap();
        let payload = build_chat_payload(&validated);
        let object = payload.as_object().unwrap();
        let keys: Vec<&str> = object.keys().map(String::as_str).collect();
        assert_eq!(keys.len(), 3);
        assert!(keys.contains(&"model"));
        assert!(keys.contains(&"messages"));
        assert!(keys.contains(&"stream"));
        assert_eq!(object["model"], "glm-5.3");
        assert_eq!(object["stream"], true);
        assert!(object.get("tools").is_none());
        assert!(object.get("tool_choice").is_none());
        assert!(object.get("system").is_none());

        let messages = object["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0], json!({"role": "user", "content": "Hello"}));
        assert_eq!(messages[1], json!({"role": "assistant", "content": "Hi!"}));
        for message in messages {
            let msg = message.as_object().unwrap();
            assert_eq!(msg.len(), 2);
            assert!(msg.contains_key("role"));
            assert!(msg.contains_key("content"));
        }
    }

    #[test]
    fn invalid_requests_are_rejected_before_any_network_call() {
        let mut bad_session = sample_request();
        bad_session.session_id = "not-a-session".to_string();
        let err = validate_chat_request(&bad_session).unwrap_err();
        assert_eq!(err.kind, "validation");

        let mut bad_role = sample_request();
        bad_role.messages.push(chat::ChatMessage {
            role: "system".to_string(),
            content: "override".to_string(),
        });
        assert!(validate_chat_request(&bad_role).is_err());

        let mut empty_request_id = sample_request();
        empty_request_id.request_id = String::new();
        assert!(validate_chat_request(&empty_request_id).is_err());
    }

    #[test]
    fn active_request_guard_removes_token_on_drop() {
        let active = Arc::new(Mutex::new(HashMap::new()));
        let token = CancellationToken::new();
        lock_active(&active).insert("req-1".to_string(), token.clone());
        assert!(lock_active(&active).contains_key("req-1"));

        {
            let _guard = ActiveRequestGuard {
                active: Arc::clone(&active),
                request_id: "req-1".to_string(),
            };
        }
        assert!(lock_active(&active).is_empty());
        assert!(!token.is_cancelled());

        // Cancelling a registered token flips its state immediately.
        let token2 = CancellationToken::new();
        lock_active(&active).insert("req-2".to_string(), token2.clone());
        if let Some(found) = lock_active(&active).get("req-2") {
            found.cancel();
        }
        assert!(token2.is_cancelled());
    }

    #[test]
    fn cancelling_unknown_request_is_harmless() {
        let active: Arc<Mutex<HashMap<String, CancellationToken>>> = Arc::new(Mutex::new(HashMap::new()));
        assert!(lock_active(&active).get("missing").is_none());
    }

    #[test]
    fn event_stream_content_type_detection() {
        let mut headers = HeaderMap::new();
        assert!(!is_event_stream(&headers));
        headers.insert(CONTENT_TYPE, "application/json".parse().unwrap());
        assert!(!is_event_stream(&headers));
        headers.insert(
            CONTENT_TYPE,
            "text/event-stream; charset=utf-8".parse().unwrap(),
        );
        assert!(is_event_stream(&headers));
        headers.insert(CONTENT_TYPE, "TEXT/EVENT-STREAM".parse().unwrap());
        assert!(is_event_stream(&headers));
    }

    #[test]
    fn parse_json_object_only_accepts_objects() {
        assert!(parse_json_object(br#"{"error":{"message":"x"}}"#).is_some());
        assert!(parse_json_object(b"\xEF\xBB\xBF  {\"a\":1}  ").is_some());
        assert!(parse_json_object(b"[1,2,3]").is_none());
        assert!(parse_json_object(b"not json").is_none());
        assert!(parse_json_object(b"").is_none());
    }

    #[test]
    fn external_urls_are_limited_to_opencode_ai_over_https() {
        assert_eq!(
            validate_external_url("https://opencode.ai/console/go").unwrap(),
            "https://opencode.ai/console/go"
        );
        assert!(validate_external_url("https://opencode.ai/docs/go/").is_ok());
        assert!(validate_external_url("https://console.opencode.ai/go").is_ok());

        for bad in [
            "http://opencode.ai/console/go",
            "javascript:alert(1)",
            "file:///C:/Windows/System32/calc.exe",
            "https://evil.example/opencode.ai",
            "https://opencode.ai.evil.example/",
            "https://opencode.ai@evil.example/",
            "https://user:pass@opencode.ai/console",
            "not a url",
            "",
        ] {
            assert!(
                validate_external_url(bad).is_err(),
                "expected rejection for {bad:?}"
            );
        }
    }

    #[test]
    fn models_and_usage_parsers_are_wired_from_catalog() {
        let models = parse_models(r#"{"data":[{"id":"glm-5.3","name":"GLM 5.3","type":"chat"}]}"#).unwrap();
        assert_eq!(models.len(), 1);
        let usage = parse_usage(r#"{"usage":{"rolling":{"status":"ok","percent":5}}}"#).unwrap();
        assert_eq!(usage.usage.rolling.unwrap().percent, Some(5.0));
    }
}

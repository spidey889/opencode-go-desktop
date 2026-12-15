//! Pure parsers for the documented OpenCode Go model list and usage endpoints.
//!
//! * Models: `GET https://opencode.ai/inference/go/v1/models` returns OpenAI's
//!   list shape: `{ "object": "list", "data": [ { "id": "...", "name": "...", "type": "chat", "limit": { "context": N }, ... } ] }`.
//! * Usage: `GET https://opencode.ai/inference/go/v1/usage` returns
//!   `{ "usage": { "rolling": {...}, "weekly": {...}, "monthly": {...} } }`
//!   where each meter has `status`, `percent` and `resetsAt`.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A chat-capable model from the Go catalog.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    /// Context window in tokens, when the endpoint reports `limit.context`.
    pub context: Option<u64>,
}

/// Parses the Go model list endpoint.
///
/// Non-chat entries (embeddings, images, videos, decision models) are skipped
/// when a `type` field is present. Entries without a `type` are kept. Missing
/// or blank `name` falls back to the id, duplicate ids are dropped, and an
/// empty `data` array yields an empty list (the frontend applies its fallback
/// list in that case).
pub fn parse_models(body: &str) -> Result<Vec<ModelInfo>, String> {
    let value: Value =
        serde_json::from_str(body).map_err(|err| format!("invalid JSON: {err}"))?;
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing \"data\" array".to_string())?;

    let mut seen = HashSet::new();
    let mut models = Vec::new();

    for item in data {
        let Some(object) = item.as_object() else {
            continue;
        };
        let Some(id) = object
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        if let Some(kind) = object.get("type").and_then(Value::as_str) {
            if !kind.trim().eq_ignore_ascii_case("chat") {
                continue;
            }
        }
        if !seen.insert(id.to_string()) {
            continue;
        }
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(id);
        let context = object
            .get("limit")
            .and_then(|limit| limit.get("context"))
            .and_then(Value::as_u64)
            .filter(|context| *context > 0);

        models.push(ModelInfo {
            id: id.to_string(),
            name: name.to_string(),
            context,
        });
    }

    Ok(models)
}

/// One usage meter from the Go usage endpoint.
///
/// All fields are optional so partial or future response shapes still render.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct UsageMeter {
    /// e.g. `"ok"` or `"rate-limited"`.
    pub status: Option<String>,
    /// Percentage used, clamped to 0..=100 when present.
    pub percent: Option<f64>,
    /// ISO 8601 reset timestamp.
    pub resets_at: Option<String>,
}

/// The three Go usage windows.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct UsageMeters {
    /// 5-hour rolling window.
    pub rolling: Option<UsageMeter>,
    /// Weekly window.
    pub weekly: Option<UsageMeter>,
    /// Monthly window.
    pub monthly: Option<UsageMeter>,
}

/// Response shape for the `fetch_usage` command.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct UsageResponse {
    pub usage: UsageMeters,
}

fn parse_percent(value: Option<&Value>) -> Option<f64> {
    let number = match value? {
        Value::Number(number) => number.as_f64()?,
        Value::String(text) => text.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    if number.is_finite() {
        Some(number.clamp(0.0, 100.0))
    } else {
        None
    }
}

fn parse_meter(value: Option<&Value>) -> Option<UsageMeter> {
    let object = value?.as_object()?;
    let status = object
        .get("status")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|status| !status.is_empty())
        .map(str::to_string);
    let percent = parse_percent(object.get("percent"));
    let resets_at = object
        .get("resetsAt")
        .or_else(|| object.get("resets_at"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|resets| !resets.is_empty())
        .map(str::to_string);
    Some(UsageMeter {
        status,
        percent,
        resets_at,
    })
}

/// Parses the Go usage endpoint leniently.
///
/// * Missing `usage`, `null` meters, or omitted meter fields become `None`.
/// * A bare `{ "rolling": ..., "weekly": ..., "monthly": ... }` object without
///   the `usage` wrapper is accepted too.
/// * `percent` may be a number or numeric string; values outside 0..=100 are
///   clamped and non-finite values are dropped.
/// * Invalid JSON or a non-object root is an error.
pub fn parse_usage(body: &str) -> Result<UsageResponse, String> {
    let value: Value =
        serde_json::from_str(body).map_err(|err| format!("invalid JSON: {err}"))?;
    let root = value
        .as_object()
        .ok_or_else(|| "response is not a JSON object".to_string())?;

    let wrapped = match root.get("usage") {
        Some(Value::Object(map)) => Some(map),
        Some(Value::Null) | None => None,
        Some(_) => return Err("\"usage\" is not an object".to_string()),
    };

    let has_bare_meters = root.contains_key("rolling")
        || root.contains_key("weekly")
        || root.contains_key("monthly");
    let source = wrapped.or_else(|| if has_bare_meters { Some(root) } else { None });

    let usage = match source {
        Some(map) => UsageMeters {
            rolling: parse_meter(map.get("rolling")),
            weekly: parse_meter(map.get("weekly")),
            monthly: parse_meter(map.get("monthly")),
        },
        None => UsageMeters::default(),
    };

    Ok(UsageResponse { usage })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_documented_models_shape_and_filters_non_chat() {
        let body = r#"{
            "object": "list",
            "data": [
                {"id": "kimi-k3", "object": "model", "name": "Kimi K3", "type": "chat", "limit": {"context": 256000, "output": 32000}},
                {"id": "glm-5.3", "object": "model", "type": "chat", "limit": {"context": 200000}},
                {"id": "no-name-model", "type": "chat"},
                {"id": "text-embedding-3-small", "type": "embedding"},
                {"id": "gpt-image-2.5-sunburst", "type": "image"},
                {"id": "jev-1.14", "type": "decision"},
                "not-an-object",
                {"id": "   ", "name": "Blank id"},
                {"name": "Missing id"}
            ]
        }"#;
        let models = parse_models(body).unwrap();
        assert_eq!(
            models,
            vec![
                ModelInfo {
                    id: "kimi-k3".to_string(),
                    name: "Kimi K3".to_string(),
                    context: Some(256000),
                },
                ModelInfo {
                    id: "glm-5.3".to_string(),
                    name: "glm-5.3".to_string(),
                    context: Some(200000),
                },
                ModelInfo {
                    id: "no-name-model".to_string(),
                    name: "no-name-model".to_string(),
                    context: None,
                },
            ]
        );
    }

    #[test]
    fn models_without_type_are_kept_and_duplicates_removed() {
        let body = r#"{"data":[
            {"id":"a","name":"A"},
            {"id":"a","name":"A duplicate"},
            {"id":"b","name":"  ","type":"chat"}
        ]}"#;
        let models = parse_models(body).unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "a");
        assert_eq!(models[1].id, "b");
        assert_eq!(models[1].name, "b");
    }

    #[test]
    fn models_name_equals_id_fallback_and_empty_list() {
        let body = r#"{"object":"list","data":[{"id":"minimax-m3","type":"chat","limit":{}}]}"#;
        let models = parse_models(body).unwrap();
        assert_eq!(models[0].name, "minimax-m3");
        assert_eq!(models[0].context, None);

        let empty = parse_models(r#"{"object":"list","data":[]}"#).unwrap();
        assert!(empty.is_empty());
    }

    #[test]
    fn models_bad_payloads_are_errors() {
        assert!(parse_models("not json").is_err());
        assert!(parse_models("{}").is_err());
        assert!(parse_models(r#"{"data":{}}"#).is_err());
        assert!(parse_models("[]").is_err());
    }

    #[test]
    fn parses_documented_usage_example() {
        let body = r#"{
            "usage": {
                "rolling": { "status": "ok", "percent": 30, "resetsAt": "2026-11-21T15:00:00.000Z" },
                "weekly": { "status": "rate-limited", "percent": 100, "resetsAt": "2026-11-23T00:00:00.000Z" },
                "monthly": { "status": "ok", "percent": 50, "resetsAt": "2026-12-01T00:00:00.000Z" }
            }
        }"#;
        let usage = parse_usage(body).unwrap();
        assert_eq!(
            usage.usage.rolling,
            Some(UsageMeter {
                status: Some("ok".to_string()),
                percent: Some(30.0),
                resets_at: Some("2026-11-21T15:00:00.000Z".to_string()),
            })
        );
        assert_eq!(usage.usage.weekly.as_ref().unwrap().status.as_deref(), Some("rate-limited"));
        assert_eq!(usage.usage.weekly.as_ref().unwrap().percent, Some(100.0));
        assert_eq!(usage.usage.monthly.as_ref().unwrap().percent, Some(50.0));
    }

    #[test]
    fn usage_tolerates_missing_fields_and_meters() {
        let body = r#"{"usage":{"rolling":{"percent":12},"weekly":null}}"#;
        let usage = parse_usage(body).unwrap();
        assert_eq!(
            usage.usage.rolling,
            Some(UsageMeter {
                status: None,
                percent: Some(12.0),
                resets_at: None,
            })
        );
        assert_eq!(usage.usage.weekly, None);
        assert_eq!(usage.usage.monthly, None);
    }

    #[test]
    fn usage_tolerates_empty_and_missing_wrapper() {
        for body in ["{}", r#"{"usage":null}"#, r#"{"usage":{}}"#] {
            let usage = parse_usage(body).unwrap();
            assert_eq!(usage.usage, UsageMeters::default());
        }

        let bare = parse_usage(
            r#"{"rolling":{"status":"ok","percent":"42.5","resets_at":"2026-12-01T00:00:00Z"}}"#,
        )
        .unwrap();
        let rolling = bare.usage.rolling.unwrap();
        assert_eq!(rolling.percent, Some(42.5));
        assert_eq!(rolling.resets_at.as_deref(), Some("2026-12-01T00:00:00Z"));
        assert_eq!(bare.usage.weekly, None);
        assert_eq!(bare.usage.monthly, None);
    }

    #[test]
    fn usage_clamps_percent_and_drops_invalid_values() {
        let usage = parse_usage(
            r#"{"usage":{
                "rolling":{"percent":150,"status":"ok"},
                "weekly":{"percent":-4},
                "monthly":{"percent":"nope","resetsAt":"2027-01-01T00:00:00Z"}
            }}"#,
        )
        .unwrap();
        assert_eq!(usage.usage.rolling.unwrap().percent, Some(100.0));
        assert_eq!(usage.usage.weekly.unwrap().percent, Some(0.0));
        let monthly = usage.usage.monthly.unwrap();
        assert_eq!(monthly.percent, None);
        assert_eq!(monthly.resets_at.as_deref(), Some("2027-01-01T00:00:00Z"));
        assert_eq!(monthly.status, None);
    }

    #[test]
    fn usage_bad_payloads_are_errors() {
        assert!(parse_usage("not json").is_err());
        assert!(parse_usage("[]").is_err());
        assert!(parse_usage(r#"{"usage":"nope"}"#).is_err());
        assert!(parse_usage(r#"{"usage":[]}"#).is_err());
    }

    #[test]
    fn usage_response_serializes_nulls_for_missing_values() {
        let response = parse_usage(r#"{"usage":{"rolling":{"percent":30}}}"#).unwrap();
        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(json["usage"]["rolling"]["percent"], 30.0);
        assert!(json["usage"]["rolling"]["status"].is_null());
        assert!(json["usage"]["rolling"]["resetsAt"].is_null());
        assert!(json["usage"]["weekly"].is_null());
        assert!(json["usage"]["monthly"].is_null());
    }
}

//! OpenRouter vision client for summarizing Google Photos screenshots with DeepSeek.
//! Keep secrets in env/.env only; never log or return API keys.
use crate::auth;
use anyhow::{anyhow, bail, Context, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use regex::Regex;
use reqwest::{blocking::Client, header, StatusCode};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

pub const DEFAULT_OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";
pub const DEFAULT_OPENROUTER_VISION_MODEL: &str = "deepseek/deepseek-v4.1-flash-1017";
pub const DEFAULT_OPENROUTER_VISION_PROVIDER: &str = "baseten/fast";
pub const DEFAULT_OPENROUTER_VISION_REASONING: &str = "off";

const DEFAULT_TIMEOUT_SECS: u64 = 45;
const MAX_PROMPT_CHARS: usize = 4_000;
const MAX_RESPONSE_CHARS: usize = 8_000;
const RETRY_DELAY_MS: u64 = 1_500;

const SYSTEM_PROMPT: &str = "You write concise, natural personal day or period summaries based on someone's photos. Write directly about what happened (activities, outings, moments, scenes, and notable saved screenshots or notes). Never describe the Google Photos website UI, search bar, grid layout, rows, headings, or refer to 'this screenshot'. Do not invent names, locations, or text that are not clearly visible.";

// Deliberately does not implement Debug: this holds the API key.
#[derive(Clone)]
pub struct OpenRouterConfig {
    pub api_key: String,
    pub base_url: String,
    pub model: String,
    pub provider_routing: Option<Value>,
    pub reasoning: Option<Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct VisionResult {
    pub model: String,
    pub provider: String,
    pub upstream_provider: Option<String>,
    pub latency_ms: u64,
    pub analysis: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Value>,
}

impl OpenRouterConfig {
    /// Load OpenRouter configuration from process environment variables first, falling back
    /// to the CLI's `.env` file (`--session-file`, `GPHOTOS_SESSION_FILE`, or default config).
    pub fn load() -> Result<Self> {
        Self::from_lookup(auth::env_or_session_file)
    }

    pub fn from_lookup<F>(mut lookup: F) -> Result<Self>
    where
        F: FnMut(&str) -> Option<String>,
    {
        let api_key = lookup("OPENROUTER_API_KEY")
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                anyhow!(
                    "OPENROUTER_API_KEY is not set. Set OPENROUTER_API_KEY in your environment or add it to your google-photos-web-cli .env file (see sample.env)"
                )
            })?;
        let base_url = lookup("OPENROUTER_BASE_URL")
            .map(|v| v.trim().trim_end_matches('/').to_owned())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_OPENROUTER_BASE_URL.to_owned());
        let model = lookup("OPENROUTER_VISION_MODEL")
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_OPENROUTER_VISION_MODEL.to_owned());
        let provider_raw = lookup("OPENROUTER_VISION_PROVIDER")
            .unwrap_or_else(|| DEFAULT_OPENROUTER_VISION_PROVIDER.to_owned());
        let provider_routing = parse_provider_routing(&provider_raw)?;
        let reasoning_raw = lookup("OPENROUTER_VISION_REASONING")
            .unwrap_or_else(|| DEFAULT_OPENROUTER_VISION_REASONING.to_owned());
        let reasoning = parse_reasoning(&reasoning_raw)?;

        Ok(Self {
            api_key,
            base_url,
            model,
            provider_routing,
            reasoning,
        })
    }

    pub fn provider_label(&self) -> String {
        if let Some(routing) = &self.provider_routing {
            if let Some(order) = routing.get("order").and_then(Value::as_array) {
                let names: Vec<&str> = order.iter().filter_map(Value::as_str).collect();
                if !names.is_empty() {
                    return format!("openrouter ({})", names.join(","));
                }
            }
        }
        "openrouter".to_owned()
    }
}

/// Parse `OPENROUTER_VISION_PROVIDER`.
/// - Empty string: omit `provider` routing (let OpenRouter choose).
/// - JSON object (starts with `{`): parsed directly as the `provider` object.
/// - Comma-separated list (default `"baseten/fast"`): `{"order": [...], "allow_fallbacks": false}`.
pub fn parse_provider_routing(raw: &str) -> Result<Option<Value>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.starts_with('{') {
        let parsed: Value = serde_json::from_str(trimmed)
            .context("Invalid OPENROUTER_VISION_PROVIDER JSON object")?;
        if !parsed.is_object() {
            bail!("OPENROUTER_VISION_PROVIDER JSON must be an object");
        }
        return Ok(Some(parsed));
    }
    let order: Vec<String> = trimmed
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if order.is_empty() {
        return Ok(None);
    }
    Ok(Some(json!({
        "order": order,
        "allow_fallbacks": false,
    })))
}

/// Parse `OPENROUTER_VISION_REASONING`.
/// - Empty string: omit `reasoning`.
/// - `"off"`, `"none"`, `"false"`: `{"enabled": false}`.
/// - JSON object (starts with `{`): parsed directly as the `reasoning` object.
/// - Any other string (e.g. `"low"`, `"medium"`): `{"effort": "<value>"}`.
pub fn parse_reasoning(raw: &str) -> Result<Option<Value>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.starts_with('{') {
        let parsed: Value = serde_json::from_str(trimmed)
            .context("Invalid OPENROUTER_VISION_REASONING JSON object")?;
        if !parsed.is_object() {
            bail!("OPENROUTER_VISION_REASONING JSON must be an object");
        }
        return Ok(Some(parsed));
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "off" | "none" | "false") {
        return Ok(Some(json!({ "enabled": false })));
    }
    Ok(Some(json!({ "effort": lower })))
}

pub fn redact_secrets(text: &str, api_key: &str) -> String {
    static BEARER_RE: OnceLock<Regex> = OnceLock::new();
    static ENV_KEY_RE: OnceLock<Regex> = OnceLock::new();
    static SK_RE: OnceLock<Regex> = OnceLock::new();
    static SESSION_RE: OnceLock<Regex> = OnceLock::new();

    let mut value = text.to_owned();
    if !api_key.is_empty() {
        value = value.replace(api_key, "[redacted]");
    }
    let bearer = BEARER_RE
        .get_or_init(|| Regex::new(r"(?i)Bearer\s+[A-Za-z0-9._~+/=-]+").expect("valid regex"));
    value = bearer.replace_all(&value, "Bearer [redacted]").into_owned();

    let env_key = ENV_KEY_RE.get_or_init(|| {
        Regex::new(r"(?i)(OPENROUTER_API_KEY|AI_GATEWAY_API_KEY|GPHOTOS_SESSION)([=:]\s*)\S+")
            .expect("valid regex")
    });
    value = env_key.replace_all(&value, "$1$2[redacted]").into_owned();

    let sk = SK_RE.get_or_init(|| Regex::new(r"sk-[A-Za-z0-9_-]{8,}").expect("valid regex"));
    value = sk.replace_all(&value, "[redacted]").into_owned();

    let session =
        SESSION_RE.get_or_init(|| Regex::new(r"gphotos_v1_[A-Za-z0-9_-]+").expect("valid regex"));
    session.replace_all(&value, "[redacted]").into_owned()
}

pub fn build_summary_prompt(label: &str, custom_prompt: Option<&str>) -> String {
    if let Some(custom) = custom_prompt.map(str::trim).filter(|s| !s.is_empty()) {
        return custom.chars().take(MAX_PROMPT_CHARS).collect();
    }
    format!(
        "Summarize the highlights of {label} directly from the photos shown, in roughly 200-300 words. \
Write as a crisp recap of what happened (the outings, activities, settings, moments with people, \
and any notable phone screenshots or captures from the day/period) rather than describing a webpage or photo grid. \
Do not mention Google Photos, the search bar, rows, thumbnails, headings like 'Most relevant' or 'Today', or 'this screenshot'. \
Be specific about concrete visual details without guessing names or places that are not visible. \
If there are no photos visible, state that clearly in 1-2 sentences."
    )
}

pub fn build_request_body(config: &OpenRouterConfig, prompt: &str, png_bytes: &[u8]) -> Value {
    let encoded = BASE64.encode(png_bytes);
    let mut body = json!({
        "model": config.model,
        "temperature": 0.2,
        "messages": [
            {
                "role": "system",
                "content": SYSTEM_PROMPT,
            },
            {
                "role": "user",
                "content": [
                    {
                        "type": "text",
                        "text": prompt.chars().take(MAX_PROMPT_CHARS).collect::<String>(),
                    },
                    {
                        "type": "image_url",
                        "image_url": {
                            "url": format!("data:image/png;base64,{encoded}"),
                        },
                    },
                ],
            },
        ],
    });
    if let Some(obj) = body.as_object_mut() {
        if let Some(routing) = &config.provider_routing {
            obj.insert("provider".to_owned(), routing.clone());
        }
        if let Some(reasoning) = &config.reasoning {
            obj.insert("reasoning".to_owned(), reasoning.clone());
        }
    }
    body
}

pub fn extract_assistant_text(payload: &Value) -> String {
    let Some(content) = payload
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
    else {
        return String::new();
    };
    if let Some(s) = content.as_str() {
        return s.trim().to_owned();
    }
    if let Some(parts) = content.as_array() {
        return parts
            .iter()
            .filter_map(|part| {
                part.as_str()
                    .or_else(|| part.get("text").and_then(Value::as_str))
            })
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_owned();
    }
    String::new()
}

pub fn analyze_screenshot(
    config: &OpenRouterConfig,
    prompt: &str,
    png_bytes: &[u8],
) -> Result<VisionResult> {
    if png_bytes.is_empty() {
        bail!("Screenshot is empty; nothing to send to OpenRouter");
    }
    let body = build_request_body(config, prompt, png_bytes);
    let url = format!("{}/chat/completions", config.base_url);
    let http = Client::builder()
        .timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
        .connect_timeout(Duration::from_secs(15))
        .user_agent(concat!("google-photos-web-cli/", env!("CARGO_PKG_VERSION")))
        .build()?;

    let mut auth_header = header::HeaderValue::from_str(&format!("Bearer {}", config.api_key))
        .map_err(|_| anyhow!("OPENROUTER_API_KEY contains unsupported header characters"))?;
    auth_header.set_sensitive(true);

    let start = Instant::now();
    let send = || {
        http.post(&url)
            .header(header::AUTHORIZATION, auth_header.clone())
            .header(header::CONTENT_TYPE, "application/json")
            .json(&body)
            .send()
            .map_err(|e| {
                let msg = if e.is_timeout() {
                    "OpenRouter vision request timed out".to_owned()
                } else {
                    redact_secrets(
                        &format!("OpenRouter vision request failed: {e}"),
                        &config.api_key,
                    )
                };
                anyhow!(msg)
            })
    };

    let mut response = send()?;
    // A pinned OpenRouter endpoint cannot fall back, so retry a brief upstream 429.
    if config.provider_routing.is_some() {
        for retry in 1..=2u64 {
            if response.status() != StatusCode::TOO_MANY_REQUESTS {
                break;
            }
            thread::sleep(Duration::from_millis(RETRY_DELAY_MS * retry));
            response = send()?;
        }
    }

    let status = response.status();
    let raw_text = response.text().unwrap_or_default();
    let latency_ms = start.elapsed().as_millis() as u64;

    if !status.is_success() {
        let snippet: String = raw_text.chars().take(500).collect();
        bail!(
            "{}",
            redact_secrets(
                &format!("OpenRouter vision request failed with HTTP {status}: {snippet}"),
                &config.api_key,
            )
        );
    }

    let payload: Value = serde_json::from_str(&raw_text)
        .map_err(|_| anyhow!("OpenRouter returned non-JSON response"))?;
    let analysis: String = extract_assistant_text(&payload)
        .chars()
        .take(MAX_RESPONSE_CHARS)
        .collect();
    if analysis.is_empty() {
        bail!("OpenRouter returned an empty analysis");
    }

    let model = payload
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&config.model)
        .to_owned();
    let upstream_provider = payload
        .get("provider")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let usage = payload.get("usage").cloned();

    Ok(VisionResult {
        model,
        provider: config.provider_label(),
        upstream_provider,
        latency_ms,
        analysis,
        usage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup_from(pairs: &[(&str, &str)]) -> impl FnMut(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k: &str| map.get(k).cloned()
    }

    #[test]
    fn default_config_pins_deepseek_on_baseten_fast_with_reasoning_off() {
        let cfg = OpenRouterConfig::from_lookup(lookup_from(&[(
            "OPENROUTER_API_KEY",
            "sk-or-v1-test-key-123456",
        )]))
        .unwrap();
        assert_eq!(cfg.base_url, "https://openrouter.ai/api/v1");
        assert_eq!(cfg.model, "deepseek/deepseek-v4.1-flash-1017");
        assert_eq!(
            cfg.provider_routing,
            Some(json!({ "order": ["baseten/fast"], "allow_fallbacks": false }))
        );
        assert_eq!(cfg.reasoning, Some(json!({ "enabled": false })));
        assert_eq!(cfg.provider_label(), "openrouter (baseten/fast)");
    }

    #[test]
    fn missing_api_key_fails_clearly() {
        let err = OpenRouterConfig::from_lookup(lookup_from(&[]))
            .err()
            .unwrap();
        let msg = err.to_string();
        assert!(msg.contains("OPENROUTER_API_KEY"), "{msg}");
    }

    #[test]
    fn provider_and_reasoning_overrides_work() {
        let cfg = OpenRouterConfig::from_lookup(lookup_from(&[
            ("OPENROUTER_API_KEY", "sk-or-v1-test-key-123456"),
            ("OPENROUTER_VISION_MODEL", "custom/model"),
            ("OPENROUTER_VISION_PROVIDER", ""),
            ("OPENROUTER_VISION_REASONING", "low"),
        ]))
        .unwrap();
        assert_eq!(cfg.model, "custom/model");
        assert_eq!(cfg.provider_routing, None);
        assert_eq!(cfg.reasoning, Some(json!({ "effort": "low" })));
        assert_eq!(cfg.provider_label(), "openrouter");

        let json_provider = parse_provider_routing(
            r#"{"order":["baseten/fast","together"],"allow_fallbacks":true}"#,
        )
        .unwrap();
        assert_eq!(
            json_provider,
            Some(json!({ "order": ["baseten/fast", "together"], "allow_fallbacks": true }))
        );
        assert!(parse_provider_routing("{bad json").is_err());

        let json_reasoning = parse_reasoning(r#"{"enabled":false}"#).unwrap();
        assert_eq!(json_reasoning, Some(json!({ "enabled": false })));
        assert_eq!(parse_reasoning("").unwrap(), None);
        assert_eq!(
            parse_reasoning("none").unwrap(),
            Some(json!({ "enabled": false }))
        );
    }

    #[test]
    fn request_body_matches_openrouter_vision_format() {
        let cfg = OpenRouterConfig::from_lookup(lookup_from(&[(
            "OPENROUTER_API_KEY",
            "sk-or-v1-test-key-123456",
        )]))
        .unwrap();
        let png = b"\x89PNG\r\n\x1a\nfake";
        let body = build_request_body(&cfg, "Summarize this day", png);
        assert_eq!(body["model"], "deepseek/deepseek-v4.1-flash-1017");
        assert_eq!(body["temperature"], 0.2);
        assert_eq!(
            body["provider"],
            json!({ "order": ["baseten/fast"], "allow_fallbacks": false })
        );
        assert_eq!(body["reasoning"], json!({ "enabled": false }));
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["role"], "user");
        assert_eq!(body["messages"][1]["content"][0]["type"], "text");
        assert_eq!(
            body["messages"][1]["content"][0]["text"],
            "Summarize this day"
        );
        assert_eq!(body["messages"][1]["content"][1]["type"], "image_url");
        let expected_url = format!("data:image/png;base64,{}", BASE64.encode(png));
        assert_eq!(
            body["messages"][1]["content"][1]["image_url"]["url"],
            expected_url
        );
    }

    #[test]
    fn redacts_api_keys_bearer_tokens_and_sessions() {
        let key = "sk-or-v1-supersecretvalue999";
        let input = format!(
            "Authorization: Bearer {key}; OPENROUTER_API_KEY={key}; GPHOTOS_SESSION=gphotos_v1_abcDEF123; raw sk-othersecret999"
        );
        let redacted = redact_secrets(&input, key);
        assert!(!redacted.contains(key), "{redacted}");
        assert!(!redacted.contains("gphotos_v1_abcDEF123"), "{redacted}");
        assert!(!redacted.contains("sk-othersecret999"), "{redacted}");
        assert!(redacted.contains("[redacted]"), "{redacted}");
    }

    #[test]
    fn extracts_string_and_array_assistant_content() {
        let string_payload = json!({
            "choices": [{ "message": { "content": "  A sunny day at the park.  " } }]
        });
        assert_eq!(
            extract_assistant_text(&string_payload),
            "A sunny day at the park."
        );
        let array_payload = json!({
            "choices": [{
                "message": {
                    "content": [
                        { "type": "text", "text": "Part one." },
                        { "type": "text", "text": "Part two." }
                    ]
                }
            }]
        });
        assert_eq!(
            extract_assistant_text(&array_payload),
            "Part one.\nPart two."
        );
    }
}

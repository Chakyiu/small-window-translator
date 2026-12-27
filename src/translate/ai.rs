use super::{TranslateRequest, Translator, language_label};
use crate::config::{AiConfig, AiProvider, DEFAULT_AI_PROMPT};
use anyhow::{Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};

pub struct AiTranslator {
    pub config: AiConfig,
}

impl Translator for AiTranslator {
    fn id(&self) -> &'static str {
        self.config.provider.card_title()
    }

    fn translate(&self, req: &TranslateRequest) -> Result<String> {
        if !self.config.is_ready() {
            bail!("{}", self.config.not_ready_error());
        }
        let prompt = fill_prompt(
            &self.config.prompt,
            &req.text,
            &req.source_lang,
            &req.target_lang,
        );
        let raw = match self.config.provider {
            AiProvider::Openai | AiProvider::OpenaiCompatible => {
                request_openai_compat(&self.config, &prompt)?
            }
            AiProvider::Gemini => request_gemini(&self.config, &prompt)?,
            AiProvider::Anthropic => request_anthropic(&self.config, &prompt)?,
        };
        let text = sanitize_output(&raw);
        if text.is_empty() {
            bail!("{} returned empty text.", self.id());
        }
        Ok(text)
    }
}

pub fn fill_prompt(template: &str, text: &str, source_lang: &str, target_lang: &str) -> String {
    let template = if template.trim().is_empty() {
        DEFAULT_AI_PROMPT
    } else {
        template
    };
    let mut filled = template
        .replace("{text}", text)
        .replace("{source_lang}", source_lang)
        .replace("{target_lang}", target_lang)
        .replace("{source_label}", language_label(source_lang))
        .replace("{target_label}", language_label(target_lang));
    if !template.contains("{text}") {
        filled.push_str("\n\n");
        filled.push_str(text);
    }
    filled
}

pub fn sanitize_output(raw: &str) -> String {
    let mut text = raw.trim().to_string();
    if let Some(unwrapped) = unwrap_fence(&text) {
        text = unwrapped.trim().to_string();
    }
    if let Some(unwrapped) = unwrap_quotes(&text) {
        text = unwrapped.trim().to_string();
    }
    text
}

fn unwrap_fence(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if !(trimmed.starts_with("```") && trimmed.ends_with("```") && trimmed.len() >= 6) {
        return None;
    }
    let mut inner = trimmed[3..trimmed.len() - 3].to_string();
    if let Some(stripped) = inner.strip_prefix('\n') {
        inner = stripped.to_string();
    } else if let Some((tag, rest)) = inner.split_once('\n')
        && !tag.is_empty()
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        inner = rest.to_string();
    }
    if let Some(stripped) = inner.strip_suffix('\n') {
        inner = stripped.to_string();
    }
    Some(inner)
}

fn unwrap_quotes(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let mut chars = trimmed.chars();
    let first = chars.next()?;
    let last = trimmed.chars().last()?;
    if ((first == '"' && last == '"') || (first == '\'' && last == '\'')) && trimmed.len() >= 2 {
        let inner = &trimmed[first.len_utf8()..trimmed.len() - last.len_utf8()];
        if !inner.contains(first) {
            return Some(inner.to_string());
        }
    }
    None
}

fn request_openai_compat(cfg: &AiConfig, prompt: &str) -> Result<String> {
    let creds = cfg.selected();
    let url = format!(
        "{}/chat/completions",
        creds.base_url.trim().trim_end_matches('/')
    );
    let mut send_temperature = true;
    let mut effort = openai_initial_effort(cfg);
    let mut omitted_effort = false;
    loop {
        let body = openai_body(&creds.model, prompt, send_temperature, effort);
        let (status, raw) = post_json(&url, openai_headers(cfg), &body, cfg.provider.card_title())?;
        if status == 400 && send_temperature && mentions(&raw, "temperature") {
            send_temperature = false;
            continue;
        }
        if status == 400 {
            if cfg.provider == AiProvider::OpenaiCompatible && effort.is_some() && !omitted_effort {
                effort = None;
                omitted_effort = true;
                continue;
            }
            if cfg.provider == AiProvider::Openai && !cfg.allow_thinking && effort == Some("none") {
                effort = Some(if mentions(&raw, "minimal") {
                    "minimal"
                } else {
                    "low"
                });
                continue;
            }
        }
        return finish_http(cfg, status, &raw, parse_openai_text);
    }
}

fn openai_initial_effort(cfg: &AiConfig) -> Option<&'static str> {
    if cfg.allow_thinking {
        return None;
    }
    if cfg.provider == AiProvider::Openai && is_gpt4_non_reasoning(&cfg.openai.model) {
        return None;
    }
    Some("none")
}

pub fn is_gpt4_non_reasoning(model: &str) -> bool {
    let model = model.trim();
    const BASES: [&str; 4] = ["gpt-4o-mini", "gpt-4.1-mini", "gpt-4o", "gpt-4.1"];
    BASES.iter().any(|base| {
        model == *base
            || model.strip_prefix(base).is_some_and(|rest| {
                rest.starts_with('-') && rest[1..].chars().all(|c| c.is_ascii_digit() || c == '-')
            })
    })
}

fn openai_body(model: &str, prompt: &str, temperature: bool, effort: Option<&str>) -> Value {
    let mut body = json!({
        "model": model.trim(),
        "messages": [{ "role": "user", "content": prompt }],
    });
    if temperature {
        body["temperature"] = json!(0.2);
    }
    if let Some(effort) = effort {
        body["reasoning_effort"] = json!(effort);
    }
    body
}

fn openai_headers(cfg: &AiConfig) -> Vec<(String, String)> {
    let key = cfg.selected().api_key.trim();
    if key.is_empty() {
        Vec::new()
    } else {
        vec![("Authorization".into(), format!("Bearer {key}"))]
    }
}

fn request_gemini(cfg: &AiConfig, prompt: &str) -> Result<String> {
    let creds = cfg.selected();
    let model = creds.model.trim();
    let url = format!(
        "{}/models/{}:generateContent",
        creds.base_url.trim().trim_end_matches('/'),
        urlencoding::encode(model)
    );
    let mut level = gemini_initial_level(cfg);
    loop {
        let body = gemini_body(prompt, cfg, level);
        let headers = vec![("x-goog-api-key".into(), creds.api_key.trim().to_string())];
        let (status, raw) = post_json(&url, headers, &body, cfg.provider.card_title())?;
        if status == 400 && level == Some("minimal") {
            level = Some("low");
            continue;
        }
        return finish_http(cfg, status, &raw, parse_gemini_text);
    }
}

fn gemini_initial_level(cfg: &AiConfig) -> Option<&'static str> {
    if cfg.allow_thinking {
        return None;
    }
    let model = cfg.gemini.model.to_ascii_lowercase();
    if model.contains("gemini-2.5") {
        None
    } else {
        Some("minimal")
    }
}

fn gemini_body(prompt: &str, cfg: &AiConfig, retry_level: Option<&str>) -> Value {
    let mut thinking = json!({ "includeThoughts": false });
    if !cfg.allow_thinking {
        let model = cfg.gemini.model.to_ascii_lowercase();
        if let Some(level) = retry_level {
            thinking["thinkingLevel"] = json!(level);
        } else if model.contains("gemini-2.5-pro") {
            thinking["thinkingBudget"] = json!(128);
        } else if model.contains("gemini-2.5") {
            thinking["thinkingBudget"] = json!(0);
        }
    }
    json!({
        "contents": [{ "role": "user", "parts": [{ "text": prompt }] }],
        "generationConfig": { "thinkingConfig": thinking }
    })
}

fn request_anthropic(cfg: &AiConfig, prompt: &str) -> Result<String> {
    let creds = cfg.selected();
    let base = creds.base_url.trim().trim_end_matches('/');
    let url = if base.ends_with("/v1") {
        format!("{base}/messages")
    } else {
        format!("{base}/v1/messages")
    };
    let mut disable_thinking = !cfg.allow_thinking;
    loop {
        let body = anthropic_body(&creds.model, prompt, cfg.allow_thinking, disable_thinking);
        let headers = vec![
            ("x-api-key".into(), creds.api_key.trim().to_string()),
            ("anthropic-version".into(), "2023-06-01".into()),
        ];
        let (status, raw) = post_json(&url, headers, &body, cfg.provider.card_title())?;
        if status == 400
            && disable_thinking
            && (mentions(&raw, "disabled") || mentions(&raw, "thinking"))
        {
            disable_thinking = false;
            continue;
        }
        return finish_http(cfg, status, &raw, parse_anthropic_text);
    }
}

fn anthropic_body(
    model: &str,
    prompt: &str,
    allow_thinking: bool,
    disable_thinking: bool,
) -> Value {
    let mut body = json!({
        "model": model.trim(),
        "max_tokens": 4096,
        "messages": [{ "role": "user", "content": prompt }],
    });
    if !allow_thinking {
        if disable_thinking {
            body["thinking"] = json!({ "type": "disabled" });
        }
        body["output_config"] = json!({ "effort": "low" });
    }
    body
}

fn post_json(
    url: &str,
    headers: Vec<(String, String)>,
    body: &Value,
    provider: &str,
) -> Result<(u16, String)> {
    let client = super::http_client()?;
    let mut req = client.post(url).json(body);
    for (name, value) in headers {
        req = req.header(name, value);
    }
    match req.send() {
        Ok(response) => {
            let status = response.status().as_u16();
            let raw = response.text().unwrap_or_default();
            Ok((status, raw))
        }
        Err(err) if err.is_timeout() => bail!("{provider} timed out after 20 seconds."),
        Err(_) => bail!("Could not reach {provider}."),
    }
}

fn finish_http(
    cfg: &AiConfig,
    status: u16,
    raw: &str,
    parse: fn(&str) -> Result<String>,
) -> Result<String> {
    let provider = cfg.provider.card_title();
    if status == 401 || status == 403 {
        bail!("{provider} rejected the API key. Open Settings → AI.");
    }
    if !(200..300).contains(&status) {
        let body = truncate_chars(&redact_and_keep(raw, cfg.selected().api_key.trim()), 180);
        bail!("{provider} HTTP {status}: {body}");
    }
    parse(raw).map_err(|_| anyhow::anyhow!("{provider} returned an unreadable response."))
}

fn parse_openai_text(raw: &str) -> Result<String> {
    let parsed: OpenAiResponse = serde_json::from_str(raw)?;
    let content = parsed
        .choices
        .into_iter()
        .next()
        .and_then(|c| c.message.content)
        .unwrap_or(Value::Null);
    Ok(openai_content_text(&content))
}

fn openai_content_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| {
                if part.get("type").and_then(Value::as_str) == Some("text")
                    || part.get("text").is_some()
                {
                    part.get("text").and_then(Value::as_str).map(str::to_string)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

fn parse_gemini_text(raw: &str) -> Result<String> {
    let parsed: GeminiResponse = serde_json::from_str(raw)?;
    let text = parsed
        .candidates
        .into_iter()
        .next()
        .and_then(|c| c.content)
        .map(|content| {
            content
                .parts
                .into_iter()
                .filter(|part| !part.thought.unwrap_or(false))
                .filter_map(|part| part.text)
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default();
    Ok(text)
}

fn parse_anthropic_text(raw: &str) -> Result<String> {
    let parsed: AnthropicResponse = serde_json::from_str(raw)?;
    let text = parsed
        .content
        .into_iter()
        .filter(|block| block.kind == "text")
        .filter_map(|block| block.text)
        .collect::<Vec<_>>()
        .join("");
    Ok(text)
}

fn mentions(body: &str, needle: &str) -> bool {
    body.to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

fn redact_and_keep(body: &str, api_key: &str) -> String {
    if api_key.is_empty() {
        body.to_string()
    } else {
        body.replace(api_key, "••••")
    }
}

fn truncate_chars(text: &str, max: usize) -> String {
    let mut out = String::new();
    for (i, ch) in text.chars().enumerate() {
        if i >= max {
            break;
        }
        out.push(ch);
    }
    out
}

#[derive(Deserialize)]
struct OpenAiResponse {
    choices: Vec<OpenAiChoice>,
}

#[derive(Deserialize)]
struct OpenAiChoice {
    message: OpenAiMessage,
}

#[derive(Deserialize)]
struct OpenAiMessage {
    content: Option<Value>,
}

#[derive(Deserialize)]
struct GeminiResponse {
    #[serde(default)]
    candidates: Vec<GeminiCandidate>,
}

#[derive(Deserialize)]
struct GeminiCandidate {
    content: Option<GeminiContent>,
}

#[derive(Deserialize)]
struct GeminiContent {
    #[serde(default)]
    parts: Vec<GeminiPart>,
}

#[derive(Deserialize)]
struct GeminiPart {
    text: Option<String>,
    thought: Option<bool>,
}

#[derive(Deserialize)]
struct AnthropicResponse {
    #[serde(default)]
    content: Vec<AnthropicBlock>,
}

#[derive(Deserialize)]
struct AnthropicBlock {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AiProviderConfig;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn fills_placeholders_and_appends_missing_text() {
        let filled = fill_prompt(
            "From {source_label} ({source_lang}) to {target_label} ({target_lang}): {text} {unknown}",
            "Hello",
            "en",
            "zh",
        );
        assert_eq!(
            filled,
            "From English (en) to Chinese (Simplified) (zh): Hello {unknown}"
        );
        let appended = fill_prompt("Translate to {target_lang}", "Hello", "en", "ja");
        assert_eq!(appended, "Translate to ja\n\nHello");
        let empty = fill_prompt("   ", "Hello", "auto", "zh");
        assert!(empty.contains("Hello"));
        assert!(
            empty.starts_with("Translate the following text from Auto to Chinese (Simplified).")
        );
    }

    #[test]
    fn sanitizes_fence_and_quotes() {
        assert_eq!(sanitize_output("  hello  "), "hello");
        assert_eq!(sanitize_output("```\nhello\n```"), "hello");
        assert_eq!(sanitize_output("```text\nhello\n```"), "hello");
        assert_eq!(sanitize_output("\"hello\""), "hello");
        assert_eq!(sanitize_output("'hello'"), "hello");
        assert_eq!(sanitize_output("\"hello\" world"), "\"hello\" world");
    }

    #[test]
    fn gpt4_non_reasoning_ids() {
        assert!(is_gpt4_non_reasoning("gpt-4o"));
        assert!(is_gpt4_non_reasoning("gpt-4o-mini"));
        assert!(is_gpt4_non_reasoning("gpt-4.1-mini-2025-04-14"));
        assert!(!is_gpt4_non_reasoning("gpt-6-luna"));
        assert!(!is_gpt4_non_reasoning("gpt-4o-realtime"));
    }

    #[test]
    fn thinking_off_request_shapes() {
        let mut cfg = AiConfig::default();
        cfg.openai.model = "gpt-6-luna".into();
        assert_eq!(openai_initial_effort(&cfg), Some("none"));
        cfg.openai.model = "gpt-4o-mini".into();
        assert_eq!(openai_initial_effort(&cfg), None);
        cfg.allow_thinking = true;
        cfg.openai.model = "gpt-6-luna".into();
        assert_eq!(openai_initial_effort(&cfg), None);

        let body = gemini_body("hi", &AiConfig::default(), Some("minimal"));
        assert_eq!(
            body["generationConfig"]["thinkingConfig"]["includeThoughts"],
            json!(false)
        );
        assert_eq!(
            body["generationConfig"]["thinkingConfig"]["thinkingLevel"],
            json!("minimal")
        );
        assert!(
            body["generationConfig"]["thinkingConfig"]
                .get("thinkingBudget")
                .is_none()
        );

        let mut gem = AiConfig::default();
        gem.gemini.model = "gemini-2.5-flash".into();
        let body = gemini_body("hi", &gem, None);
        assert_eq!(
            body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
            json!(0)
        );

        let anth = anthropic_body("claude-haiku-5-5", "hi", false, true);
        assert_eq!(anth["thinking"]["type"], json!("disabled"));
        assert_eq!(anth["output_config"]["effort"], json!("low"));
        assert_eq!(anth["max_tokens"], json!(4096));
    }

    #[test]
    fn openai_compat_round_trip_against_local_server() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = seen.clone();
        let base = spawn_server(move |req| {
            seen_clone.lock().unwrap().push(req.clone());
            if req.body.contains("\"reasoning_effort\":\"none\"") {
                (400, r#"{"error":"unknown field reasoning_effort"}"#.into())
            } else {
                (
                    200,
                    r#"{"choices":[{"message":{"content":"```\n你好\n```"}}]}"#.into(),
                )
            }
        });
        let mut cfg = AiConfig::default();
        cfg.enabled = true;
        cfg.provider = AiProvider::OpenaiCompatible;
        cfg.openai_compatible = AiProviderConfig {
            api_key: String::new(),
            base_url: base,
            model: "llama3.2".into(),
        };
        let translator = AiTranslator { config: cfg };
        let out = translator
            .translate(&TranslateRequest {
                text: "Hello".into(),
                source_lang: "en".into(),
                target_lang: "zh".into(),
            })
            .unwrap();
        assert_eq!(out, "你好");
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0].path.ends_with("/chat/completions"));
        assert!(
            !reqs[0]
                .headers
                .to_ascii_lowercase()
                .contains("authorization:")
        );
        assert!(reqs[0].body.contains("Translate the following text"));
        assert!(reqs[0].body.contains("Hello"));
        assert!(!reqs[1].body.contains("reasoning_effort"));
    }

    #[test]
    fn gemini_drops_thought_parts_and_sends_header_key() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = seen.clone();
        let base = spawn_server(move |req| {
            seen_clone.lock().unwrap().push(req.clone());
            (
                200,
                r#"{"candidates":[{"content":{"parts":[{"text":"secret thought","thought":true},{"text":"Bonjour"}]}}]}"#.into(),
            )
        });
        let mut cfg = AiConfig::default();
        cfg.enabled = true;
        cfg.provider = AiProvider::Gemini;
        cfg.gemini.api_key = "gem-key".into();
        cfg.gemini.base_url = base;
        let translator = AiTranslator { config: cfg };
        let out = translator
            .translate(&TranslateRequest {
                text: "Hello".into(),
                source_lang: "en".into(),
                target_lang: "fr".into(),
            })
            .unwrap();
        assert_eq!(out, "Bonjour");
        let reqs = seen.lock().unwrap();
        assert!(reqs[0].path.contains(":generateContent"));
        assert!(!reqs[0].path.contains("gem-key"));
        assert!(
            reqs[0]
                .headers
                .to_ascii_lowercase()
                .contains("x-goog-api-key: gem-key")
        );
        assert!(reqs[0].body.contains("\"includeThoughts\":false"));
        assert!(reqs[0].body.contains("\"thinkingLevel\":\"minimal\""));
    }

    #[test]
    fn anthropic_uses_text_blocks_only() {
        let base = spawn_server(|_req| {
            (
                200,
                r#"{"content":[{"type":"thinking","thinking":"plan"},{"type":"text","text":"Hola"}]}"#
                    .into(),
            )
        });
        let mut cfg = AiConfig::default();
        cfg.enabled = true;
        cfg.provider = AiProvider::Anthropic;
        cfg.anthropic.api_key = "ant-key".into();
        cfg.anthropic.base_url = base;
        let translator = AiTranslator { config: cfg };
        let out = translator
            .translate(&TranslateRequest {
                text: "Hello".into(),
                source_lang: "en".into(),
                target_lang: "es".into(),
            })
            .unwrap();
        assert_eq!(out, "Hola");
    }

    #[test]
    fn openai_sends_bearer_and_thinking_none() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = seen.clone();
        let base = spawn_server(move |req| {
            seen_clone.lock().unwrap().push(req.clone());
            (
                200,
                r#"{"choices":[{"message":{"content":"Hola"}}]}"#.into(),
            )
        });
        let mut cfg = AiConfig::default();
        cfg.enabled = true;
        cfg.openai.api_key = "sk-live".into();
        cfg.openai.base_url = base;
        let translator = AiTranslator { config: cfg };
        let out = translator
            .translate(&TranslateRequest {
                text: "Hello".into(),
                source_lang: "en".into(),
                target_lang: "es".into(),
            })
            .unwrap();
        assert_eq!(out, "Hola");
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert!(
            reqs[0]
                .headers
                .to_ascii_lowercase()
                .contains("authorization: bearer sk-live")
        );
        assert!(reqs[0].body.contains("\"reasoning_effort\":\"none\""));
        assert!(reqs[0].body.contains("\"temperature\":0.2"));
        assert!(!reqs[0].body.contains("\"role\":\"system\""));
    }

    #[test]
    fn maps_auth_errors_without_leaking_key() {
        let base = spawn_server(|_req| (401, "bad key sk-secret-value".into()));
        let mut cfg = AiConfig::default();
        cfg.enabled = true;
        cfg.openai.api_key = "sk-secret-value".into();
        cfg.openai.base_url = base;
        let translator = AiTranslator { config: cfg };
        let err = translator
            .translate(&TranslateRequest {
                text: "Hello".into(),
                source_lang: "en".into(),
                target_lang: "zh".into(),
            })
            .unwrap_err()
            .to_string();
        assert_eq!(err, "OpenAI rejected the API key. Open Settings → AI.");
        assert!(!err.contains("sk-secret-value"));
    }

    #[derive(Clone)]
    struct Captured {
        path: String,
        headers: String,
        body: String,
    }

    fn spawn_server(handler: impl Fn(Captured) -> (u16, String) + Send + 'static) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            listener.set_nonblocking(false).ok();
            for _ in 0..8 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = vec![0u8; 65536];
                let n = stream.read(&mut buf).unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
                let path = head
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_string();
                let captured = Captured {
                    path,
                    headers: head.to_string(),
                    body: body.to_string(),
                };
                let (status, resp) = handler(captured);
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                    resp.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        format!("http://{addr}/v1")
    }
}

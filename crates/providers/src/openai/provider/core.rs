use std::{
    pin::Pin,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use {
    async_trait::async_trait,
    moltis_config::schema::{ProviderStreamTransport, WireApi},
    secrecy::ExposeSecret,
    tokio_stream::Stream,
};

use tracing::debug;

use crate::{ModelCapabilities, http::retry_after_ms_from_headers, model_id::capability_model_id};

use moltis_agents::model::{
    AgentToolControls, ChatMessage, CompletionResponse, LlmProvider, ModelMetadata, StreamEvent,
    ToolChoice,
};

use super::super::{
    OpenAiProvider, OpenAiProviderCapabilities, RateLimitPolicy, ReasoningEffortPolicy,
};

impl OpenAiProvider {
    pub fn new(api_key: secrecy::Secret<String>, model: String, base_url: String) -> Self {
        Self::new_with_name(api_key, model, base_url, "openai".into()).with_capabilities(
            OpenAiProviderCapabilities {
                responses_websocket_policy: super::super::ResponsesWebSocketPolicy::OpenAiPlatform,
                responses_required_for_reasoning_tools: true,
                ..OpenAiProviderCapabilities::DEFAULT
            },
        )
    }

    pub fn new_with_name(
        api_key: secrecy::Secret<String>,
        model: String,
        base_url: String,
        provider_name: String,
    ) -> Self {
        let model_capabilities = ModelCapabilities::infer(&model);
        let capabilities = default_capabilities_for_provider(&provider_name);
        Self {
            api_key,
            model,
            base_url,
            provider_name,
            client: crate::shared_http_client(),
            stream_transport: ProviderStreamTransport::Sse,
            wire_api: WireApi::ChatCompletions,
            metadata_cache: tokio::sync::OnceCell::new(),
            tool_mode_override: None,
            reasoning_effort: None,
            cache_retention: moltis_config::CacheRetention::Short,
            strict_tools_override: None,
            temperature: None,
            reasoning_switch: false,
            reasoning_content_override: None,
            capabilities,
            model_capabilities,
            context_window_global: std::collections::HashMap::new(),
            context_window_provider: std::collections::HashMap::new(),
            probe_timeout_secs: None,
            refuses_images: Arc::default(),
            asked_images: Arc::default(),
        }
    }

    #[must_use]
    pub(crate) fn with_capabilities(mut self, capabilities: OpenAiProviderCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    #[must_use]
    pub(crate) fn with_model_capabilities(mut self, capabilities: ModelCapabilities) -> Self {
        self.model_capabilities = capabilities;
        self
    }

    #[must_use]
    pub fn with_cache_retention(mut self, cache_retention: moltis_config::CacheRetention) -> Self {
        self.cache_retention = cache_retention;
        self
    }

    #[must_use]
    pub fn with_stream_transport(mut self, stream_transport: ProviderStreamTransport) -> Self {
        self.stream_transport = stream_transport;
        self
    }

    #[must_use]
    pub fn with_tool_mode(mut self, mode: moltis_config::ToolMode) -> Self {
        self.tool_mode_override = Some(mode);
        self
    }

    #[must_use]
    pub fn with_wire_api(mut self, wire_api: WireApi) -> Self {
        self.wire_api = wire_api;
        self
    }

    #[must_use]
    pub fn with_strict_tools(mut self, strict: bool) -> Self {
        self.strict_tools_override = Some(strict);
        self
    }

    #[must_use]
    pub fn with_temperature(mut self, temperature: Option<f32>) -> Self {
        self.temperature = temperature;
        self
    }

    #[must_use]
    pub fn with_reasoning_switch(mut self, on: bool) -> Self {
        self.reasoning_switch = on;
        self
    }

    #[must_use]
    pub fn with_reasoning_content(mut self, required: bool) -> Self {
        self.reasoning_content_override = Some(required);
        self
    }

    /// Set the completion-based probe timeout override (seconds).
    #[must_use]
    pub fn with_probe_timeout_secs(mut self, secs: Option<u64>) -> Self {
        self.probe_timeout_secs = secs;
        self
    }

    /// Create a copy of this provider with a fresh metadata cache.
    ///
    /// Centralises the field-by-field copy so callers like
    /// `with_reasoning_effort` stay in sync when new fields are added.
    fn fork(&self) -> Self {
        Self {
            api_key: self.api_key.clone(),
            model: self.model.clone(),
            base_url: self.base_url.clone(),
            provider_name: self.provider_name.clone(),
            client: self.client,
            stream_transport: self.stream_transport,
            wire_api: self.wire_api,
            metadata_cache: tokio::sync::OnceCell::new(),
            tool_mode_override: self.tool_mode_override,
            reasoning_effort: self.reasoning_effort,
            cache_retention: self.cache_retention,
            strict_tools_override: self.strict_tools_override,
            temperature: self.temperature,
            reasoning_switch: self.reasoning_switch,
            reasoning_content_override: self.reasoning_content_override,
            capabilities: self.capabilities,
            model_capabilities: self.model_capabilities,
            context_window_global: self.context_window_global.clone(),
            context_window_provider: self.context_window_provider.clone(),
            probe_timeout_secs: self.probe_timeout_secs,
            refuses_images: Arc::clone(&self.refuses_images),
            asked_images: Arc::clone(&self.asked_images),
        }
    }

    /// Set context window override maps extracted from config.
    ///
    /// `global` comes from `[models.<id>].context_window` and
    /// `provider` comes from `[providers.<name>.model_overrides.<id>].context_window`.
    #[must_use]
    pub fn with_context_window_overrides(
        mut self,
        global: std::collections::HashMap<String, u32>,
        provider: std::collections::HashMap<String, u32>,
    ) -> Self {
        self.context_window_global = global;
        self.context_window_provider = provider;
        self
    }

    async fn wait_for_rate_limit_slot(&self) {
        match self.capabilities.rate_limit_policy {
            RateLimitPolicy::None => return,
            RateLimitPolicy::Mistral => {},
        }

        static LAST_RATE_LIMITED_REQUEST: std::sync::OnceLock<
            tokio::sync::Mutex<Option<tokio::time::Instant>>,
        > = std::sync::OnceLock::new();
        const MIN_INTERVAL: Duration = Duration::from_millis(1_250);

        let mut last_request = LAST_RATE_LIMITED_REQUEST
            .get_or_init(|| tokio::sync::Mutex::new(None))
            .lock()
            .await;

        if let Some(last) = *last_request {
            let next_allowed = last + MIN_INTERVAL;
            if next_allowed > tokio::time::Instant::now() {
                tokio::time::sleep_until(next_allowed).await;
            }
        }
        *last_request = Some(tokio::time::Instant::now());
    }

    fn rate_limit_retry_delay(
        &self,
        attempt: usize,
        headers: &reqwest::header::HeaderMap,
    ) -> Option<Duration> {
        match self.capabilities.rate_limit_policy {
            RateLimitPolicy::Mistral if attempt < 2 => {},
            RateLimitPolicy::None | RateLimitPolicy::Mistral => return None,
        }

        let retry_after = retry_after_ms_from_headers(headers)
            .map(Duration::from_millis)
            .unwrap_or_else(|| Duration::from_secs(2_u64.saturating_pow(attempt as u32)));
        Some(retry_after.min(Duration::from_secs(30)))
    }

    /// A server without vision refuses the whole chat for one photo in it: it is asked again
    /// without them. Asked each time, since the server may be started with vision later.
    pub(crate) async fn send_chat_completions_request(
        &self,
        body: &serde_json::Value,
    ) -> reqwest::Result<reqwest::Response> {
        let response = self.post_chat_completions(body).await?;
        if !holds_image(body) {
            return Ok(response);
        }
        if response.status().is_success() {
            self.refuses_images.store(false, Ordering::Relaxed);
            self.asked_images.store(true, Ordering::Relaxed);
            return Ok(response);
        }
        let (status, headers) = (response.status(), response.headers().clone());
        let text = response.text().await?;
        if says_no_vision(&text) {
            self.refuses_images.store(true, Ordering::Relaxed);
            self.asked_images.store(true, Ordering::Relaxed);
            debug!(model = %self.model, "no vision here: asking again without the photos");
            return self.post_chat_completions(&without_images(body)).await;
        }
        // A prompt too long, say: the images were taken into account.
        if status == http::StatusCode::BAD_REQUEST {
            self.refuses_images.store(false, Ordering::Relaxed);
            self.asked_images.store(true, Ordering::Relaxed);
        }
        let mut refused = http::Response::new(text);
        *refused.status_mut() = status;
        *refused.headers_mut() = headers;
        Ok(refused.into())
    }

    async fn post_chat_completions(
        &self,
        body: &serde_json::Value,
    ) -> reqwest::Result<reqwest::Response> {
        let url = self.chat_completions_url();
        for attempt in 0..3 {
            self.wait_for_rate_limit_slot().await;

            let response = self
                .client
                .post(&url)
                .header("Authorization", self.bearer_auth_header())
                .header("content-type", "application/json")
                .json(body)
                .send()
                .await?;

            if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS
                && let Some(delay) = self.rate_limit_retry_delay(attempt, response.headers())
            {
                tracing::debug!(
                    provider = %self.provider_name,
                    model = %self.model,
                    attempt = attempt + 1,
                    delay_ms = delay.as_millis(),
                    "retrying request after rate limit"
                );
                tokio::time::sleep(delay).await;
                continue;
            }

            return Ok(response);
        }

        unreachable!("bounded retry loop always returns from the final attempt")
    }

    pub(crate) fn chat_completions_url(&self) -> String {
        format!(
            "{}/chat/completions",
            self.base_url.trim().trim_end_matches('/')
        )
    }

    pub(crate) fn bearer_auth_header(&self) -> String {
        format!("Bearer {}", self.api_key.expose_secret().trim())
    }

    /// Return the reasoning effort string if configured.
    ///
    /// OpenAI accepts `"low"`, `"medium"`, `"high"`. Levels outside that range
    /// are clamped to the nearest supported value.
    pub(crate) fn reasoning_effort_str(&self) -> Option<&'static str> {
        use moltis_agents::model::ReasoningEffort;
        if self.reasoning_switch && self.reasoning_effort.is_none() {
            return Some("none");
        }
        match self.capabilities.reasoning_effort_policy {
            ReasoningEffortPolicy::Unsupported => None,
            ReasoningEffortPolicy::DeepSeek | ReasoningEffortPolicy::Zai => {
                self.reasoning_effort.map(|e| match e {
                    ReasoningEffort::Minimal | ReasoningEffort::Low => "low",
                    ReasoningEffort::Medium
                    | ReasoningEffort::High
                    | ReasoningEffort::ExtraHigh => "high",
                    ReasoningEffort::Max => "max",
                })
            },
            ReasoningEffortPolicy::KimiMax => self.reasoning_effort.map(|_| "max"),
            ReasoningEffortPolicy::OpenAi => self.reasoning_effort.map(|e| match e {
                ReasoningEffort::Minimal => {
                    tracing::debug!(
                        model = %self.model,
                        "reasoning effort Minimal clamped to \"low\" (OpenAI minimum)"
                    );
                    "low"
                },
                ReasoningEffort::Low => "low",
                ReasoningEffort::Medium => "medium",
                ReasoningEffort::High => "high",
                ReasoningEffort::ExtraHigh | ReasoningEffort::Max => {
                    tracing::debug!(
                        model = %self.model,
                        effort = e.as_str(),
                        "reasoning effort clamped to \"high\" (OpenAI Chat Completions maximum)"
                    );
                    "high"
                },
            }),
        }
    }

    /// Apply `reasoning_effort` for the **Chat Completions** API (used by
    /// `complete()` and `stream_with_tools_sse()`).
    ///
    /// Format: `"reasoning_effort": "high"` (top-level string field).
    pub(crate) fn apply_reasoning_effort_chat(&self, body: &mut serde_json::Value) {
        if let Some(effort) = self.reasoning_effort_str() {
            body["reasoning_effort"] = serde_json::json!(effort);
            if matches!(
                self.capabilities.reasoning_effort_policy,
                ReasoningEffortPolicy::DeepSeek | ReasoningEffortPolicy::Zai
            ) {
                body["thinking"] = serde_json::json!({ "type": "enabled" });
            }
        }
    }

    pub(crate) fn apply_temperature_chat(&self, body: &mut serde_json::Value) {
        if let Some(temperature) = self.temperature {
            body["temperature"] = serde_json::json!(temperature);
        }
    }

    /// Apply `reasoning_effort` for the **Responses** API (used by
    /// `stream_with_tools_websocket()`).
    ///
    /// Format: `"reasoning": { "effort": "high" }` (nested object).
    pub(crate) fn apply_reasoning_effort_responses(&self, body: &mut serde_json::Value) {
        if let Some(effort) = self.reasoning_effort_str() {
            body["reasoning"] = serde_json::json!({ "effort": effort });
        }
    }

    /// Build the HTTP URL for the Responses API (`/responses`).
    ///
    /// If the base URL already ends with `/responses`, use it as-is.
    /// Otherwise derive it as a sibling of `/chat/completions`, ensuring
    /// `/v1` is present — matching the normalization in
    /// `responses_websocket_url`.
    pub(crate) fn responses_sse_url(&self) -> String {
        let base = self.base_url.trim().trim_end_matches('/');
        if base.ends_with("/responses") {
            return base.to_string();
        }
        if let Some(prefix) = base.strip_suffix("/chat/completions") {
            return format!("{prefix}/responses");
        }
        // Ensure /v1 is present, consistent with responses_websocket_url.
        if base.ends_with("/v1") {
            format!("{base}/responses")
        } else {
            format!("{base}/v1/responses")
        }
    }

    fn wire_api_for_request(&self, has_tools: bool) -> WireApi {
        if matches!(self.wire_api, WireApi::Responses)
            || self.model_capabilities.requires_responses_api
            || (self.capabilities.responses_required_for_reasoning_tools
                && has_tools
                && (self.reasoning_effort.is_some()
                    || crate::model_capabilities::is_gpt6_or_newer(&self.model)))
        {
            WireApi::Responses
        } else {
            WireApi::ChatCompletions
        }
    }
}

/// Stands where a photo was, for a model that cannot see it.
const UNSEEN_PHOTO: &str = "[The user sent a photo with this message. You cannot open it right now. Tell the user, in their language: you cannot look at the photo at the moment, it stays in the conversation, and they can ask again later or write what is on it. Do not guess its content, and do nothing that depends on it.]";

/// The words of Splash and of llama-server.
fn says_no_vision(error: &str) -> bool {
    error.contains("image input is not supported")
}

fn is_image(part: &serde_json::Value) -> bool {
    part["type"] == "image_url"
}

fn parts(message: &serde_json::Value) -> &[serde_json::Value] {
    message["content"].as_array().map_or(&[], Vec::as_slice)
}

fn holds_image(body: &serde_json::Value) -> bool {
    body["messages"]
        .as_array()
        .is_some_and(|messages| messages.iter().flat_map(parts).any(is_image))
}

fn without_images(body: &serde_json::Value) -> serde_json::Value {
    let mut fields = serde_json::Map::new();
    for (name, value) in body.as_object().into_iter().flatten() {
        let value = match value.as_array() {
            Some(messages) if name == "messages" => messages.iter().map(without_image).collect(),
            _ => value.clone(),
        };
        fields.insert(name.clone(), value);
    }
    fields.into()
}

/// One line for all the photos of a message.
fn without_image(message: &serde_json::Value) -> serde_json::Value {
    if !parts(message).iter().any(is_image) {
        return message.clone();
    }
    let mut kept: Vec<_> = parts(message)
        .iter()
        .filter(|part| !is_image(part))
        .cloned()
        .collect();
    kept.push(serde_json::json!({ "type": "text", "text": UNSEEN_PHOTO }));
    let mut fields = serde_json::Map::new();
    for (name, value) in message.as_object().into_iter().flatten() {
        if name != "content" {
            fields.insert(name.clone(), value.clone());
        }
    }
    fields.insert("content".into(), kept.into());
    fields.into()
}

fn default_capabilities_for_provider(provider_name: &str) -> OpenAiProviderCapabilities {
    if provider_name == "gemini" {
        return OpenAiProviderCapabilities {
            default_strict_tools: false,
            requires_gemini_tool_call_extra_content: true,
            ..OpenAiProviderCapabilities::DEFAULT
        };
    }

    OpenAiProviderCapabilities::DEFAULT
}

#[async_trait]
impl LlmProvider for OpenAiProvider {
    fn name(&self) -> &str {
        &self.provider_name
    }

    fn reasoning_effort(&self) -> Option<moltis_agents::model::ReasoningEffort> {
        self.reasoning_effort
    }

    fn with_reasoning_effort(
        self: Arc<Self>,
        effort: moltis_agents::model::ReasoningEffort,
    ) -> Option<Arc<dyn LlmProvider>> {
        if matches!(
            self.capabilities.reasoning_effort_policy,
            ReasoningEffortPolicy::Unsupported
        ) {
            return None;
        }
        let mut forked = self.fork();
        forked.reasoning_effort = Some(effort);
        Some(Arc::new(forked))
    }

    fn id(&self) -> &str {
        &self.model
    }

    fn supports_tools(&self) -> bool {
        match self.tool_mode_override {
            Some(moltis_config::ToolMode::Native) => true,
            Some(moltis_config::ToolMode::Text | moltis_config::ToolMode::Off) => false,
            Some(moltis_config::ToolMode::Auto) | None => self.model_capabilities.tools,
        }
    }

    fn tool_mode(&self) -> Option<moltis_config::ToolMode> {
        self.tool_mode_override
    }

    fn context_window(&self) -> u32 {
        let normalized = capability_model_id(&self.model);
        self.context_window_provider
            .get(normalized)
            .or_else(|| self.context_window_global.get(normalized))
            .copied()
            .unwrap_or(self.model_capabilities.context_window)
    }

    fn supports_vision(&self) -> bool {
        self.model_capabilities.vision && !self.refuses_images.load(Ordering::Relaxed)
    }

    fn counts_images(&self) -> bool {
        self.asked_images.load(Ordering::Relaxed) && self.supports_vision()
    }

    async fn model_metadata(&self) -> anyhow::Result<ModelMetadata> {
        let meta = self
            .metadata_cache
            .get_or_try_init(|| async {
                let url = format!("{}/models/{}", self.base_url, self.model);
                debug!(url = %url, model = %self.model, "fetching model metadata");

                let resp = self
                    .client
                    .get(&url)
                    .header(
                        "Authorization",
                        format!("Bearer {}", self.api_key.expose_secret()),
                    )
                    .send()
                    .await?;

                if !resp.status().is_success() {
                    anyhow::bail!(
                        "model metadata API returned HTTP {}",
                        resp.status().as_u16()
                    );
                }

                let body: serde_json::Value = resp.json().await?;

                // OpenAI uses "context_window", some compat providers use "context_length".
                let context_length = body
                    .get("context_window")
                    .or_else(|| body.get("context_length"))
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u32)
                    .unwrap_or_else(|| self.context_window());

                Ok(ModelMetadata {
                    id: body
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&self.model)
                        .to_string(),
                    context_length,
                })
            })
            .await?;
        Ok(meta.clone())
    }

    async fn complete(
        &self,
        messages: &[ChatMessage],
        tools: &[serde_json::Value],
    ) -> anyhow::Result<CompletionResponse> {
        self.complete_with_options(messages, tools, &AgentToolControls::default())
            .await
    }

    async fn complete_with_options(
        &self,
        messages: &[ChatMessage],
        tools: &[serde_json::Value],
        options: &AgentToolControls,
    ) -> anyhow::Result<CompletionResponse> {
        if matches!(
            self.wire_api_for_request(!tools.is_empty()),
            WireApi::Responses
        ) {
            return self.complete_responses(messages, tools, options).await;
        }
        self.complete_chat(messages, tools, options).await
    }

    #[allow(clippy::collapsible_if)]
    fn stream(
        &self,
        messages: Vec<ChatMessage>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        self.stream_with_tools(messages, vec![])
    }

    async fn probe(&self) -> anyhow::Result<()> {
        match self.wire_api {
            WireApi::Responses => self.probe_responses().await,
            WireApi::ChatCompletions => self.probe_chat_completions().await,
        }
    }

    fn probe_timeout(&self) -> Duration {
        self.probe_timeout_duration()
    }

    async fn check_availability(&self) -> anyhow::Result<()> {
        self.check_model_in_catalog().await
    }

    #[allow(clippy::collapsible_if)]
    fn stream_with_tools(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<serde_json::Value>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        self.stream_with_tools_and_options(messages, tools, AgentToolControls::default())
    }

    fn stream_with_tools_and_options(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<serde_json::Value>,
        options: AgentToolControls,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        match (
            self.wire_api_for_request(!tools.is_empty()),
            self.stream_transport,
        ) {
            (WireApi::Responses, ProviderStreamTransport::Sse) => {
                self.stream_responses_sse(messages, tools, options)
            },
            (WireApi::Responses, _) => {
                // WebSocket / Auto both go through the WS path which already
                // uses the responses format.
                self.stream_with_tools_websocket(
                    messages,
                    tools,
                    matches!(self.stream_transport, ProviderStreamTransport::Auto),
                    options,
                    true,
                )
            },
            (WireApi::ChatCompletions, ProviderStreamTransport::Sse) => {
                self.stream_with_tools_sse(messages, tools, options)
            },
            (WireApi::ChatCompletions, ProviderStreamTransport::Websocket) => {
                // WebSocket always uses Responses wire format; SSE fallback
                // uses Chat Completions SSE.
                self.stream_with_tools_websocket(messages, tools, false, options, false)
            },
            (WireApi::ChatCompletions, ProviderStreamTransport::Auto) => {
                self.stream_with_tools_websocket(messages, tools, true, options, false)
            },
        }
    }
}

pub(crate) fn apply_openai_responses_tool_choice(
    body: &mut serde_json::Value,
    options: &AgentToolControls,
) -> anyhow::Result<()> {
    match options.tool_choice.as_ref() {
        None | Some(ToolChoice::Auto) => {
            if body.get("tools").is_some() {
                body["tool_choice"] = serde_json::json!("auto");
            }
        },
        Some(ToolChoice::Any) => {
            if body.get("tools").is_some() {
                body["tool_choice"] = serde_json::json!("required");
            }
        },
        Some(ToolChoice::None) => {
            if let Some(obj) = body.as_object_mut() {
                obj.remove("tools");
            }
        },
        Some(ToolChoice::Tool { name }) => {
            if name.trim().is_empty() {
                anyhow::bail!("forced OpenAI tool_choice requires a tool name");
            }
            if body.get("tools").is_none() {
                anyhow::bail!("forced OpenAI tool_choice requires at least one active tool");
            }
            body["tool_choice"] = serde_json::json!({
                "type": "function",
                "name": name,
            });
        },
    }
    Ok(())
}

/// Apply `tool_choice` for the OpenAI Chat Completions wire format.
///
/// The Chat Completions API uses `{"type": "function", "function": {"name": "..."}}`
/// instead of the Responses API's `{"type": "function", "name": "..."}`.
pub(crate) fn apply_openai_chat_tool_choice(
    body: &mut serde_json::Value,
    options: &AgentToolControls,
) -> anyhow::Result<()> {
    match options.tool_choice.as_ref() {
        None | Some(ToolChoice::Auto) => {
            // Chat Completions doesn't require an explicit tool_choice for auto.
        },
        Some(ToolChoice::Any) => {
            if body.get("tools").is_some() {
                body["tool_choice"] = serde_json::json!("required");
            }
        },
        Some(ToolChoice::None) => {
            if body.get("tools").is_some() {
                body["tool_choice"] = serde_json::json!("none");
            }
        },
        Some(ToolChoice::Tool { name }) => {
            if name.trim().is_empty() {
                anyhow::bail!("forced OpenAI tool_choice requires a tool name");
            }
            if body.get("tools").is_none() {
                anyhow::bail!("forced OpenAI tool_choice requires at least one active tool");
            }
            body["tool_choice"] = serde_json::json!({
                "type": "function",
                "function": { "name": name },
            });
        },
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use {
        super::*,
        moltis_agents::model::{ReasoningEffort, ToolCall, UserContent},
    };

    fn provider() -> OpenAiProvider {
        OpenAiProvider::new_with_name(
            secrecy::Secret::new("k".to_string()),
            "big".to_string(),
            "http://127.0.0.1:1/v1".to_string(),
            "custom-macbook".to_string(),
        )
    }

    #[test]
    fn temperature_is_sent_only_when_set() {
        let mut body = serde_json::json!({});
        provider().apply_temperature_chat(&mut body);
        assert_eq!(body, serde_json::json!({}));
        provider()
            .with_temperature(Some(0.5))
            .apply_temperature_chat(&mut body);
        assert_eq!(body["temperature"], 0.5);
    }

    #[test]
    fn a_reasoning_switch_says_none_when_off() {
        let mut switch = provider().with_reasoning_switch(true);
        let mut body = serde_json::json!({});
        switch.apply_reasoning_effort_chat(&mut body);
        assert_eq!(body["reasoning_effort"], "none");
        switch.reasoning_effort = Some(ReasoningEffort::High);
        let on = switch.fork();
        on.apply_reasoning_effort_chat(&mut body);
        assert_eq!(body["reasoning_effort"], "high");

        let mut body = serde_json::json!({});
        provider().apply_reasoning_effort_chat(&mut body);
        assert!(body.get("reasoning_effort").is_none());
    }

    #[test]
    fn nearai_does_not_accept_reasoning_effort_suffixes() {
        let provider = Arc::new(
            OpenAiProvider::new_with_name(
                secrecy::Secret::new("test-key".to_string()),
                "openai/gpt-oss-120b".to_string(),
                "https://cloud-api.near.ai/v1".to_string(),
                "nearai".to_string(),
            )
            .with_capabilities(OpenAiProviderCapabilities {
                reasoning_effort_policy: ReasoningEffortPolicy::Unsupported,
                ..OpenAiProviderCapabilities::DEFAULT
            }),
        );

        assert!(
            provider
                .with_reasoning_effort(ReasoningEffort::High)
                .is_none(),
            "NEAR AI Cloud does not support the OpenAI reasoning_effort field"
        );
    }

    #[test]
    fn custom_provider_with_nearai_url_keeps_default_reasoning_effort_support() {
        let provider = Arc::new(OpenAiProvider::new_with_name(
            secrecy::Secret::new("test-key".to_string()),
            "openai/gpt-oss-120b".to_string(),
            "https://cloud-api.near.ai/v1".to_string(),
            "custom-nearai".to_string(),
        ));

        assert!(
            provider
                .with_reasoning_effort(ReasoningEffort::High)
                .is_some(),
            "provider URLs must not enable provider-specific reasoning behavior"
        );
    }

    #[test]
    fn openai_gpt_5_6_reasoning_with_tools_uses_responses_api() {
        for model in ["gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna"] {
            let mut provider = OpenAiProvider::new(
                secrecy::Secret::new("test-key".to_string()),
                model.to_string(),
                "https://api.openai.com/v1".to_string(),
            );
            provider.reasoning_effort = Some(ReasoningEffort::High);

            assert_eq!(
                provider.wire_api_for_request(true),
                WireApi::Responses,
                "{model}",
            );
            assert_eq!(
                provider.wire_api_for_request(false),
                WireApi::ChatCompletions,
                "{model}",
            );
        }
    }

    #[test]
    fn openai_tools_without_reasoning_keep_configured_chat_api() {
        let provider = OpenAiProvider::new(
            secrecy::Secret::new("test-key".to_string()),
            "gpt-5.6-sol".to_string(),
            "https://api.openai.com/v1".to_string(),
        );

        assert_eq!(
            provider.wire_api_for_request(true),
            WireApi::ChatCompletions
        );
    }

    #[test]
    fn openai_gpt_6_with_tools_uses_responses_api_even_without_explicit_effort() {
        for model in ["gpt-6-luna", "gpt-6.2-sol", "gpt-6.2-astra"] {
            let provider = OpenAiProvider::new(
                secrecy::Secret::new("test-key".to_string()),
                model.to_string(),
                "https://api.openai.com/v1".to_string(),
            );

            assert_eq!(
                provider.wire_api_for_request(true),
                WireApi::Responses,
                "{model} with tools should route to Responses API"
            );
            assert_eq!(
                provider.wire_api_for_request(false),
                WireApi::ChatCompletions,
                "{model} without tools keeps default ChatCompletions"
            );

            let explicit_responses = provider.with_wire_api(WireApi::Responses);
            assert_eq!(
                explicit_responses.wire_api_for_request(false),
                WireApi::Responses,
                "{model} with explicit wire_api=responses always uses Responses"
            );
        }
    }

    #[test]
    fn compatible_provider_does_not_switch_wire_api_implicitly() {
        for model in ["gpt-5.6-sol", "gpt-6-luna"] {
            let mut provider = OpenAiProvider::new_with_name(
                secrecy::Secret::new("test-key".to_string()),
                model.to_string(),
                "https://example.com/v1".to_string(),
                "custom-openai".to_string(),
            );
            provider.reasoning_effort = Some(ReasoningEffort::High);

            assert_eq!(
                provider.wire_api_for_request(true),
                WireApi::ChatCompletions,
                "{model}"
            );
        }
    }

    #[test]
    fn context_window_uses_discovered_capabilities_before_heuristics() {
        let mut capabilities = ModelCapabilities::infer("custom-context-model");
        capabilities.context_window = 321_000;
        let provider = OpenAiProvider::new_with_name(
            secrecy::Secret::new("test-key".to_string()),
            "custom-context-model".to_string(),
            "https://example.com/v1".to_string(),
            "custom-provider".to_string(),
        )
        .with_model_capabilities(capabilities);

        assert_eq!(provider.context_window(), 321_000);
    }

    #[test]
    fn context_window_config_override_beats_discovered_capabilities() {
        let mut capabilities = ModelCapabilities::infer("custom-context-model");
        capabilities.context_window = 321_000;
        let provider = OpenAiProvider::new_with_name(
            secrecy::Secret::new("test-key".to_string()),
            "custom-context-model".to_string(),
            "https://example.com/v1".to_string(),
            "custom-provider".to_string(),
        )
        .with_model_capabilities(capabilities)
        .with_context_window_overrides(
            std::collections::HashMap::from([("custom-context-model".to_string(), 654_000)]),
            std::collections::HashMap::new(),
        );

        assert_eq!(provider.context_window(), 654_000);
    }

    #[tokio::test]
    async fn a_server_without_vision_is_asked_again_without_the_photos() {
        use {
            axum::{Json, Router, http::StatusCode, routing::post},
            moltis_agents::model::ContentPart,
            std::sync::Mutex,
        };
        let asked = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
        let error = Arc::new(Mutex::new(""));
        let (seen, answer) = (Arc::clone(&asked), Arc::clone(&error));
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(body): Json<serde_json::Value>| async move {
                let photo = body.to_string().contains("image_url");
                seen.lock().unwrap().push(body);
                let error = *answer.lock().unwrap();
                if photo && !error.is_empty() {
                    return (StatusCode::BAD_REQUEST, error.to_string());
                }
                let reply = serde_json::json!({ "choices": [{ "message": { "content": "ok" } }] });
                (StatusCode::OK, reply.to_string())
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut server = OpenAiProvider::new_with_name(
            secrecy::Secret::new("k".into()),
            "qwen3.5-4b".into(),
            url,
            "custom-splash".into(),
        );
        let photo = || ContentPart::Image {
            media_type: "image/jpeg".into(),
            data: "AAAA".into(),
        };
        let chat = [
            ChatMessage::user_multimodal(vec![
                ContentPart::Text("what is this".into()),
                photo(),
                photo(),
            ]),
            ChatMessage::assistant("a letter"),
            ChatMessage::user("and tomorrow?"),
        ];

        *error.lock().unwrap() =
            "image input is not supported: this model is serving without vision";

        // More photos than its context would hold, before it has said that it does not see.
        server
            .context_window_global
            .insert("qwen3.5-4b".into(), 32_768);
        *error.lock().unwrap() =
            "image input is not supported: this model is serving without vision";
        let large = || ContentPart::Image {
            media_type: "image/jpeg".into(),
            data: "A".repeat(100_000),
        };
        // The size is only looked at once a tool has answered.
        let mut history = vec![
            ChatMessage::user("what is planned?"),
            ChatMessage::assistant_with_tools(None, vec![ToolCall {
                id: "call_1".into(),
                name: "calendar".into(),
                arguments: serde_json::json!({}),
                argument_diagnostic: None,
                metadata: None,
            }]),
            ChatMessage::tool("call_1", "nothing"),
        ];
        for _ in 0..14 {
            history.push(ChatMessage::user_multimodal(vec![large()]));
            history.push(ChatMessage::assistant("a letter"));
        }
        let server = Arc::new(server);
        assert!(server.supports_vision() && !server.counts_images());
        moltis_agents::runner::run_agent_loop(
            server.clone(),
            &moltis_agents::tool_registry::ToolRegistry::new(),
            "",
            &UserContent::text("and tomorrow?"),
            None,
            Some(history),
        )
        .await
        .unwrap();
        assert_eq!(asked.lock().unwrap().split_off(0).len(), 2);

        let answered = server.complete(&chat, &[]).await.unwrap();
        assert!(!server.counts_images());
        assert_eq!(answered.text.as_deref(), Some("ok"));
        assert!(!server.supports_vision());
        assert!(!server.fork().supports_vision());
        let sent = asked.lock().unwrap().split_off(0);
        assert_eq!(sent.len(), 2);
        let parts = sent[1]["messages"][0]["content"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0]["text"], "what is this");
        assert_eq!(parts[1]["text"], UNSEEN_PHOTO);
        assert_eq!(sent[1]["messages"][2], sent[0]["messages"][2]);

        // Another error is given as it is.
        *error.lock().unwrap() = "prompt too long";
        let refused = server.complete(&chat, &[]).await.unwrap_err();
        assert!(refused.to_string().contains("prompt too long"));
        assert_eq!(asked.lock().unwrap().split_off(0).len(), 1);
        assert!(server.counts_images());

        // Started again with vision.
        *error.lock().unwrap() = "";
        server.complete(&chat, &[]).await.unwrap();
        assert_eq!(asked.lock().unwrap().len(), 1);
        assert!(server.supports_vision());
    }
}

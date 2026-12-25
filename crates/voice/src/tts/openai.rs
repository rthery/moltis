//! OpenAI TTS provider implementation.
//!
//! OpenAI offers text-to-speech with multiple voices and two quality tiers:
//! - tts-1: Optimized for real-time, lower latency
//! - tts-1-hd: Higher quality, slightly higher latency

use {
    anyhow::{Context, Result, anyhow},
    async_trait::async_trait,
    futures::{StreamExt, TryStreamExt},
    reqwest::{
        Client,
        header::{CONTENT_TYPE, HeaderValue},
    },
    secrecy::{ExposeSecret, Secret},
    serde::Serialize,
};

use super::{AudioFormat, AudioOutput, AudioStream, SynthesizeRequest, TtsProvider, Voice};

/// OpenAI API base URL.
const API_BASE: &str = "https://api.openai.com/v1";

/// Default voice.
const DEFAULT_VOICE: &str = "alloy";

/// Default model (real-time optimized).
const DEFAULT_MODEL: &str = "tts-1";

/// Available OpenAI TTS voices.
const VOICES: &[(&str, &str)] = &[
    ("alloy", "Alloy - Neutral, balanced"),
    ("echo", "Echo - Warm, conversational"),
    ("fable", "Fable - Expressive, storytelling"),
    ("onyx", "Onyx - Deep, authoritative"),
    ("nova", "Nova - Friendly, upbeat"),
    ("shimmer", "Shimmer - Soft, gentle"),
];

/// OpenAI TTS provider.
#[derive(Clone)]
pub struct OpenAiTts {
    client: Client,
    api_key: Option<Secret<String>>,
    base_url: String,
    default_voice: String,
    default_model: String,
}

impl std::fmt::Debug for OpenAiTts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiTts")
            .field("api_key", &"[REDACTED]")
            .field("base_url", &self.base_url)
            .field("default_voice", &self.default_voice)
            .field("default_model", &self.default_model)
            .finish()
    }
}

impl Default for OpenAiTts {
    fn default() -> Self {
        Self::new(None)
    }
}

impl OpenAiTts {
    fn normalize_base_url(base_url: Option<String>) -> String {
        base_url
            .map(|url| url.trim_end_matches('/').to_string())
            .unwrap_or_else(|| API_BASE.into())
    }

    /// Create a new OpenAI TTS provider.
    #[must_use]
    pub fn new(api_key: Option<Secret<String>>) -> Self {
        Self {
            client: Client::new(),
            api_key,
            base_url: Self::normalize_base_url(None),
            default_voice: DEFAULT_VOICE.into(),
            default_model: DEFAULT_MODEL.into(),
        }
    }

    /// Create with custom default voice, model, and optional base URL.
    #[must_use]
    pub fn with_defaults(
        api_key: Option<Secret<String>>,
        base_url: Option<String>,
        voice: Option<String>,
        model: Option<String>,
    ) -> Self {
        Self {
            client: Client::new(),
            api_key,
            base_url: Self::normalize_base_url(base_url),
            default_voice: voice.unwrap_or_else(|| DEFAULT_VOICE.into()),
            default_model: model.unwrap_or_else(|| DEFAULT_MODEL.into()),
        }
    }

    /// Map audio format to OpenAI response format.
    fn response_format(format: AudioFormat) -> &'static str {
        match format {
            AudioFormat::Mp3 => "mp3",
            AudioFormat::Opus | AudioFormat::Webm => "opus",
            AudioFormat::Aac => "aac",
            AudioFormat::Pcm => "pcm",
            AudioFormat::Wav => "wav",
        }
    }

    async fn request(
        &self,
        request: &SynthesizeRequest,
        format: &'static str,
        stream: Option<bool>,
    ) -> Result<reqwest::Response> {
        let voice = request.voice_id.as_deref().unwrap_or(&self.default_voice);
        let model = request.model.as_deref().unwrap_or(&self.default_model);
        let body = TtsRequest {
            model,
            input: &request.text,
            voice,
            response_format: Some(format),
            speed: request.speed,
            instructions: request.instructions.as_deref(),
            stream,
        };

        let mut req = self
            .client
            .post(format!("{}/audio/speech", self.base_url))
            .header("Content-Type", "application/json")
            .json(&body);

        // Only add auth header if an API key is configured (local servers skip auth).
        if let Some(api_key) = &self.api_key {
            req = req.header(
                "Authorization",
                format!("Bearer {}", api_key.expose_secret()),
            );
        }

        let response = req
            .send()
            .await
            .context("failed to send OpenAI TTS request")?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(anyhow!("OpenAI TTS request failed: {} - {}", status, body));
        }

        Ok(response)
    }
}

/// Whether an answer is 24 kHz mono samples. One that does not say is trusted.
fn is_raw_speech(content_type: Option<&HeaderValue>) -> bool {
    let Some(content_type) = content_type else {
        return true;
    };
    let mut parts = content_type.to_str().unwrap_or_default().split(';');
    let kind = parts.next().unwrap_or_default().trim();
    ["audio/pcm", "audio/x-pcm", "application/octet-stream"]
        .iter()
        .any(|raw| kind.eq_ignore_ascii_case(raw))
        && parts
            .filter_map(|part| part.split_once('='))
            .all(|(name, value)| {
                let value = value.trim().trim_matches('"');
                match name.trim().to_ascii_lowercase().as_str() {
                    "rate" => value == "24000",
                    "channels" => value == "1",
                    _ => true,
                }
            })
}

#[async_trait]
impl TtsProvider for OpenAiTts {
    fn id(&self) -> &'static str {
        "openai"
    }

    fn name(&self) -> &'static str {
        "OpenAI"
    }

    fn is_configured(&self) -> bool {
        // Configured if API key is set, or if using a custom base URL (local servers
        // like Chatterbox don't require auth).
        self.api_key.is_some() || self.base_url != API_BASE
    }

    async fn voices(&self) -> Result<Vec<Voice>> {
        // OpenAI has a fixed set of voices, no API call needed
        Ok(VOICES
            .iter()
            .map(|(id, desc)| Voice {
                id: (*id).to_string(),
                name: (*id).to_string(),
                description: Some((*desc).to_string()),
                preview_url: None,
            })
            .collect())
    }

    async fn synthesize(&self, request: SynthesizeRequest) -> Result<AudioOutput> {
        let response = self
            .request(&request, Self::response_format(request.output_format), None)
            .await?;

        let data = response
            .bytes()
            .await
            .context("failed to read OpenAI TTS response")?;

        Ok(AudioOutput {
            data,
            format: request.output_format,
            duration_ms: None,
        })
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    async fn synthesize_stream(&self, request: SynthesizeRequest) -> Result<Option<AudioStream>> {
        // OpenAI streams without being asked; local servers use this field.
        let stream = (self.base_url != API_BASE).then_some(true);
        let response = self
            .request(&request, Self::response_format(AudioFormat::Pcm), stream)
            .await?;
        if !is_raw_speech(response.headers().get(CONTENT_TYPE)) {
            return Ok(None);
        }
        Ok(Some(
            response
                .bytes_stream()
                .map_err(|e| anyhow!(e).context("speech stream cut"))
                .boxed(),
        ))
    }
}

// ── API Types ──────────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
struct TtsRequest<'a> {
    model: &'a str,
    input: &'a str,
    voice: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    speed: Option<f32>,
    /// Voice persona instructions (supported by gpt-4o-mini-tts and newer).
    #[serde(skip_serializing_if = "Option::is_none")]
    instructions: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream: Option<bool>,
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use {
        super::*,
        wiremock::{
            Mock, MockServer, ResponseTemplate,
            matchers::{body_partial_json, path},
        },
    };

    #[test]
    fn test_provider_metadata() {
        let provider = OpenAiTts::new(None);
        assert_eq!(provider.id(), "openai");
        assert_eq!(provider.name(), "OpenAI");
        assert!(!provider.is_configured());
        assert!(!provider.supports_ssml());

        let configured = OpenAiTts::new(Some(Secret::new("test-key".into())));
        assert!(configured.is_configured());
    }

    #[test]
    fn test_response_format() {
        assert_eq!(OpenAiTts::response_format(AudioFormat::Mp3), "mp3");
        assert_eq!(OpenAiTts::response_format(AudioFormat::Opus), "opus");
        assert_eq!(OpenAiTts::response_format(AudioFormat::Aac), "aac");
        assert_eq!(OpenAiTts::response_format(AudioFormat::Pcm), "pcm");
        assert_eq!(OpenAiTts::response_format(AudioFormat::Wav), "wav");
    }

    #[test]
    fn test_debug_redacts_api_key() {
        let provider = OpenAiTts::new(Some(Secret::new("super-secret-key".into())));
        let debug_output = format!("{:?}", provider);
        assert!(debug_output.contains("[REDACTED]"));
        assert!(!debug_output.contains("super-secret-key"));
    }

    #[tokio::test]
    async fn test_voices_returns_all_voices() {
        let provider = OpenAiTts::new(None);
        let voices = provider.voices().await.unwrap();

        assert_eq!(voices.len(), VOICES.len());
        assert!(voices.iter().any(|v| v.id == "alloy"));
        assert!(voices.iter().any(|v| v.id == "nova"));
    }

    #[tokio::test]
    async fn test_synthesize_without_api_key() {
        let provider = OpenAiTts::new(None);
        let request = SynthesizeRequest {
            text: "Hello".into(),
            ..Default::default()
        };

        // Without API key and default base URL, the request will fail
        // (either connection error or auth rejection from OpenAI).
        let result = provider.synthesize(request).await;
        assert!(result.is_err());
    }

    #[test]
    fn test_with_defaults() {
        let provider = OpenAiTts::with_defaults(
            Some(Secret::new("key".into())),
            None,
            Some("nova".into()),
            Some("tts-1-hd".into()),
        );
        assert_eq!(provider.default_voice, "nova");
        assert_eq!(provider.default_model, "tts-1-hd");
        assert_eq!(provider.base_url, API_BASE);
    }

    #[test]
    fn test_with_custom_base_url() {
        let provider =
            OpenAiTts::with_defaults(None, Some("http://10.1.2.30:8003".into()), None, None);
        assert!(provider.is_configured());
        assert_eq!(provider.base_url, "http://10.1.2.30:8003");
    }

    #[test]
    fn test_with_custom_base_url_trims_trailing_slash() {
        let provider =
            OpenAiTts::with_defaults(None, Some("http://10.1.2.30:8003/".into()), None, None);
        assert_eq!(provider.base_url, "http://10.1.2.30:8003");
    }

    #[test]
    fn test_tts_request_serialization() {
        let request = TtsRequest {
            model: "tts-1",
            input: "Hello world",
            voice: "alloy",
            response_format: Some("mp3"),
            speed: Some(1.5),
            instructions: None,
            stream: None,
        };

        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("\"model\":\"tts-1\""));
        assert!(json.contains("\"input\":\"Hello world\""));
        assert!(json.contains("\"voice\":\"alloy\""));
        assert!(json.contains("\"speed\":1.5"));
        assert!(!json.contains("instructions"));
    }

    #[test]
    fn test_tts_request_with_instructions() {
        let request = TtsRequest {
            model: "gpt-4o-mini-tts",
            input: "Good evening, sir.",
            voice: "cedar",
            response_format: Some("mp3"),
            speed: None,
            instructions: Some("Speak as a wise British butler with dry wit."),
            stream: None,
        };

        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("\"instructions\":\"Speak as a wise British butler"));
    }

    #[tokio::test]
    async fn a_local_server_is_asked_to_stream_raw_samples() {
        let server = MockServer::start().await;
        Mock::given(path("/audio/speech"))
            .and(body_partial_json(
                serde_json::json!({ "input": "Bonjour", "voice": "fr", "response_format": "pcm", "stream": true }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_bytes([1, 2, 3, 4]))
            .mount(&server)
            .await;
        let provider = OpenAiTts::with_defaults(None, Some(server.uri()), Some("fr".into()), None);
        let request = SynthesizeRequest {
            text: "Bonjour".into(),
            output_format: AudioFormat::Wav,
            ..Default::default()
        };

        let chunks: Vec<_> = provider
            .synthesize_stream(request)
            .await
            .unwrap()
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        assert_eq!(chunks.concat(), [1, 2, 3, 4]);

        let refused = provider.synthesize_stream(SynthesizeRequest::default());
        assert!(refused.await.is_err(), "a 404 is an error, not sound");
    }

    #[tokio::test]
    async fn another_kind_of_sound_is_not_played_as_raw_samples() {
        for (kind, raw) in [
            ("audio/pcm", true),
            ("audio/PCM; rate=24000; channels=1", true),
            ("application/octet-stream", true),
            ("audio/pcm;rate=16000", false),
            ("audio/pcm;rate=24000;channels=2", false),
            ("audio/L16;rate=24000", false),
            ("audio/wav", false),
            ("audio/mpeg", false),
            ("application/json", false),
        ] {
            let server = MockServer::start().await;
            Mock::given(path("/audio/speech"))
                .respond_with(ResponseTemplate::new(200).set_body_raw([1, 2], kind))
                .mount(&server)
                .await;
            let provider = OpenAiTts::with_defaults(None, Some(server.uri()), None, None);
            let stream = provider
                .synthesize_stream(SynthesizeRequest::default())
                .await
                .unwrap();
            assert_eq!(stream.is_some(), raw, "{kind}");
        }
        assert!(is_raw_speech(None));
    }
}

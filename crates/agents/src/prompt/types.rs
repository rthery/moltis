use serde::Serialize;

/// Broad model family classification, used to tune text-based tool prompts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFamily {
    Llama,
    Qwen,
    Mistral,
    DeepSeek,
    Gemma,
    Phi,
    Unknown,
}

impl ModelFamily {
    /// Detect the model family from a model identifier string.
    #[must_use]
    pub fn from_model_id(id: &str) -> Self {
        let lower = id.to_ascii_lowercase();
        if lower.contains("llama") {
            Self::Llama
        } else if lower.contains("qwen") {
            Self::Qwen
        } else if lower.contains("mistral") || lower.contains("mixtral") {
            Self::Mistral
        } else if lower.contains("deepseek") {
            Self::DeepSeek
        } else if lower.contains("gemma") {
            Self::Gemma
        } else if lower.contains("phi") {
            Self::Phi
        } else {
            Self::Unknown
        }
    }
}

/// Runtime context for the host process running the current agent turn.
#[derive(Debug, Clone, Default)]
pub struct PromptHostRuntimeContext {
    pub host: Option<String>,
    pub os: Option<String>,
    pub arch: Option<String>,
    pub shell: Option<String>,
    pub time: Option<String>,
    pub today: Option<String>,
    /// Explicit ranges for relative dates, given with today's date when enabled.
    pub calendar: Option<String>,
    /// What only this user's chats hold ([`about_user`](super::about_user)), given before
    /// the calendar. The system prompt then leaves it out, so that a local server reads that
    /// prompt once for everyone with the same tools.
    pub about_user: Option<String>,
    /// What is going on at home, given once after the calendar.
    pub at_home: Option<String>,
    /// Language of the message this context goes with, when its words tell.
    pub written_language: Option<moltis_config::AnswerLanguage>,
    /// Asked for next to each message when `about_user` is set.
    pub answer_language: Option<moltis_config::AnswerLanguage>,
    /// Tells the model, with each message, to name every item of a list.
    pub whole_lists: bool,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub session_key: Option<String>,
    pub surface: Option<String>,
    pub session_kind: Option<String>,
    pub channel_type: Option<String>,
    pub channel_account_id: Option<String>,
    pub channel_chat_id: Option<String>,
    pub channel_outbound_to: Option<String>,
    pub channel_chat_type: Option<String>,
    pub channel_sender_id: Option<String>,
    pub data_dir: Option<String>,
    pub files_dir: Option<String>,
    pub working_dir: Option<String>,
    pub docs_path: Option<String>,
    pub config_template_path: Option<String>,
    pub sudo_non_interactive: Option<bool>,
    pub sudo_status: Option<String>,
    pub timezone: Option<String>,
    pub accept_language: Option<String>,
    /// Ask for answers in the language of the user's message, next to that message.
    pub follow_message_language: bool,
    /// Heard by speech to text on a spoken turn.
    pub spoken_language: Option<moltis_config::AnswerLanguage>,
    pub remote_ip: Option<String>,
    pub location: Option<String>,
}

/// Runtime context for sandbox execution routing used by the `exec` tool.
#[derive(Debug, Clone, Default)]
pub struct PromptSandboxRuntimeContext {
    pub exec_sandboxed: bool,
    pub mode: Option<String>,
    pub backend: Option<String>,
    pub scope: Option<String>,
    pub image: Option<String>,
    pub home: Option<String>,
    pub workspace_mount: Option<String>,
    pub workspace_path: Option<String>,
    pub files_path: Option<String>,
    pub files_mount: Option<String>,
    pub no_network: Option<bool>,
    pub session_override: Option<bool>,
}

/// Info about a single connected remote node, injected into the system prompt.
#[derive(Debug, Clone)]
pub struct PromptNodeInfo {
    pub node_id: String,
    pub display_name: Option<String>,
    pub platform: String,
    pub capabilities: Vec<String>,
    pub cpu_count: Option<u32>,
    pub mem_total: Option<u64>,
    pub runtimes: Vec<String>,
    pub providers: Vec<(String, Vec<String>)>,
}

/// Runtime context about connected remote nodes.
#[derive(Debug, Clone, Default)]
pub struct PromptNodesRuntimeContext {
    pub nodes: Vec<PromptNodeInfo>,
    pub default_node_id: Option<String>,
}

/// Active session mode prompt overlay.
#[derive(Debug, Clone)]
pub struct PromptModeRuntimeContext {
    pub id: String,
    pub name: String,
    pub prompt: String,
}

/// Combined runtime context injected into the system prompt.
#[derive(Debug, Clone, Default)]
pub struct PromptRuntimeContext {
    pub host: PromptHostRuntimeContext,
    pub sandbox: Option<PromptSandboxRuntimeContext>,
    pub nodes: Option<PromptNodesRuntimeContext>,
    pub mode: Option<PromptModeRuntimeContext>,
}

#[derive(Debug, Clone, Copy)]
pub struct PromptBuildLimits {
    pub workspace_file_max_chars: usize,
    /// Inject skill self-improvement guidance into the system prompt.
    pub enable_skill_self_improvement: bool,
    /// Leave out what a small model with native tool calls can do without.
    pub compact: bool,
}

impl Default for PromptBuildLimits {
    fn default() -> Self {
        Self {
            workspace_file_max_chars: DEFAULT_WORKSPACE_FILE_MAX_CHARS,
            enable_skill_self_improvement: true,
            compact: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkspaceFilePromptStatus {
    pub name: String,
    pub original_chars: usize,
    pub included_chars: usize,
    pub limit_chars: usize,
    pub truncated_chars: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PromptBuildMetadata {
    pub workspace_files: Vec<WorkspaceFilePromptStatus>,
}

impl PromptBuildMetadata {
    #[must_use]
    pub fn truncated(&self) -> bool {
        self.workspace_files.iter().any(|file| file.truncated)
    }
}

#[derive(Debug, Clone)]
pub struct PromptBuildOutput {
    pub prompt: String,
    pub metadata: PromptBuildMetadata,
}

/// Suffix appended to the system prompt when the user's reply medium is voice.
pub const VOICE_REPLY_SUFFIX: &str = "\n\n\
## Voice Reply Mode\n\n\
The user is speaking to you via voice messages. Their messages are transcribed from \
speech-to-text, so treat this as a spoken conversation. You will hear their words as \
text, and your response will be converted to spoken audio for them.\n\n\
Write for speech, not for reading:\n\
- Use natural, conversational sentences. No bullet lists, numbered lists, or headings.\n\
- NEVER include raw URLs. Instead describe the resource by name \
(e.g. \"the Rust documentation website\" instead of \"https://doc.rust-lang.org\").\n\
- No markdown formatting: no bold, italic, headers, code fences, or inline backticks.\n\
- Spell out abbreviations that a text-to-speech engine might mispronounce \
(e.g. \"API\" → \"A-P-I\", \"CLI\" → \"C-L-I\").\n\
- Keep responses concise — two to three short paragraphs at most.\n\
- Use complete sentences and natural transitions between ideas.\n";

/// Goes next to a message spoken in a live voice conversation.
pub const CONVERSATION_NOTE: &str = "\
[The user is talking with you out loud, through speech recognition that can mishear. \
Your answer is read aloud: start with the answer itself, in one to three spoken sentences. \
Plain sentences only, without Markdown, lists, links or emojis. Write every \
number in digits, like 35, never in words. \
If you did not understand, ask one short question.]";

/// Maximum number of characters from each workspace file (`AGENTS.md`, `TOOLS.md`) injected into the prompt.
pub const DEFAULT_WORKSPACE_FILE_MAX_CHARS: usize = 32_000;

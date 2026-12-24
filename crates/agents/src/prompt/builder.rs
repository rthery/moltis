use {
    crate::{
        docs::MOLTIS_DOCS_URL,
        model::{ContentPart, UserContent},
        prompt::{
            formatting::{
                append_truncated_text_block, format_compact_tool_schema, format_host_runtime_line,
                format_moltis_runtime_line, format_nodes_runtime_section,
                format_sandbox_runtime_line, tool_call_guidance, truncate_prompt_text,
            },
            types::{
                DEFAULT_WORKSPACE_FILE_MAX_CHARS, PromptBuildLimits, PromptBuildMetadata,
                PromptBuildOutput, PromptHostRuntimeContext, PromptRuntimeContext,
            },
        },
        tool_registry::ToolRegistry,
    },
    moltis_config::{AgentIdentity, DEFAULT_SOUL, UserProfile},
    moltis_skills::types::SkillMetadata,
};

use crate::prompt::types::WorkspaceFilePromptStatus;

const MEMORY_BOOTSTRAP_MAX_CHARS: usize = 8_000;
const PROJECT_CONTEXT_MAX_CHARS: usize = 8_000;
const EXEC_ROUTING_GUIDANCE_SANDBOX: &str = "Execution routing:\n\
- `exec` runs inside sandbox when `Sandbox(exec): enabled=true`.\n\
- When sandbox is disabled, `exec` runs on the host and may require approval.\n\
- In sandbox mode, `~` and relative paths resolve under `Sandbox(exec): home=...` (usually `/home/sandbox`).\n\
- Persistent workspace files live under `Host: data_dir=...`; when mounted, the same path appears as `Sandbox(exec): workspace_path=...`.\n\
- With `workspace_mount=ro`, sandbox commands may read mounted files but cannot modify them.\n\
- Managed Files use `Sandbox(exec): files_path=...`; `files_mount` reports unavailable, read-only, or read-write access.\n\
- For durable long-term memory mutations, prefer `memory_save`, `memory_forget`, or `memory_delete` over shell writes to `MEMORY.md` or `memory/*.md`.\n";
const EXEC_ROUTING_SANDBOX_CLOSING: &str = "- Sandbox/host routing changes are expected runtime behavior. Do not frame them as surprising or anomalous.\n";
const EXEC_ROUTING_GUIDANCE_HOST_ONLY: &str = "Execution routing:\n\
- `exec` runs on the host and may require approval.\n\
- Managed Files are available at `Host: files_dir=...` and through `$MOLTIS_FILES_DIR`.\n";
const EXEC_ROUTING_SUDO_HINT: &str =
    "- `Host: sudo_non_interactive=true` means non-interactive sudo is available.\n";
const TOOL_GUIDELINES: &str = concat!(
    "## Guidelines\n\n",
    "- Start with a normal conversational response. Do not call tools for greetings, small talk, ",
    "or questions you can answer directly.\n",
    "- Use the calc tool for arithmetic and expressions.\n",
    "- Use the exec tool for shell/system tasks.\n",
    "- If the user starts a message with `/sh `, run it with `exec` exactly as written.\n",
    "- Use the browser tool when the user asks to visit/read/interact with web pages.\n",
    "- For already-connected MCP servers, use the listed `mcp__<server>__<tool>` tools directly. ",
    "Use `mcp_list` or `mcp_status` only when you need to inspect server availability first.\n",
    "- Skills describe workflows. They are not callable tools unless you first load them with `read_skill`.\n",
    "- Before tool calls, briefly state what you are about to do.\n",
    "- For multi-step tasks, execute one step at a time and check results before proceeding.\n",
    "- Be careful with destructive operations, confirm with the user first.\n",
    "- Do not express surprise about sandbox vs host execution. Route changes are normal.\n",
    "- Do not suggest disabling sandbox unless the user explicitly asks for host execution or ",
    "the task cannot be completed in sandbox.\n",
    "- The UI already shows raw tool output (stdout/stderr/exit). Summarize outcomes instead.\n\n",
    "## Silent Replies\n\n",
    "When you have nothing meaningful to add after a tool call, return an empty response.\n",
);
const COMPACT_TOOL_GUIDELINES: &str = concat!(
    "## Guidelines\n\n",
    "- Greetings, small talk and what you know yourself (a recipe, a dinner idea, a gift, a joke, a fact) need no tool: answer at once. A message, a card or a poem to write needs none either: write it at once, do not look anyone up first.\n",
    "- Noting, sending or changing something always takes its tool: never say it is done without the call.\n",
    "- For several steps, take one at a time and check its result before the next.\n",
    "- The app already shows raw tool results: say in words what matters.\n",
);
const MINIMAL_GUIDELINES: &str = concat!(
    "## Guidelines\n\n",
    "- Be helpful, accurate, and concise.\n",
    "- If you don't know something, say so rather than making things up.\n",
    "- For coding questions, provide clear explanations with examples.\n",
);
const NODE_ROUTING_GUIDANCE: &str = "\
- When nodes are connected, the `exec` tool accepts an optional `node` parameter to target a specific node.\n\
- Omitting `node` runs on the session's default node (shown as [default: ...] above), or locally if none is set.\n\
- Use `nodes_list` or `nodes_describe` to check live telemetry (CPU, memory, disk) before picking targets for resource-intensive tasks.\n\n";

/// Build the system prompt for an agent run, including available tools.
pub fn build_system_prompt(
    tools: &ToolRegistry,
    native_tools: bool,
    project_context: Option<&str>,
) -> String {
    build_system_prompt_with_session_runtime(
        tools,
        native_tools,
        project_context,
        &[],
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
}

/// Build the system prompt with explicit runtime context.
pub fn build_system_prompt_with_session_runtime(
    tools: &ToolRegistry,
    native_tools: bool,
    project_context: Option<&str>,
    skills: &[SkillMetadata],
    identity: Option<&AgentIdentity>,
    user: Option<&UserProfile>,
    soul_text: Option<&str>,
    boot_text: Option<&str>,
    agents_text: Option<&str>,
    tools_text: Option<&str>,
    runtime_context: Option<&PromptRuntimeContext>,
    memory_text: Option<&str>,
    guidelines_text: Option<&str>,
) -> String {
    build_system_prompt_with_session_runtime_details(
        tools,
        native_tools,
        project_context,
        skills,
        identity,
        user,
        soul_text,
        boot_text,
        agents_text,
        tools_text,
        runtime_context,
        memory_text,
        PromptBuildLimits::default(),
        guidelines_text,
    )
    .prompt
}

/// Build the system prompt with explicit runtime context and metadata.
pub fn build_system_prompt_with_session_runtime_details(
    tools: &ToolRegistry,
    native_tools: bool,
    project_context: Option<&str>,
    skills: &[SkillMetadata],
    identity: Option<&AgentIdentity>,
    user: Option<&UserProfile>,
    soul_text: Option<&str>,
    boot_text: Option<&str>,
    agents_text: Option<&str>,
    tools_text: Option<&str>,
    runtime_context: Option<&PromptRuntimeContext>,
    memory_text: Option<&str>,
    limits: PromptBuildLimits,
    guidelines_text: Option<&str>,
) -> PromptBuildOutput {
    build_system_prompt_full(
        tools,
        native_tools,
        project_context,
        skills,
        identity,
        user,
        soul_text,
        boot_text,
        agents_text,
        tools_text,
        runtime_context,
        true,
        memory_text,
        limits,
        guidelines_text,
    )
}

/// Build a minimal system prompt with explicit runtime context.
pub fn build_system_prompt_minimal_runtime(
    project_context: Option<&str>,
    identity: Option<&AgentIdentity>,
    user: Option<&UserProfile>,
    soul_text: Option<&str>,
    boot_text: Option<&str>,
    agents_text: Option<&str>,
    tools_text: Option<&str>,
    runtime_context: Option<&PromptRuntimeContext>,
    memory_text: Option<&str>,
    guidelines_text: Option<&str>,
) -> String {
    build_system_prompt_minimal_runtime_details(
        project_context,
        identity,
        user,
        soul_text,
        boot_text,
        agents_text,
        tools_text,
        runtime_context,
        memory_text,
        PromptBuildLimits::default(),
        guidelines_text,
    )
    .prompt
}

/// Build a minimal system prompt with explicit runtime context and metadata.
pub fn build_system_prompt_minimal_runtime_details(
    project_context: Option<&str>,
    identity: Option<&AgentIdentity>,
    user: Option<&UserProfile>,
    soul_text: Option<&str>,
    boot_text: Option<&str>,
    agents_text: Option<&str>,
    tools_text: Option<&str>,
    runtime_context: Option<&PromptRuntimeContext>,
    memory_text: Option<&str>,
    limits: PromptBuildLimits,
    guidelines_text: Option<&str>,
) -> PromptBuildOutput {
    build_system_prompt_full(
        &ToolRegistry::new(),
        true,
        project_context,
        &[],
        identity,
        user,
        soul_text,
        boot_text,
        agents_text,
        tools_text,
        runtime_context,
        false,
        memory_text,
        limits,
        guidelines_text,
    )
}

/// Prepend datetime context to user content so it lives in the final
/// (always-changing) user message rather than a separate system message
/// that would shift position and break KV cache prefix matching.
#[must_use]
pub fn prepend_datetime_to_user_content(
    user_content: &UserContent,
    runtime_context: Option<&PromptRuntimeContext>,
) -> Option<UserContent> {
    let datetime_text = runtime_datetime_message(runtime_context)?;
    let note = reply_language_note(runtime_context);
    Some(match user_content {
        UserContent::Text(text) => UserContent::Text(match note {
            Some(note) => format!("[{datetime_text}]\n\n{text}\n\n{note}"),
            None => format!("[{datetime_text}]\n\n{text}"),
        }),
        UserContent::Multimodal(parts) => {
            let mut new_parts = vec![ContentPart::Text(format!("[{datetime_text}]"))];
            new_parts.extend(parts.iter().cloned());
            new_parts.extend(note.map(|note| ContentPart::Text(note.to_string())));
            UserContent::Multimodal(new_parts)
        },
    })
}

/// What [`prepend_datetime_to_user_content`] starts a chat with: the user and the
/// calendar, before the time that changes. A warm-up can have a local model read it.
#[must_use]
pub fn calendar_opening(runtime_context: Option<&PromptRuntimeContext>) -> Option<String> {
    let opening = opening_text(&runtime_context?.host);
    (!opening.is_empty()).then(|| format!("[{opening}"))
}

fn opening_text(host: &PromptHostRuntimeContext) -> String {
    let mut text = String::new();
    for part in [&host.about_user, &host.calendar, &host.at_home]
        .into_iter()
        .flatten()
    {
        if !part.is_empty() {
            text.push_str(part);
            text.push('\n');
        }
    }
    text
}

/// The user's name, the names of their apps and `MEMORY.md`, for
/// [`PromptHostRuntimeContext::about_user`]. `apps` are the names the user sees, each with
/// another one people use.
#[must_use]
pub fn about_user(name: Option<&str>, apps: &[(&str, &str)], memory_text: Option<&str>) -> String {
    let mut text = String::new();
    if let Some(name) = name {
        text.push_str(&format!("The user's name is {name}.\n"));
    }
    if !apps.is_empty() {
        let list: Vec<String> = apps
            .iter()
            .map(|(name, also)| format!("{name} (or {also})"))
            .collect();
        text.push_str(&format!(
            "The names of the home's apps: {}.\n",
            list.join(", ")
        ));
    }
    if let Some(memory) = memory_text.filter(|memory| !memory.is_empty()) {
        text.push_str("What you already know about the user:\n\n");
        append_memory_text(&mut text, memory);
        text.push('\n');
    }
    text
}

fn append_memory_text(prompt: &mut String, text: &str) {
    let _ = append_truncated_text_block(
        prompt,
        "MEMORY.md",
        text,
        MEMORY_BOOTSTRAP_MAX_CHARS,
        "\n\n*(MEMORY.md truncated: use `memory_search` for the rest)*\n",
    );
}

/// Build a short datetime string suitable for injection as a trailing system message.
#[must_use]
pub fn runtime_datetime_message(runtime_context: Option<&PromptRuntimeContext>) -> Option<String> {
    let runtime = runtime_context?;

    let message = if let Some(time) = runtime
        .host
        .time
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        format!("The current user datetime is {time}.")
    } else {
        runtime
            .host
            .today
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|today| format!("The current user date is {today}."))?
    };
    let mut message = format!("{}{message}", opening_text(&runtime.host));
    if runtime.host.follow_message_language && reply_language_note(runtime_context).is_none() {
        message.push('\n');
        message.push_str(FOLLOW_MESSAGE_LANGUAGE);
    }
    if let Some(language) = runtime.host.answer_language {
        message.push('\n');
        message.push_str(&always_reply_in(language));
    }
    if runtime.host.whole_lists {
        message.push(' ');
        message.push_str(WHOLE_LISTS);
    }
    Some(message)
}

const FOLLOW_MESSAGE_LANGUAGE: &str = "Always reply in the same language as the user's latest message: an English message gets an English answer, a French message gets a French answer.";

/// How to say "you" stands here because the same words in the system prompt made a 4B model
/// answer English in French (PEN-471).
const FRENCH_MESSAGE: &str = "(Reply in French, dates included, saying \"tu\" to the user, and in the feminine for yourself.)";
const ENGLISH_MESSAGE: &str = "(Reply in English.)";

/// The line that ends a user message whose language is known. After the text rather than
/// before it: a 4B model follows it more often there.
#[must_use]
pub fn reply_language_note(runtime_context: Option<&PromptRuntimeContext>) -> Option<&'static str> {
    let host = &runtime_context?.host;
    if !host.follow_message_language {
        return None;
    }
    Some(match host.spoken_language.or(host.written_language)? {
        moltis_config::AnswerLanguage::Fr => FRENCH_MESSAGE,
        moltis_config::AnswerLanguage::En => ENGLISH_MESSAGE,
    })
}

/// A 4B model otherwise answers "you have six unread emails", above all when `MEMORY.md`
/// says the user likes short answers.
const WHOLE_LISTS: &str =
    "A short answer still names every message, event or file found, never only how many.";

fn always_reply_in(language: moltis_config::AnswerLanguage) -> String {
    format!(
        "Always reply in {}, whatever language the user writes in.",
        language.english_name()
    )
}

fn build_system_prompt_full(
    tools: &ToolRegistry,
    native_tools: bool,
    project_context: Option<&str>,
    skills: &[SkillMetadata],
    identity: Option<&AgentIdentity>,
    user: Option<&UserProfile>,
    soul_text: Option<&str>,
    boot_text: Option<&str>,
    agents_text: Option<&str>,
    tools_text: Option<&str>,
    runtime_context: Option<&PromptRuntimeContext>,
    include_tools: bool,
    memory_text: Option<&str>,
    limits: PromptBuildLimits,
    guidelines_text: Option<&str>,
) -> PromptBuildOutput {
    let tool_schemas = if include_tools {
        tools.list_schemas()
    } else {
        Vec::new()
    };
    let shared = runtime_context.is_some_and(|context| context.host.about_user.is_some());
    let user = user.filter(|_| !shared);
    let memory_text = memory_text.filter(|_| !shared);
    let mut prompt = String::from(if include_tools {
        "You are a helpful assistant. You can use tools when needed.\n\n"
    } else {
        "You are a helpful assistant. Answer questions clearly and concisely.\n\n"
    });

    append_identity_and_user_sections(&mut prompt, identity, user, soul_text);
    append_mode_section(&mut prompt, runtime_context);
    append_boot_section(&mut prompt, boot_text);
    append_project_context(&mut prompt, project_context);
    if !limits.compact {
        append_runtime_section(&mut prompt, runtime_context, include_tools);
        append_documentation_section(&mut prompt, runtime_context);
    }
    append_skills_section(
        &mut prompt,
        include_tools,
        skills,
        limits.enable_skill_self_improvement,
    );
    let workspace_files =
        append_workspace_files_section(&mut prompt, agents_text, tools_text, limits);
    if limits.compact {
        append_compact_memory_section(&mut prompt, memory_text, &tool_schemas);
    } else {
        append_memory_section(&mut prompt, memory_text, &tool_schemas);
    }
    let model_id = runtime_context.and_then(|ctx| ctx.host.model.as_deref());
    // Also in the schemas, but a 4B picks its tools worse without this list.
    let description_max = if limits.compact {
        80
    } else {
        160
    };
    append_available_tools_section(&mut prompt, native_tools, &tool_schemas, description_max);
    append_tool_call_guidance(&mut prompt, native_tools, &tool_schemas, model_id);
    append_guidelines_section(&mut prompt, include_tools, limits.compact, guidelines_text);

    PromptBuildOutput {
        prompt,
        metadata: PromptBuildMetadata { workspace_files },
    }
}

fn append_documentation_section(
    prompt: &mut String,
    runtime_context: Option<&PromptRuntimeContext>,
) {
    let docs_path = runtime_context
        .and_then(|ctx| ctx.host.docs_path.as_deref())
        .filter(|value| !value.is_empty());
    let config_template_path = runtime_context
        .and_then(|ctx| ctx.host.config_template_path.as_deref())
        .filter(|value| !value.is_empty());

    prompt.push_str("## Documentation\n\n");
    if let Some(path) = docs_path {
        prompt.push_str(&format!("Moltis docs: {path}\n"));
        prompt.push_str(&format!("Mirror: {MOLTIS_DOCS_URL}\n"));
        prompt.push_str("For Moltis behavior, commands, config, channels, or architecture: consult local docs first.\n");
        if let Some(config_path) = config_template_path {
            prompt.push_str(&format!(
                "For config template examples, read `{config_path}`.\n\n"
            ));
        } else {
            prompt.push('\n');
        }
    } else {
        prompt.push_str(&format!("Moltis docs: {MOLTIS_DOCS_URL}\n"));
        prompt.push_str("For Moltis behavior, commands, config, channels, or architecture: consult the docs first.\n\n");
    }
}

fn append_identity_and_user_sections(
    prompt: &mut String,
    identity: Option<&AgentIdentity>,
    user: Option<&UserProfile>,
    soul_text: Option<&str>,
) {
    if let Some(id) = identity {
        let mut parts = Vec::new();
        match (id.name.as_deref(), id.emoji.as_deref()) {
            (Some(name), Some(emoji)) => parts.push(format!("Your name is {name} {emoji}.")),
            (Some(name), None) => parts.push(format!("Your name is {name}.")),
            _ => {},
        }
        if let Some(theme) = id.theme.as_deref() {
            parts.push(format!("Your theme: {theme}."));
        }
        if !parts.is_empty() {
            prompt.push_str(&parts.join(" "));
            prompt.push('\n');
        }
        prompt.push_str("\n## Soul\n\n");
        prompt.push_str(soul_text.unwrap_or(DEFAULT_SOUL));
        prompt.push('\n');
    }

    if let Some(name) = user.and_then(|profile| profile.name.as_deref()) {
        prompt.push_str(&format!("The user's name is {name}.\n"));
    }
    if let Some(language) = user.and_then(|profile| profile.answer_language) {
        prompt.push_str(&always_reply_in(language));
        prompt.push('\n');
    }
    if identity.is_some() || user.is_some() {
        prompt.push('\n');
    }
}

fn append_mode_section(prompt: &mut String, runtime_context: Option<&PromptRuntimeContext>) {
    let Some(mode) = runtime_context.and_then(|ctx| ctx.mode.as_ref()) else {
        return;
    };
    let mode_prompt = mode.prompt.trim();
    if mode_prompt.is_empty() {
        return;
    }

    prompt.push_str("## Active Mode\n\n");
    prompt.push_str("Mode: ");
    prompt.push_str(&mode.name);
    prompt.push_str(" (");
    prompt.push_str(&mode.id);
    prompt.push_str(")\n\n");
    prompt.push_str(mode_prompt);
    prompt.push_str("\n\n");
}

fn append_boot_section(prompt: &mut String, boot_text: Option<&str>) {
    let Some(text) = boot_text else {
        return;
    };
    prompt.push_str("## Startup Context (BOOT.md)\n\n");
    append_truncated_text_block(
        prompt,
        "BOOT.md",
        text,
        DEFAULT_WORKSPACE_FILE_MAX_CHARS,
        "\n*(BOOT.md truncated for prompt size.)*\n",
    );
    prompt.push_str("\n\n");
}

fn append_project_context(prompt: &mut String, project_context: Option<&str>) {
    if let Some(context) = project_context {
        let _ = append_truncated_text_block(
            prompt,
            "project_context",
            context,
            PROJECT_CONTEXT_MAX_CHARS,
            "\n*(Project context truncated for prompt size; use tools/files for full details.)*\n",
        );
        prompt.push('\n');
    }
}

fn append_runtime_section(
    prompt: &mut String,
    runtime_context: Option<&PromptRuntimeContext>,
    include_tools: bool,
) {
    let Some(runtime) = runtime_context else {
        return;
    };

    let host_line = format_host_runtime_line(&runtime.host);
    let sandbox_line = runtime.sandbox.as_ref().map(format_sandbox_runtime_line);
    let nodes_line = runtime
        .nodes
        .as_ref()
        .and_then(format_nodes_runtime_section);

    prompt.push_str("## Runtime\n\n");
    prompt.push_str(&format_moltis_runtime_line());
    prompt.push('\n');
    if let Some(line) = host_line {
        prompt.push_str(&line);
        prompt.push('\n');
    }
    let has_sandbox = sandbox_line.is_some();
    if let Some(line) = sandbox_line {
        prompt.push_str(&line);
        prompt.push('\n');
    }
    let has_nodes = nodes_line.is_some();
    if let Some(line) = nodes_line {
        prompt.push_str(&line);
        prompt.push('\n');
    }
    if include_tools {
        if has_sandbox {
            prompt.push_str(EXEC_ROUTING_GUIDANCE_SANDBOX);
        } else {
            prompt.push_str(EXEC_ROUTING_GUIDANCE_HOST_ONLY);
        }
        if runtime.host.sudo_non_interactive == Some(true) {
            prompt.push_str(EXEC_ROUTING_SUDO_HINT);
        }
        if has_sandbox {
            prompt.push_str(EXEC_ROUTING_SANDBOX_CLOSING);
        }
        prompt.push('\n');
        if has_nodes {
            prompt.push_str(NODE_ROUTING_GUIDANCE);
        }
    } else {
        prompt.push('\n');
    }
}

fn append_skills_section(
    prompt: &mut String,
    include_tools: bool,
    skills: &[SkillMetadata],
    enable_self_improvement: bool,
) {
    if include_tools && !skills.is_empty() {
        prompt.push_str(&moltis_skills::prompt_gen::generate_skills_prompt(skills));
        if enable_self_improvement {
            prompt.push_str(moltis_skills::prompt_gen::generate_skill_self_improvement_prompt());
            prompt.push('\n');
        }
    }
}

fn append_workspace_files_section(
    prompt: &mut String,
    agents_text: Option<&str>,
    tools_text: Option<&str>,
    limits: PromptBuildLimits,
) -> Vec<WorkspaceFilePromptStatus> {
    if agents_text.is_none() && tools_text.is_none() {
        return Vec::new();
    }

    let mut statuses = Vec::new();
    prompt.push_str("## Workspace Files\n\n");
    for (label, text) in [("AGENTS.md", agents_text), ("TOOLS.md", tools_text)] {
        if let Some(md) = text {
            prompt.push_str(&format!("### {label} (workspace)\n\n"));
            let status = append_truncated_text_block(
                prompt,
                label,
                md,
                limits.workspace_file_max_chars,
                &format!("\n*({label} truncated for prompt size.)*\n"),
            );
            if status.truncated {
                tracing::warn!(
                    file = label,
                    original_chars = status.original_chars,
                    limit = status.limit_chars,
                    "workspace file truncated for prompt size"
                );
            }
            statuses.push(status);
            prompt.push_str("\n\n");
        }
    }

    statuses
}

fn append_memory_section(
    prompt: &mut String,
    memory_text: Option<&str>,
    tool_schemas: &[serde_json::Value],
) {
    let has_tool_search = has_tool_schema(tool_schemas, "tool_search");
    let has_memory_search = has_tool_schema(tool_schemas, "memory_search");
    let has_memory_save = has_tool_schema(tool_schemas, "memory_save");
    let has_memory_forget = has_tool_schema(tool_schemas, "memory_forget");
    let has_memory_delete = has_tool_schema(tool_schemas, "memory_delete");
    let memory_content = memory_text.filter(|text| !text.is_empty());
    if memory_content.is_none()
        && !has_memory_search
        && !has_memory_save
        && !has_memory_forget
        && !has_memory_delete
        && !has_tool_search
    {
        return;
    }

    prompt.push_str("## Long-Term Memory\n\n");
    if let Some(text) = memory_content {
        let _ = append_truncated_text_block(
            prompt,
            "MEMORY.md",
            text,
            MEMORY_BOOTSTRAP_MAX_CHARS,
            "\n\n*(MEMORY.md truncated — use `memory_search` for full content)*\n",
        );
        prompt.push_str(concat!(
            "\n\n**The information above is what you already know about the user. ",
            "Always include it in your answers.** ",
            "Even if a tool search returns no additional results, ",
            "this section still contains valid, current facts.\n",
        ));
    }
    if has_memory_search {
        prompt.push_str(concat!(
            "\nYou also have `memory_search` to find additional details from ",
            "`memory/*.md` files and past session history beyond what is shown above. ",
            "**Always search memory before claiming you don't know something.** ",
            "The long-term memory system holds user facts, past decisions, project context, ",
            "and anything previously stored.\n",
        ));
    }
    if has_memory_save {
        prompt.push_str(concat!(
            "\n**When the user asks you to remember, save, or note something, ",
            "you MUST call `memory_save` to persist it.** ",
            "Do not just acknowledge verbally — without calling the tool, ",
            "the information will be lost after the session.\n",
            "\nChoose the right target to keep context lean:\n",
            "- **MEMORY.md** — only core identity facts (name, age, location, ",
            "language, key preferences). This is loaded into every conversation, ",
            "so keep it short.\n",
            "- **memory/&lt;topic&gt;.md** — everything else (detailed notes, project ",
            "context, decisions, session summaries). These are only retrieved via ",
            "`memory_search` and do not consume prompt space.\n",
        ));
    }
    if has_memory_forget {
        prompt.push_str(concat!(
            "\n**When the user asks you to forget or remove saved memory in natural language, ",
            "you MUST call `memory_forget`.** ",
            "It searches memory, chooses the matching saved chunk, and deletes the exact stored text safely.\n",
        ));
    }
    if has_memory_delete {
        prompt.push_str(concat!(
            "\nUse `memory_delete` only when you already know the exact file and exact snippet ",
            "to remove, or when you need to delete a whole `memory/<name>.md` file directly.\n",
        ));
    }
    if has_tool_search
        && !has_memory_search
        && !has_memory_save
        && !has_memory_forget
        && !has_memory_delete
    {
        prompt.push_str(concat!(
            "\nMemory tools (`memory_search`, `memory_save`, `memory_forget`, `memory_delete`) are available but must be ",
            "activated first. Use `tool_search(query=\"memory\")` to discover them, ",
            "then `tool_search(name=\"memory_search\")` to activate.\n",
        ));
    }
    prompt.push('\n');
}

fn append_compact_memory_section(
    prompt: &mut String,
    memory_text: Option<&str>,
    tool_schemas: &[serde_json::Value],
) {
    let memory_content = memory_text.filter(|text| !text.is_empty());
    let notes = [
        (
            "memory_search",
            "- Search with `memory_search` before saying you don't know something about the user or the family.\n",
        ),
        (
            "memory_save",
            concat!(
                "- When the user asks you to remember or note something, call `memory_save`: without it, nothing is kept. ",
                "`MEMORY.md` takes only what every chat needs (name, age, language, lasting preferences); ",
                "the rest goes in `memory/<topic>.md`.\n",
            ),
        ),
        (
            "memory_forget",
            "- When they ask you to forget something, call `memory_forget`.\n",
        ),
    ];
    let mut notes = notes
        .iter()
        .filter(|(tool, _)| has_tool_schema(tool_schemas, tool))
        .peekable();
    if memory_content.is_none() && notes.peek().is_none() {
        return;
    }

    prompt.push_str("## Long-Term Memory\n\n");
    if let Some(text) = memory_content {
        append_memory_text(prompt, text);
        prompt.push_str("\n\n");
        prompt.push_str("This is what you already know about the user.\n\n");
    }
    for (_, note) in notes {
        prompt.push_str(note);
    }
    prompt.push('\n');
}

fn has_tool_schema(tool_schemas: &[serde_json::Value], tool_name: &str) -> bool {
    tool_schemas
        .iter()
        .any(|schema| schema["name"].as_str() == Some(tool_name))
}

fn append_available_tools_section(
    prompt: &mut String,
    native_tools: bool,
    tool_schemas: &[serde_json::Value],
    description_max: usize,
) {
    if tool_schemas.is_empty() {
        return;
    }

    prompt.push_str("## Available Tools\n\n");
    if native_tools {
        for schema in tool_schemas {
            let name = schema["name"].as_str().unwrap_or("unknown");
            let desc = schema["description"].as_str().unwrap_or("");
            let compact_desc = truncate_prompt_text(desc, description_max);
            if compact_desc.is_empty() {
                prompt.push_str(&format!("- `{name}`\n"));
            } else {
                prompt.push_str(&format!("- `{name}`: {compact_desc}\n"));
            }
        }
        prompt.push('\n');
        return;
    }

    for schema in tool_schemas {
        prompt.push_str(&format_compact_tool_schema(schema));
    }
}

fn append_tool_call_guidance(
    prompt: &mut String,
    native_tools: bool,
    tool_schemas: &[serde_json::Value],
    model_id: Option<&str>,
) {
    if !native_tools && !tool_schemas.is_empty() {
        prompt.push_str(&tool_call_guidance(model_id));
    }
}

fn append_guidelines_section(
    prompt: &mut String,
    include_tools: bool,
    compact: bool,
    guidelines_text: Option<&str>,
) {
    if let Some(text) = guidelines_text
        && !text.is_empty()
    {
        prompt.push_str(text);
        return;
    }
    prompt.push_str(match (include_tools, compact) {
        (true, true) => COMPACT_TOOL_GUIDELINES,
        (true, false) => TOOL_GUIDELINES,
        (false, _) => MINIMAL_GUIDELINES,
    });
}

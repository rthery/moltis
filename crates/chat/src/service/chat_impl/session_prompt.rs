//! The prompt a web turn of a session starts with, and its warm-up.

use {
    futures::StreamExt,
    moltis_agents::{
        ChatMessage,
        model::{LlmProvider, StreamEvent},
        prompt::{PromptBuildOutput, PromptRuntimeContext, calendar_opening},
        tool_registry::ToolRegistry,
    },
    moltis_config::ToolRegistryMode,
};

use {
    super::*,
    crate::{
        brief,
        dates::whole_text,
        language::written_language,
        memory_tools::{install_agent_scoped_memory_tools, memory_save_tool},
        offer,
        prompt::move_user_to_first_message,
    },
};

/// Past this, the user has long asked their question.
const WARM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

pub(super) struct SessionPrompt {
    pub provider: Arc<dyn LlmProvider>,
    pub history: Vec<Value>,
    pub persona: PromptPersona,
    pub registry: ToolRegistry,
    pub prompt_build: PromptBuildOutput,
    /// How the next user message starts, when it carries the calendar.
    pub opening: Option<String>,
}

impl LiveChatService {
    /// Must match what `run_with_tools` sends, or a warm-up warms the wrong prompt.
    pub(super) async fn session_prompt(
        &self,
        session_key: &str,
        params: &Value,
    ) -> Result<SessionPrompt, ServiceError> {
        let conn_id = params
            .get("_conn_id")
            .and_then(|v| v.as_str())
            .map(String::from);

        // Resolve provider.
        let history = self
            .session_store
            .read(session_key)
            .await
            .unwrap_or_default();
        let provider = match params.get("model").and_then(Value::as_str) {
            Some(id) => self
                .providers
                .read()
                .await
                .get(id)
                .ok_or_else(|| ServiceError::message(format!("model '{id}' not found")))?,
            None => self
                .resolve_provider(session_key, &history)
                .await
                .map_err(ServiceError::message)?,
        };
        let tool_mode = effective_tool_mode(&*provider);
        let native_tools = matches!(tool_mode, ToolMode::Native);
        let tools_enabled = !matches!(tool_mode, ToolMode::Off);

        // Build runtime context.
        let session_entry = self.session_metadata.get(session_key).await;
        let persona = load_prompt_persona_for_session(
            session_key,
            session_entry.as_ref(),
            self.session_state_store.as_deref(),
        )
        .await;
        let mut runtime_context = build_prompt_runtime_context(
            &self.state,
            &persona.config,
            &provider,
            session_key,
            session_entry.as_ref(),
        )
        .await;
        runtime_context.mode = resolve_prompt_mode_context(&persona.config, session_entry.as_ref());
        apply_request_runtime_context(&mut runtime_context.host, params);

        // Resolve project context plus optional command-generated context.
        let (project_context, working_dir) = self
            .resolve_turn_context(session_key, conn_id.as_deref())
            .await;
        runtime_context.host.working_dir = working_dir
            .as_ref()
            .map(|directory| directory.display().to_string());

        // Discover skills (gated on `[skills] enabled` — see #655).
        let discovered_skills = discover_skills_if_enabled(&persona.config).await;

        // Check MCP disabled.
        let mcp_disabled = session_entry
            .as_ref()
            .and_then(|entry| entry.mcp_disabled)
            .unwrap_or(false);

        if !mcp_disabled {
            // Read ahead for a chat that starts with a greeting. Not warmed: most do not.
            self.add_home_brief(&mut runtime_context, &persona.config, session_key, None)
                .await;
            runtime_context.host.at_home = None;
        }

        // Build filtered tool registry.
        let agent_id = resolve_prompt_agent_id(session_entry.as_ref());

        // Apply per-agent skill policy.
        let discovered_skills = if let Some(preset) = persona.config.agents.get_preset(&agent_id) {
            filter_skills_for_agent(discovered_skills, &preset.skills)
        } else {
            discovered_skills
        };
        let policy_ctx = build_policy_context(&agent_id, Some(&runtime_context), Some(params));
        let offered = tool_policy::resolve_request_tool_registry(
            &self.tool_registry,
            tool_policy::parse_request_tool_policy(params)?.as_ref(),
            tool_policy::parse_request_tool_audience(params)?,
        )
        .await;
        let mut registry = {
            let registry_guard = offered.read().await;
            if tools_enabled {
                apply_runtime_tool_filters(
                    &registry_guard,
                    &persona.config,
                    &discovered_skills,
                    mcp_disabled,
                    &policy_ctx,
                )
            } else {
                registry_guard.clone_without(&[])
            }
        };

        if tools_enabled && let Some(manager) = self.state.memory_manager() {
            install_agent_scoped_memory_tools(
                &mut registry,
                manager,
                Arc::clone(&provider),
                &agent_id,
                persona.config.memory.style,
                persona.config.memory.agent_write_mode,
            );
        }
        if tools_enabled && matches!(persona.config.tools.registry_mode, ToolRegistryMode::Lazy) {
            registry = moltis_agents::lazy_tools::wrap_registry_lazy(registry);
        }

        move_user_to_first_message(
            &mut runtime_context,
            &persona.config,
            &persona.user,
            persona.memory_text.as_deref(),
        );

        // Build the system prompt.
        let prompt_limits = prompt_build_limits_from_config(&persona.config);
        let prompt_build = if tools_enabled {
            build_system_prompt_with_session_runtime_details(
                &registry,
                native_tools,
                project_context.as_deref(),
                &discovered_skills,
                Some(&persona.identity),
                Some(&persona.user),
                persona.soul_text.as_deref(),
                persona.boot_text.as_deref(),
                persona.agents_text.as_deref(),
                persona.tools_text.as_deref(),
                Some(&runtime_context),
                persona.memory_text.as_deref(),
                prompt_limits,
                persona.guidelines_text.as_deref(),
            )
        } else {
            build_system_prompt_minimal_runtime_details(
                project_context.as_deref(),
                Some(&persona.identity),
                Some(&persona.user),
                persona.soul_text.as_deref(),
                persona.boot_text.as_deref(),
                persona.agents_text.as_deref(),
                persona.tools_text.as_deref(),
                Some(&runtime_context),
                persona.memory_text.as_deref(),
                prompt_limits,
                persona.guidelines_text.as_deref(),
            )
        };

        Ok(SessionPrompt {
            provider,
            history,
            persona,
            registry,
            prompt_build,
            opening: calendar_opening(Some(&runtime_context)),
        })
    }

    /// What is said in place of the model to a message about an emergency, or after one, in the
    /// family's instances only. A photo without a word comes after one too.
    pub(super) async fn emergency_reply(
        &self,
        session_key: &str,
        history: &[Value],
        message: &moltis_agents::UserContent,
        context: &PromptRuntimeContext,
    ) -> Option<String> {
        if !moltis_auth::front_door::enabled() {
            return None;
        }
        let text = whole_text(message);
        let french = |language| language != moltis_config::AnswerLanguage::En;
        let languages = [
            written_language(&text).map(french),
            context.host.answer_language.map(french),
        ];
        let store = self.session_state_store.as_deref();
        let now_ms = chrono::Utc::now().timestamp_millis();
        crate::emergency::reply(session_key, store, history, &text, languages, now_ms).await
    }

    /// Tells the model what is going on at home, in the family's instances only. `opening` is
    /// how the chat's first message starts it, `None` to read ahead.
    pub(super) async fn add_home_brief(
        &self,
        context: &mut PromptRuntimeContext,
        config: &moltis_config::MoltisConfig,
        session_key: &str,
        opening: Option<brief::Opening>,
    ) {
        let family = moltis_auth::front_door::enabled() && config.chat.compact_prompt;
        if !family || context.host.calendar.is_none() {
            return;
        }
        let tools = self
            .tool_registry
            .read()
            .await
            .clone_allowed_by(|name| brief::TOOLS.contains(&name));
        let keep = opening.is_some() && !moltis_common::private_chat::is_private(session_key);
        context.host.at_home = self
            .home_brief
            .of(
                opening.unwrap_or(brief::Opening::Hello),
                session_key,
                self.session_state_store.as_deref(),
                keep,
                &tools,
                brief::local_now(context.host.timezone.as_deref()),
            )
            .await;
    }

    /// The brief as fields, for the welcome screen. No model call.
    pub(super) async fn today_impl(&self, params: Value) -> ServiceResult {
        if !moltis_auth::front_door::enabled() {
            return Err(ServiceError::message("not available"));
        }
        let session_key = self.resolve_session_key_from_params(&params).await;
        let tools = self
            .tool_registry
            .read()
            .await
            .clone_allowed_by(|name| brief::TOOLS.contains(&name) || name == brief::MAIL);
        let timezone = normalized_iana_timezone(params.get("_timezone").and_then(Value::as_str))
            .or_else(default_user_prompt_timezone);
        let now = brief::local_now(timezone.as_deref());
        let today = self.home_brief.fields(&session_key, &tools, now).await;
        serde_json::to_value(today).map_err(ServiceError::message)
    }

    /// Saves the fact offered with a reply. The text is the one kept here, never the caller's.
    pub(super) async fn remember_impl(&self, params: Value) -> ServiceResult {
        if !moltis_auth::front_door::enabled() {
            return Err(ServiceError::message("not available"));
        }
        let run_id = params
            .get("runId")
            .and_then(Value::as_str)
            .ok_or_else(|| ServiceError::message("missing 'runId' parameter"))?;
        let session_key = self.resolve_session_key_from_params(&params).await;
        let store = self
            .session_state_store
            .as_deref()
            .ok_or_else(|| ServiceError::message("not available"))?;
        let entry = self.session_metadata.get(&session_key).await;
        let persona = load_prompt_persona_for_session(&session_key, entry.as_ref(), None).await;
        let memory = &persona.config.memory;
        let save = self
            .state
            .memory_manager()
            .and_then(|manager| {
                memory_save_tool(
                    manager,
                    &resolve_prompt_agent_id(entry.as_ref()),
                    memory.style,
                    memory.agent_write_mode,
                )
            })
            .ok_or_else(|| ServiceError::message("memory is off"))?;
        let timezone = normalized_iana_timezone(params.get("_timezone").and_then(Value::as_str))
            .or_else(default_user_prompt_timezone);
        let today = prompt_today_for_timezone_at(chrono::Utc::now(), timezone.as_deref());
        let tap = offer::tap(store, &session_key, run_id, async |fact| {
            let content = offer::dated_note(&fact, &today);
            let arguments = serde_json::json!({ "content": content, "_session_key": session_key });
            save.execute(arguments).await.map(|_| content)
        });
        match tap.await.map_err(ServiceError::message)? {
            offer::Tap::Saved(content) => Ok(serde_json::json!({ "content": content })),
            offer::Tap::AlreadySaved => Ok(serde_json::json!({ "alreadySaved": true })),
            offer::Tap::Unknown => Err(ServiceError::message("nothing to remember")),
        }
    }

    /// Has the model read the system prompt, tools and calendar, so a local server answers the next turn from its cache.
    pub(super) async fn warm_impl(&self, params: Value) -> ServiceResult {
        let session_key = self.resolve_session_key_from_params(&params).await;
        let SessionPrompt {
            provider,
            registry,
            prompt_build,
            opening,
            ..
        } = self.session_prompt(&session_key, &params).await?;
        let schemas = match effective_tool_mode(&*provider) {
            ToolMode::Native => registry.list_schemas(),
            _ => Vec::new(),
        };
        // No history: this prefix is the one every chat shares.
        let messages = vec![
            ChatMessage::system(prompt_build.prompt),
            ChatMessage::user(format!("{}.", opening.unwrap_or_default())),
        ];

        let mut stream = provider.stream_with_tools(messages, schemas);
        let read = tokio::time::timeout(WARM_TIMEOUT, async {
            while let Some(event) = stream.next().await {
                match event {
                    StreamEvent::ProviderRaw(_) => {},
                    StreamEvent::Error(error) => return Err(ServiceError::message(error)),
                    _ => break,
                }
            }
            Ok(())
        })
        .await;
        match read {
            Ok(result) => result.map(|()| serde_json::json!({ "ok": true })),
            Err(_) => Err(ServiceError::message("warm-up timed out")),
        }
    }
}

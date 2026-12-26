use {async_trait::async_trait, moltis_agents::tool_registry::AgentTool, serde_json::Value};

use super::*;

struct Tool(&'static str);

#[async_trait]
impl AgentTool for Tool {
    fn name(&self) -> &str {
        self.0
    }

    fn description(&self) -> &str {
        ""
    }

    fn parameters_schema(&self) -> Value {
        Value::Null
    }

    async fn execute(&self, _: Value) -> anyhow::Result<Value> {
        Ok(Value::Null)
    }
}

const DRAFT: &str = "Voici le brouillon :\n\n**Objet :** Re : Dîner\n\nCoucou Claire, à samedi.";

/// What is added to `reply`, after one call to `call` that ended as `success` says.
fn added(message: &str, call: Option<(&str, bool)>, tool: &'static str, reply: &str) -> String {
    let (check, on_event) =
        DraftCheck::watch(&UserContent::Text(message.to_owned()), Box::new(|_| {}));
    if let Some((name, success)) = call {
        on_event(RunnerEvent::ToolCallEnd {
            id: "1".into(),
            name: name.into(),
            success,
            error: None,
            result: None,
        });
    }
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(Tool(tool)));
    let mut text = reply.to_owned();
    check.settle(&tools, &mut text);
    text[reply.len()..].trim().to_owned()
}

const TOOL: &str = "mcp__nuntium__mail_draft";
const ASK: &str = "Prépare un brouillon de réponse à Claire";

#[test]
fn a_draft_left_in_the_chat_is_said_not_saved() {
    assert_eq!(added(ASK, None, TOOL, DRAFT), FRENCH_NOTICE);
    assert_eq!(added(ASK, Some((TOOL, false)), TOOL, DRAFT), FRENCH_NOTICE);
    let read = Some(("mcp__nuntium__mail_get", true));
    assert_eq!(added(ASK, read, TOOL, DRAFT), FRENCH_NOTICE);
    let subject = DRAFT.replace("Objet", "Sujet");
    assert_eq!(added(ASK, None, TOOL, &subject), FRENCH_NOTICE);
    let english = "Here it is:\nSubject: Dinner\n\nHi Claire";
    assert_eq!(added("Draft a reply", None, TOOL, english), ENGLISH_NOTICE);
}

#[test]
fn nothing_is_added_to_other_answers() {
    for call in [TOOL, "mcp__nuntium__mail_send"] {
        assert_eq!(added(ASK, Some((call, true)), TOOL, DRAFT), "");
    }
    assert_eq!(added("Que dit le mail de Claire ?", None, TOOL, DRAFT), "");
    let list = "Tu as deux brouillons, dont un sur l'objet : dîner.";
    assert_eq!(added("Combien de brouillons ?", None, TOOL, list), "");
    // Without the tool there is nothing to offer.
    assert_eq!(added(ASK, None, "mcp__nuntium__mail_get", DRAFT), "");
}

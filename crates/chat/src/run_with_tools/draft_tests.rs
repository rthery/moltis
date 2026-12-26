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

/// What is added to `reply`, after one call to `call` with the argument `id`.
fn added(message: &str, call: Option<(&str, &str)>, tool: &'static str, reply: &str) -> String {
    let (check, on_event) = DraftCheck::watch(
        &UserContent::Text(message.to_owned()),
        None,
        Box::new(|_| {}),
    );
    if let Some((name, id)) = call {
        on_event(RunnerEvent::ToolCallStart {
            id: "1".into(),
            name: name.into(),
            arguments: serde_json::json!({"id": id}),
            metadata: None,
        });
        on_event(RunnerEvent::ToolCallEnd {
            id: "1".into(),
            name: name.into(),
            success: false,
            error: Some("timed out".into()),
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
const READ: &str = "mcp__nuntium__mail_get";
const ASK: &str = "Prépare un brouillon de réponse à Claire";

#[test]
fn a_draft_left_in_the_chat_is_said_not_saved() {
    assert_eq!(added(ASK, None, TOOL, DRAFT), FRENCH_NOTICE);
    let read = Some((READ, "7.12.INBOX"));
    assert_eq!(added(ASK, read, TOOL, DRAFT), FRENCH_NOTICE);
    let subject = DRAFT.replace("Objet", "Sujet");
    assert_eq!(added(ASK, None, TOOL, &subject), FRENCH_NOTICE);
}

#[test]
fn the_notice_is_in_the_language_of_the_message() {
    let english = "Here it is:\nSubject: Dinner\n\nHi Claire";
    let ask = "Prépare un brouillon en anglais pour Claire";
    assert_eq!(added(ask, None, TOOL, english), FRENCH_NOTICE);
    let ask = "Draft a reply to Claire in French for me";
    assert_eq!(added(ask, None, TOOL, DRAFT), ENGLISH_NOTICE);
}

#[test]
fn nothing_is_added_once_a_mail_tool_was_called_or_a_draft_read() {
    // The call may have timed out, or its card been refused.
    for call in [TOOL, "mcp__nuntium__mail_send"] {
        assert_eq!(added(ASK, Some((call, "")), TOOL, DRAFT), "");
    }
    assert_eq!(added(ASK, Some((READ, "7.12.Drafts")), TOOL, DRAFT), "");
}

#[test]
fn nothing_is_added_to_other_answers() {
    assert_eq!(added("Lis-moi mon brouillon", None, TOOL, DRAFT), "");
    assert_eq!(added("Que dit le mail de Claire ?", None, TOOL, DRAFT), "");
    let list = "Tu as deux brouillons, dont un sur l'objet : dîner.";
    assert_eq!(added(ASK, None, TOOL, list), "");
    // Without the tool there is nothing to offer.
    assert_eq!(added(ASK, None, READ, DRAFT), "");
}

#[test]
fn only_a_request_to_write_a_draft_counts() {
    for ask in [
        ASK,
        "Lis le mail de Claire et prépare un brouillon",
        "Réponds à l'école que Léa sera absente, en brouillon",
        "J'aimerais un brouillon pour Claire",
        "Un brouillon pour Claire, écris qu'on vient",
        "Draft a reply to Claire",
        "Write Claire a draft",
        "Can you draft me an email?",
    ] {
        assert!(asks_for_a_draft(ask), "{ask}");
    }
    for ask in [
        "Lis-moi mon brouillon pour Claire",
        "Je veux relire mon brouillon",
        "Fais-moi voir le brouillon que tu as préparé",
        "Combien de brouillons j'ai ?",
        "Que dit mon brouillon ?",
        "Envoie le brouillon",
        "Read me the draft I asked you to write",
        "I want to see my draft",
        "Prépare la liste des courses",
    ] {
        assert!(!asks_for_a_draft(ask), "{ask}");
    }
}

#[test]
fn a_request_to_see_a_saved_draft_is_told_apart() {
    for ask in [
        "Lis-moi mon brouillon pour Claire",
        "Read me my draft to Claire",
        "Je veux relire mon brouillon",
        "Montre-moi le brouillon",
        "Fais voir mon dernier brouillon",
        "I want to see my drafts",
        "Bonjour Vesta, tu peux me lire mon brouillon pour l'école, s'il te plaît ?",
        "Can you read me the draft to my mother please?",
    ] {
        assert_eq!(looks_at_a_draft(ask), Some(Look::Only), "{ask}");
    }
    for ask in [
        "Lis-moi mon brouillon et corrige les fautes",
        "Relis mon brouillon, corrige les fautes",
        "Ouvre mon brouillon pour Claire, ajoute que je viens",
        "Read me my draft to Claire. Make it shorter",
        "Read my draft to improve it",
        "Lis mon brouillon pour le raccourcir",
        "Lis mon brouillon pour ma mère, le raccourcir",
        "lis mon brouillon pour claire",
        "Lis mon brouillon pour Claire en corrigeant les fautes",
    ] {
        assert_eq!(looks_at_a_draft(ask), Some(Look::AndMore), "{ask}");
    }
    for ask in [
        ASK,
        "Montre-moi un brouillon de réponse à Claire",
        "Draft an email to Claire, then show me the draft",
        "Envoie un mail à Claire mais montre-moi le brouillon avant",
        "Envoie un mail à Claire pour annuler, mais montre-moi le brouillon avant",
        "Tell Claire that I am late, show me the draft first",
        "Show me the NBA draft results",
        "Open the draft contract in my files",
        "Montre-moi le brouillard",
        "Écris à Claire et montre-moi le brouillon",
        "Envoie mon brouillon",
        "Corrige mon brouillon",
        "Lis-moi le mail de Claire",
        "Draft a reply to Claire",
    ] {
        assert_eq!(looks_at_a_draft(ask), None, "{ask}");
    }
}

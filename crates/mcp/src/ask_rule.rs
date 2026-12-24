//! When an MCP call may skip its approval prompt, at once or after "Allow in this chat"
//! (Vesta fork).

use std::borrow::Cow;

use {serde::Deserialize, serde_json::Value};

/// `_meta` key of a tool's [`AskRule`].
pub const ASK_META_KEY: &str = "penates/ask";

/// What "Allow in this chat" covers for a tool. A rule this version cannot read is
/// [`AskRule::Always`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum AskRule {
    /// No mark: every later call to the tool.
    #[default]
    Tool,
    /// `"always"`: nothing, each call asks.
    Always,
    /// `"never"`: harmless and easy to undo, no call asks.
    Never,
    /// Calls with a value in the argument ask every time, the others never.
    With(WithRule),
    /// Later calls in the same area only.
    Area(AreaRule),
}

/// `{"with": "attachments"}`
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WithRule {
    pub with: String,
}

/// `{"area_of": "path", "remember": ["my"], "unasked": []}`: the area is the first segment
/// of the path in `area_of`. One in `unasked` never asks, one not in `remember` asks every
/// time.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AreaRule {
    pub area_of: String,
    pub remember: Vec<String>,
    #[serde(default)]
    pub unasked: Vec<String>,
}

impl AskRule {
    /// Reads the tool's `_meta`.
    pub fn from_meta(meta: Option<&Value>) -> Self {
        let Some(mark) = meta.and_then(|m| m.get(ASK_META_KEY)) else {
            return Self::Tool;
        };
        // Serde would also read a struct from an array.
        let Some(fields) = mark.as_object() else {
            return if mark == "never" {
                Self::Never
            } else {
                Self::Always
            };
        };
        if fields.contains_key("with") {
            return WithRule::deserialize(mark).map_or(Self::Always, Self::With);
        }
        AreaRule::deserialize(mark).map_or(Self::Always, Self::Area)
    }

    /// Whether this call needs no approval at all.
    pub fn unasked(&self, arguments: &Value) -> bool {
        match self {
            Self::Tool | Self::Always => false,
            Self::Never => true,
            Self::With(rule) => match arguments.get(&rule.with) {
                None | Some(Value::Null) => true,
                Some(value) => value.as_array().is_some_and(Vec::is_empty),
            },
            Self::Area(rule) => arguments
                .get(&rule.area_of)
                .and_then(Value::as_str)
                .and_then(area)
                .is_some_and(|area| rule.unasked.iter().any(|a| a == area)),
        }
    }

    /// The key "Allow in this chat" records for this call; `None` when it must ask.
    pub fn grant<'a>(&self, tool: &'a str, arguments: &Value) -> Option<Cow<'a, str>> {
        match self {
            Self::Tool => Some(Cow::Borrowed(tool)),
            Self::Always | Self::Never | Self::With(_) => None,
            Self::Area(rule) => {
                let area = area(arguments.get(&rule.area_of)?.as_str()?)?;
                rule.remember
                    .iter()
                    .any(|a| a == area)
                    .then(|| Cow::Owned(format!("{tool} {area}")))
            },
        }
    }
}

/// First segment of a plain path; `None` when a segment could lead elsewhere.
fn area(path: &str) -> Option<&str> {
    let path = path.trim_matches('/');
    let odd = |s: &str| matches!(s, "" | "." | "..") || s.contains(['\\', '\0']);
    if path.split('/').any(odd) {
        return None;
    }
    path.split('/').next()
}

#[cfg(test)]
mod tests {
    use {super::*, serde_json::json};

    const WRITE: &str = "mcp__tablinum__file_write";

    fn rule(mark: Value) -> AskRule {
        AskRule::from_meta(Some(&json!({ ASK_META_KEY: mark })))
    }

    fn write_rule() -> AskRule {
        rule(json!({"area_of": "path", "remember": ["my"]}))
    }

    #[test]
    fn no_mark_remembers_the_tool() {
        for meta in [None, Some(json!({"penates/confirm": "Album {name}"}))] {
            let rule = AskRule::from_meta(meta.as_ref());
            assert_eq!(rule, AskRule::Tool);
            let grant = rule.grant(WRITE, &json!({"path": "family/a.txt"}));
            assert_eq!(grant.as_deref(), Some(WRITE));
        }
    }

    #[test]
    fn never_asks_only_for_the_exact_mark() {
        assert!(rule(json!("never")).unasked(&json!({"name": "a"})));
        for mark in [
            json!("Never"),
            json!(["never"]),
            json!({"never": true}),
            json!("always"),
            json!(null),
        ] {
            assert!(!rule(mark.clone()).unasked(&json!({"name": "a"})), "{mark}");
        }
        assert!(!AskRule::from_meta(None).unasked(&json!({})));
    }

    #[test]
    fn with_asks_as_soon_as_the_argument_holds_something() {
        let rule = rule(json!({"with": "attachments"}));
        for arguments in [
            json!({"subject": "a"}),
            json!({"attachments": null}),
            json!({"attachments": []}),
        ] {
            assert!(rule.unasked(&arguments), "{arguments}");
        }
        for value in [
            json!([{"path": "my/a.pdf"}]),
            json!([null]),
            json!("my/a.pdf"),
            json!(""),
            json!({}),
            json!(false),
        ] {
            let arguments = json!({ "attachments": value });
            assert!(!rule.unasked(&arguments), "{arguments}");
            assert_eq!(rule.grant(WRITE, &arguments), None);
        }
        let odd = AskRule::from_meta(Some(
            &json!({ ASK_META_KEY: {"with": "attachments", "area_of": "path", "remember": []} }),
        ));
        assert_eq!(odd, AskRule::Always);
    }

    #[test]
    fn an_area_is_unasked_only_when_listed() {
        let rule = rule(json!({"area_of": "path", "remember": ["work"], "unasked": ["my"]}));
        assert!(rule.unasked(&json!({"path": "my/Notes"})));
        for path in [
            "family/a",
            "work/a",
            "my/../family/a",
            "my\\..\\family/a",
            "MY/a",
            "",
        ] {
            assert!(!rule.unasked(&json!({ "path": path })), "{path}");
        }
        assert!(!rule.unasked(&json!({"path": ["my/a"]})));
        assert!(!rule.unasked(&json!({"to": "my/a"})));
        assert!(!write_rule().unasked(&json!({"path": "my/a.txt"})));
    }

    #[test]
    fn always_and_unreadable_marks_never_remember() {
        for mark in [
            json!("always"),
            json!("sometimes"),
            json!(null),
            json!(false),
            json!({}),
            json!(["path", ["my"]]),
            json!({"area_of": "path"}),
            json!({"area_of": "path", "remember": "my"}),
            json!({"area_of": "path", "remember": ["my"], "except": ["my/Taxes"]}),
        ] {
            let rule = rule(mark.clone());
            assert_eq!(rule, AskRule::Always, "{mark}");
            assert_eq!(rule.grant(WRITE, &json!({"path": "my/a.txt"})), None);
        }
    }

    #[test]
    fn area_rule_remembers_listed_areas_only() {
        let rule = write_rule();
        for path in ["my/a.txt", "/my/Notes/b.md", "my"] {
            let grant = rule.grant(WRITE, &json!({ "path": path }));
            assert_eq!(
                grant.as_deref(),
                Some("mcp__tablinum__file_write my"),
                "{path}"
            );
        }
        for arguments in [
            json!({"path": "family/a.txt"}),
            json!({"path": "/family/a.txt"}),
            json!({"path": "MY/a.txt"}),
            json!({"path": " my/a.txt"}),
            json!({"path": "my /a.txt"}),
            json!({"path": "my\\..\\family/a.txt"}),
            json!({"path": "my/../family/a.txt"}),
            json!({"path": "my/./a.txt"}),
            json!({"path": "my//a.txt"}),
            json!({"path": "mystery/a.txt"}),
            json!({"path": ""}),
            json!({"path": "/"}),
            json!({"path": ["my/a.txt"]}),
            json!({"to": "my/a.txt"}),
            json!({}),
            json!(null),
        ] {
            assert_eq!(rule.grant(WRITE, &arguments), None, "{arguments}");
        }
    }
}

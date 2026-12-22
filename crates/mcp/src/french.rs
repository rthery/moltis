//! French text of an approval card, sent by the server (Vesta fork).

use {serde::Deserialize, serde_json::Value};

/// `_meta` key of a tool's [`FrenchCard`].
pub const FRENCH_META_KEY: &str = "penates/fr";

const MAX_TITLE_CHARS: usize = 80;
const MAX_CONFIRM_CHARS: usize = 200;

/// `{"title": "Créer un album", "confirm": "Album {name}"}`, both one bounded line of
/// plain text.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FrenchCard {
    pub title: String,
    pub confirm: String,
}

impl FrenchCard {
    /// Reads the tool's `_meta`; `None` keeps the whole card in English.
    pub fn from_meta(meta: Option<&Value>) -> Option<Self> {
        let mark = meta?.get(FRENCH_META_KEY)?;
        // Serde would also read a struct from an array.
        if !mark.is_object() {
            return None;
        }
        let card = Self::deserialize(mark).ok()?;
        (is_line(&card.title, MAX_TITLE_CHARS) && is_line(&card.confirm, MAX_CONFIRM_CHARS))
            .then_some(card)
    }
}

fn is_line(text: &str, max_chars: usize) -> bool {
    !text.trim().is_empty()
        && text.chars().count() <= max_chars
        && !text
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

#[cfg(test)]
mod tests {
    use {super::*, serde_json::json};

    fn card(mark: Value) -> Option<FrenchCard> {
        FrenchCard::from_meta(Some(&json!({ FRENCH_META_KEY: mark })))
    }

    #[test]
    fn reads_title_and_confirm() {
        let longest = "é".repeat(MAX_TITLE_CHARS);
        for title in ["Créer un album", longest.as_str()] {
            assert_eq!(
                card(json!({"title": title, "confirm": "Album {name}"})),
                Some(FrenchCard {
                    title: title.into(),
                    confirm: "Album {name}".into(),
                })
            );
        }
    }

    #[test]
    fn unusable_marks_keep_english() {
        assert_eq!(FrenchCard::from_meta(None), None);
        assert_eq!(FrenchCard::from_meta(Some(&json!({}))), None);
        for mark in [
            json!(null),
            json!("Créer un album"),
            json!(["Créer un album", "Album {name}"]),
            json!({"title": "Créer un album"}),
            json!({"confirm": "Album {name}"}),
            json!({"title": 1, "confirm": "Album {name}"}),
            json!({"title": " ", "confirm": "Album {name}"}),
            json!({"title": "Créer un album", "confirm": ""}),
            json!({"title": "é".repeat(MAX_TITLE_CHARS + 1), "confirm": "Album"}),
            json!({"title": "Album", "confirm": "é".repeat(MAX_CONFIRM_CHARS + 1)}),
            json!({"title": "Album\n\n\n", "confirm": "Album"}),
            json!({"title": "Album", "confirm": "Album\u{2028}{name}"}),
        ] {
            assert_eq!(card(mark.clone()), None, "{mark}");
        }
    }
}

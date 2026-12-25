//! A greeting and its answer, left out of what the model reads once the chat is about something
//! else (PEN-697). With them in view, a 4B model brings the day's events back in most of the
//! small talk that follows, whatever the brief says.

use super::*;

/// Asked or changed about an event she has just named.
const ABOUT_IT: &[&str] = &[
    "heure",
    "où",
    "décale",
    "décaler",
    "déplace",
    "déplacer",
    "annule",
    "annuler",
    "reporte",
    "reporter",
    "rappelle",
    "rappeler",
    "time",
    "where",
    "move",
    "cancel",
    "reschedule",
    "remind",
];
/// Words of her answer that say nothing about what it was on.
const COMMON: &[&str] = &[
    "aujourd",
    "demain",
    "journée",
    "bonjour",
    "bonsoir",
    "bonne",
    "belle",
    "matin",
    "après",
    "today",
    "tomorrow",
    "morning",
    "afternoon",
    "evening",
    "hello",
    "there",
    "about",
    "avoir",
    "faire",
    "petit",
    "petite",
    "toujours",
    "encore",
];
const COMMON_LENGTH: usize = 5;
/// "Avec qui ?", "Et après ?"
const SHORT_QUESTION: usize = 4;

/// Removes the greeting `history` starts with, and her answer, unless the user came back to it
/// since: in `new` or before. Removed or not, the rest is sent again word for word.
pub(crate) fn leave_hello_out(history: &mut Vec<Value>, new: Option<&str>) {
    let is_user = |message: &Value| message["role"] == "user";
    let text = |message: &Value| crate::dates::stored_text(&message["content"]).map(str::to_owned);
    let Some(hello) = history.iter().position(is_user) else {
        return;
    };
    if text(&history[hello]).and_then(|t| opening(&t)) != Some(Opening::Hello) {
        return;
    }
    let next = history[hello + 1..]
        .iter()
        .position(is_user)
        .map_or(history.len(), |at| hello + 1 + at);
    let answer: String = history[hello + 1..next]
        .iter()
        .filter(|message| message["role"] == "assistant")
        .filter_map(text)
        .collect();
    let said = history[next..]
        .iter()
        .filter(|m| is_user(m))
        .filter_map(text);
    if !said
        .chain(new.map(str::to_owned))
        .any(|said| comes_back(&said, &answer))
    {
        history.drain(..next);
    }
}

/// Whether `said` is about her `answer` to the greeting.
fn comes_back(said: &str, answer: &str) -> bool {
    let low = plain(said);
    if asks_news(&low) {
        return true;
    }
    let short =
        said.contains('?') && words(&low).count() <= SHORT_QUESTION && opening(said).is_none();
    // A name is not enough: "Léa a encore perdu son bonnet" is not about Léa's swimming.
    let named = |word: &str| {
        word.chars().count() >= COMMON_LENGTH
            && !COMMON.contains(&word)
            && words(answer).any(|w| w == word)
    };
    short || words(&low).any(|word| ABOUT_IT.contains(&word) || named(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = "Bonjour Ann, il pleut aujourd'hui. Tu as un appel avec la banque à 11 h, et Léa va à la piscine à 17 h.";

    fn left(said: &[&str], new: &str) -> usize {
        let message = |role: &str, text: &str| json!({"role": role, "content": text});
        let mut history = vec![message("user", said[0]), message("assistant", ANSWER)];
        for text in &said[1..] {
            history.extend([message("user", text), message("assistant", "Oh non.")]);
        }
        let whole = history.len();
        leave_hello_out(&mut history, Some(new));
        whole - history.len()
    }

    #[test]
    fn small_talk_and_other_requests_leave_the_greeting_out() {
        for new in [
            "Léa a encore perdu son bonnet",
            "Tu crois que je dois en racheter un ?",
            "Ça va ?",
            "Merci, à plus tard",
            "J'ai quoi cet après-midi ?",
            "Demain je me lève tôt",
            "",
        ] {
            assert_eq!(left(&["Bonjour"], new), 2, "{new}");
        }
        assert_eq!(left(&["Bonjour", "Moi j'ai mal dormi"], "Merci"), 2);
    }

    #[test]
    fn a_greeting_with_stored_notes_is_left_out() {
        for spoken in ["Bonjour", "Bonjour Vesta"] {
            let mut hello = moltis_sessions::PersistedMessage::user(spoken);
            if let moltis_sessions::PersistedMessage::User { turn_notes, .. } = &mut hello {
                *turn_notes = Some("[Spoken.]\n\n[vendredi: 2026-12-25]".into());
            }
            let answer = json!({"role": "assistant", "content": ANSWER});
            let mut history = vec![hello.to_value(), answer];
            assert!(history[0]["turn_notes"].is_string());
            leave_hello_out(&mut history, Some("Léa a encore perdu son bonnet"));
            assert!(history.is_empty(), "{spoken}");
        }
    }

    #[test]
    fn coming_back_to_her_answer_keeps_it_for_the_rest_of_the_chat() {
        for new in [
            "C'est à quelle heure ?",
            "Avec qui ?",
            "Ah oui, j'avais oublié la banque",
            "Tu peux la décaler à demain ?",
            "Et sinon, quoi de neuf ?",
        ] {
            assert_eq!(left(&["Bonjour"], new), 0, "{new}");
        }
        assert_eq!(left(&["Bonjour", "Avec qui ?"], "Merci"), 0);
    }

    #[test]
    fn a_chat_that_starts_otherwise_stays_whole() {
        for first in [
            "Quoi de neuf ?",
            "Salut, ça va ?",
            "Bonjour, envoie le contrat à Paul",
            "[Conversation Summary]\n\nBonjour",
            "[Conversation Compacted]\n\nBonjour",
        ] {
            assert_eq!(left(&[first], "Merci"), 0, "{first}");
        }
        let mut none = Vec::new();
        leave_hello_out(&mut none, Some("Bonjour"));
        assert!(none.is_empty());
    }
}

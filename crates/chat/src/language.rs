//! The language of a typed message, from its small words. A 4B model told to "answer in the
//! language of the message" sometimes greets in French whoever writes English.

use moltis_config::AnswerLanguage;

const FRENCH: &[&str] = &[
    "ai", "aide", "au", "aujourd", "aux", "avec", "bonjour", "bonne", "bonsoir", "ce", "ces",
    "cette", "combien", "comment", "dans", "de", "demain", "des", "du", "elle", "est", "et",
    "hier", "il", "je", "la", "le", "les", "leur", "ma", "mais", "merci", "mes", "moi", "mon",
    "ne", "nous", "nuit", "oui", "ou", "pas", "pour", "pourquoi", "qu", "quand", "que", "quel",
    "quelle", "quelles", "quels", "qui", "quoi", "sa", "salut", "ses", "soir", "suis", "sur", "ta",
    "tes", "toi", "ton", "tu", "un", "une", "vous",
];
const ENGLISH: &[&str] = &[
    "an",
    "and",
    "any",
    "are",
    "at",
    "can",
    "did",
    "do",
    "does",
    "evening",
    "for",
    "from",
    "good",
    "have",
    "hello",
    "hey",
    "hi",
    "how",
    "i",
    "in",
    "is",
    "it",
    "my",
    "need",
    "night",
    "of",
    "please",
    "should",
    "some",
    "something",
    "thank",
    "thanks",
    "that",
    "the",
    "there",
    "this",
    "to",
    "today",
    "tomorrow",
    "was",
    "we",
    "what",
    "when",
    "where",
    "which",
    "who",
    "why",
    "with",
    "would",
    "yes",
    "you",
    "your",
];

/// `None` when the message does not tell: a title, a name, "ok".
#[must_use]
pub(crate) fn written_language(text: &str) -> Option<AnswerLanguage> {
    let (mut french, mut english) = (0_u32, 0_u32);
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        let is = |list: &[&str]| list.iter().any(|w| w.eq_ignore_ascii_case(word));
        if is(FRENCH) || word.chars().any(|c| "àâçèéêëîïôùûœ".contains(c)) {
            french += 1;
        } else if is(ENGLISH) {
            english += 1;
        }
    }
    match french.cmp(&english) {
        std::cmp::Ordering::Greater => Some(AnswerLanguage::Fr),
        std::cmp::Ordering::Less => Some(AnswerLanguage::En),
        std::cmp::Ordering::Equal => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_words_tell_french_from_english() {
        for text in [
            "Bonjour Vesta",
            "Quoi de neuf ?",
            "J'ai quoi demain ?",
            "Et mercredi ?",
            "Allume la lumière du salon",
            "Bonsoir",
            "Retrouve le mail de la facture d'énergie",
            "On regarde quoi ce soir ?",
        ] {
            assert_eq!(written_language(text), Some(AnswerLanguage::Fr), "{text}");
        }
        for text in [
            "Hi Vesta!",
            "What's on today?",
            "Show me photos of Léa from last summer",
            "I had a rough day",
            "Order me a pizza, please",
            "Did the school write to me?",
        ] {
            assert_eq!(written_language(text), Some(AnswerLanguage::En), "{text}");
        }
        for text in ["", "ok", "Abbey Road", "👍", "12:30"] {
            assert_eq!(written_language(text), None, "{text}");
        }
    }
}

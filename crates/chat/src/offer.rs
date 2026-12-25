//! Offers to remember a lasting fact the user mentions in passing: an exam date, an allergy, a
//! taste (PEN-683). A rule on the message, no model call: in the same turn a 4B model either
//! forgets to offer or says that it has saved. Nothing is kept unless the user taps the offer.

use std::sync::Arc;

use {
    moltis_sessions::{Result, state_store::SessionStateStore},
    serde_json::Value,
    tracing::warn,
};

/// Field of the final `chat` event that carries the offer.
pub(crate) const FIELD: &str = "rememberOffer";
/// Where a chat's offers wait for a tap, each under its run id.
const NAMESPACE: &str = "remember_offer";
/// In place of the fact once it is saved.
const SAVED: &str = "";
/// Offers a chat keeps waiting.
const MAX_WAITING: usize = 20;

/// In a sentence longer than this, the fact is not the point.
const MAX_WORDS: usize = 30;
const MAX_CHARS: usize = 240;

/// Never offered: memory is a plain file.
const SECRETS: &[&str] = &[
    "mot de passe",
    "password",
    "passcode",
    "code pin",
    "digicode",
    "iban",
    "carte bancaire",
    "credit card",
    "numéro de sécu",
    "wi-fi",
];
const SECRET_WORDS: &[&str] = &["code", "codes", "mdp", "wifi", "pin"];
/// Asked, supposed, or about her or her answer.
const NOT_TOLD: &[&str] = &[
    "peux-tu",
    "tu peux",
    "pourrais-tu",
    "tu pourrais",
    "est-ce que",
    "est ce que",
    "il faut que tu",
    "je veux que tu",
    "dis-moi",
    "can you",
    "could you",
    "would you",
    "will you",
    "i want you to",
    "peut-être",
    "peut être",
    "maybe",
    "perhaps",
    "j'ai l'impression",
    "on dirait",
    "imagine",
    "comme si",
    "as if",
    "blague",
    "joke",
];
/// A sentence that starts with one asks for something or supposes it.
const ASKING: &[&str] = &[
    "ajoute", "ajouter", "mets", "met", "note", "crée", "cree", "envoie", "écris", "ecris",
    "rappelle", "cherche", "trouve", "retrouve", "montre", "donne", "propose", "dis", "lis",
    "ouvre", "supprime", "annule", "déplace", "décale", "prépare", "regarde", "explique",
    "raconte", "fais", "inscris", "réserve", "reserve", "planifie", "si", "quand", "qui", "que",
    "quoi", "quel", "quelle", "où", "comment", "pourquoi", "combien", "add", "put", "create",
    "send", "write", "remind", "find", "show", "give", "tell", "look", "open", "delete", "cancel",
    "move", "make", "suggest", "play", "read", "if", "when", "who", "what", "which", "where",
    "how", "why", "is", "are", "does", "do", "did", "search", "book", "schedule", "please",
];

const HEALTH: &[&str] = &[
    "allergique",
    "allergiques",
    "allergie",
    "allergies",
    "intolérant",
    "intolérante",
    "intolerant",
    "intolerante",
    "végétarien",
    "végétarienne",
    "vegetarien",
    "vegetarienne",
    "végétalien",
    "végétalienne",
    "végane",
    "vegan",
    "diabétique",
    "diabetique",
    "asthmatique",
    "épileptique",
    "cœliaque",
    "coeliaque",
    "enceinte",
    "allergic",
    "allergy",
    "vegetarian",
    "diabetic",
    "asthmatic",
    "epileptic",
    "coeliac",
    "celiac",
    "pregnant",
    "halal",
    "casher",
    "kosher",
    "daltonien",
    "daltonienne",
    "dyslexique",
    "dyslexic",
    "colorblind",
];
/// Said with whose they are: "l'asthme du petit", "Noah's epilepsy", "my asthma".
const CONDITIONS: &[&str] = &[
    "asthme",
    "asthma",
    "épilepsie",
    "epilepsie",
    "epilepsy",
    "diabète",
    "diabete",
    "diabetes",
    "migraines",
    "dyslexie",
    "dyslexia",
    "arthrose",
    "arthritis",
];
/// Worth remembering with a date.
const EVENTS: &[&str] = &[
    "examen",
    "examens",
    "exam",
    "exams",
    "partiel",
    "partiels",
    "brevet",
    "bac",
    "concours",
    "permis",
    "oral",
    "soutenance",
    "audition",
    "spectacle",
    "tournoi",
    "compétition",
    "competition",
    "marathon",
    "opération",
    "operation",
    "opéré",
    "opérée",
    "opere",
    "operee",
    "opérer",
    "opère",
    "surgery",
    "accouchement",
    "terme",
    "mariage",
    "marie",
    "marient",
    "wedding",
    "married",
    "déménage",
    "déménagent",
    "déménageons",
    "demenage",
    "moving",
    "rentrée",
    "commence",
    "commencent",
    "starts",
    "recital",
    "tournament",
    "audition",
    "due",
    "retraite",
    "retires",
    "retirement",
    "finals",
    "gala",
];
const BIRTHDAYS: &[&str] = &["anniversaire", "anniv", "birthday", "né", "née", "born"];
const MONTHS: &[&str] = &[
    "janvier",
    "février",
    "fevrier",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "aout",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
    "decembre",
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "jan",
    "feb",
    "aug",
    "sept",
    "oct",
    "nov",
    "dec",
];
const DAYS: &[&str] = &[
    "lundi",
    "lundis",
    "mardi",
    "mardis",
    "mercredi",
    "mercredis",
    "jeudi",
    "jeudis",
    "vendredi",
    "vendredis",
    "samedi",
    "samedis",
    "dimanche",
    "dimanches",
    "monday",
    "mondays",
    "tuesday",
    "tuesdays",
    "wednesday",
    "wednesdays",
    "thursday",
    "thursdays",
    "friday",
    "fridays",
    "saturday",
    "saturdays",
    "sunday",
    "sundays",
];
/// Third or first person of a taste, and what may stand between it and its object.
const TASTES: &[&str] = &[
    "aime",
    "aiment",
    "adore",
    "adorent",
    "déteste",
    "détestent",
    "deteste",
    "detestent",
    "préfère",
    "préfèrent",
    "prefere",
    "preferent",
    "supporte",
    "supportent",
    "mange",
    "mangent",
    "love",
    "loves",
    "hate",
    "hates",
    "prefer",
    "prefers",
    "like",
    "likes",
    "stand",
    "eat",
    "eats",
];
/// These say a taste only when denied: "ne mange pas de viande", "can't stand".
const DENIED_TASTES: &[&str] = &[
    "supporte",
    "supportent",
    "mange",
    "mangent",
    "like",
    "likes",
    "stand",
    "eat",
    "eats",
];
const DENIALS: &[&str] = &[
    "pas", "plus", "jamais", "aucun", "aucune", "t", "never", "not", "cannot",
];
const FILLERS: &[&str] = &[
    "pas",
    "plus",
    "jamais",
    "du",
    "tout",
    "vraiment",
    "trop",
    "beaucoup",
    "bien",
    "que",
    "mieux",
    "really",
    "absolutely",
    "to",
    "eating",
    "any",
    "manger",
    "faire",
    "jouer",
    "trop",
];
const ARTICLES: &[&str] = &["le", "la", "les", "l", "de", "d", "des", "au", "aux", "à"];
/// An object that points at what is on screen or was just said.
const POINTING: &[&str] = &[
    "ce",
    "cet",
    "cette",
    "ces",
    "ça",
    "ca",
    "cela",
    "celui",
    "celle",
    "ceux",
    "celles",
    "ton",
    "ta",
    "tes",
    "te",
    "vous",
    "toi",
    "autre",
    "autres",
    "premier",
    "première",
    "premiere",
    "deuxième",
    "deuxieme",
    "second",
    "seconde",
    "dernier",
    "dernière",
    "derniere",
    "idée",
    "idee",
    "recette",
    "photo",
    "photos",
    "réponse",
    "version",
    "façon",
    "quand",
    "comment",
    "film",
    "fin",
    "this",
    "that",
    "these",
    "those",
    "it",
    "them",
    "you",
    "your",
    "the",
    "how",
    "when",
    "what",
    "one",
    "first",
    "last",
    "other",
    "idea",
    "him",
    "her",
    "me",
    "us",
    "so",
    "much",
    "a",
    "an",
    "today",
    "tonight",
    "aujourd",
    "soir",
    "midi",
    "monde",
];

/// Too common to tell one fact from another. Names, "je", "mon" and denials do.
const STOPWORDS: &[&str] = &[
    "le", "la", "les", "l", "un", "une", "de", "du", "des", "d", "au", "aux", "à", "et", "en",
    "est", "sont", "the", "a", "an", "of", "to", "in", "on", "at", "and", "is", "are",
];

/// Lowercase with plain apostrophes, for matching only.
fn plain(text: &str) -> String {
    text.to_lowercase().replace(['’', 'ʼ'], "'")
}

fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect()
}

/// The sentence of `message` that states a lasting fact, as the user wrote it.
pub(crate) fn lasting_fact(message: &str) -> Option<String> {
    message
        .split_inclusive(['.', '!', '?', '\n', ';'])
        .filter(|sentence| !sentence.trim_end().ends_with('?') && !sentence.contains(unseen))
        .map(|sentence| sentence.trim().trim_end_matches(['.', '!', ';']).trim())
        .find(|sentence| states_a_fact(sentence))
        .map(|sentence| sentence.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// What she tried to save by herself, when it is short and holds no secret.
pub(crate) fn tried(content: &str) -> Option<String> {
    let content = content.trim().trim_start_matches("- ");
    let low = plain(content);
    let words = words(&low);
    (content.chars().count() <= MAX_CHARS
        && !content.contains(char::is_control)
        && !content.contains(unseen)
        && (2..=MAX_WORDS).contains(&words.len())
        && !secret(content))
    .then(|| content.to_owned())
}

/// Characters that show nothing or turn the text around: the button would not read as what is
/// saved. The selector of coloured emojis is left alone.
const fn unseen(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0e}'
        | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0000}'..='\u{e0fff}')
}

/// Whether the text is about a code or a password.
pub(crate) fn secret(text: &str) -> bool {
    let low = plain(text);
    SECRETS.iter().any(|p| low.contains(p)) || words(&low).iter().any(|w| SECRET_WORDS.contains(w))
}

fn states_a_fact(sentence: &str) -> bool {
    if sentence.chars().count() > MAX_CHARS {
        return false;
    }
    let low = plain(sentence);
    let words = words(&low);
    if words.len() < 3
        || words.len() > MAX_WORDS
        || ASKING.contains(&words[0])
        || NOT_TOLD.iter().any(|p| low.contains(p))
        || secret(sentence)
    {
        return false;
    }
    let has = |list: &[&str]| words.iter().any(|w| list.contains(w));
    health(&words)
        || (has(EVENTS) && dated(&words))
        || (has(BIRTHDAYS) && dated(&words))
        || named(&low)
        || every_week(&words)
        || [
            "refuse de manger",
            "refuse toujours de manger",
            "refuses to eat",
        ]
        .iter()
        .any(|p| low.contains(p))
        || words.iter().enumerate().any(|(at, _)| taste(&words, at))
}

/// "Allergique" with someone it is said of: "je suis", "Tom est", "she's".
fn health(words: &[&str]) -> bool {
    const SAID_OF: &[&str] = &[
        "suis", "est", "sont", "am", "m", "is", "are", "s", "re", "ai", "a", "ont", "have", "has",
        "devenu", "devenue", "became", "been", "mange", "mangent", "eats", "fait",
    ];
    const WHOSE: &[&str] = &[
        "mon", "ma", "mes", "son", "sa", "ses", "my", "his", "her", "s",
    ];
    words.iter().enumerate().any(|(at, word)| {
        HEALTH.contains(word)
            && words[at.saturating_sub(4)..at]
                .iter()
                .any(|w| SAID_OF.contains(w))
            || CONDITIONS.contains(word)
                && (at > 0 && WHOSE.contains(&words[at - 1])
                    || words.get(at + 1).is_some_and(|w| ["de", "du"].contains(w)))
    })
}

/// A day and its month, a month alone after "en" or "in", or "14/01".
fn dated(words: &[&str]) -> bool {
    let day = |word: Option<&&str>| {
        word.is_some_and(|w| {
            let digits = w.trim_end_matches(|c: char| c.is_alphabetic());
            digits.parse::<u32>().is_ok_and(|n| (1..=31).contains(&n))
        })
    };
    words.iter().enumerate().any(|(at, word)| {
        let before = at.checked_sub(1).and_then(|at| words.get(at));
        MONTHS.contains(word)
            && (day(before)
                || day(words.get(at + 1))
                || before
                    .is_some_and(|w| ["en", "in", "de", "of", "début", "fin", "mi"].contains(w)))
    }) || words
        .windows(3)
        .any(|w| w[0] == "le" && day(Some(&w[1])) && w[2].parse::<u32>().is_ok_and(|m| m <= 12))
}

/// "Mon chat s'appelle Moka", "his teacher is called", "ma couleur préférée est le vert".
fn named(low: &str) -> bool {
    [
        " s'appelle ",
        " s'appellent ",
        " is called ",
        " is named ",
        "'s name is ",
        " name is ",
    ]
    .iter()
    .any(|p| low.contains(p))
        || (["préféré", "favori", "favourite", "favorite"]
            .iter()
            .any(|p| low.contains(p))
            && [" est ", " c'est ", " sont ", " is ", " are "]
                .iter()
                .any(|p| low.contains(p)))
        || [
            " fait du ",
            " porte du ",
            " chausse du ",
            " taille ",
            " pointure ",
            " size ",
        ]
        .iter()
        .any(|p| low.contains(p) && low.chars().any(|c| c.is_ascii_digit()))
}

/// "Tous les mardis", "every Tuesday", "on Tuesdays".
fn every_week(words: &[&str]) -> bool {
    words.iter().enumerate().any(|(at, word)| {
        let before = |n: usize| at.checked_sub(n).and_then(|at| words.get(at)).copied();
        DAYS.contains(word)
            && (before(1).is_some_and(|w| ["chaque", "every"].contains(&w))
                || (before(1) == Some("les")
                    && word.ends_with('s')
                    && before(2).is_some_and(|w| !TASTES.contains(&w)))
                || (before(1) == Some("on") && word.ends_with("days")))
    })
}

/// The verb at `at` states a taste: someone else than "tu" does it, and its object is a kind of
/// thing, not what is on screen.
fn taste(words: &[&str], at: usize) -> bool {
    if !TASTES.contains(&words[at]) || at == 0 {
        return false;
    }
    let english = words[at].starts_with(['l', 'h'])
        || ["prefer", "prefers", "stand", "eat", "eats"].contains(&words[at]);
    // "I'd love", "would hate".
    if ["d", "would", "tu", "you", "to", "me", "te"].contains(&words[at - 1]) {
        return false;
    }
    let denied = if english {
        DENIALS.contains(&words[at - 1])
    } else {
        words.get(at + 1).is_some_and(|w| DENIALS.contains(w))
    };
    if DENIED_TASTES.contains(&words[at]) && !denied {
        return false;
    }
    let mut object = words[at + 1..].iter().skip_while(|w| FILLERS.contains(w));
    let Some(first) = object.next() else {
        return false;
    };
    if POINTING.contains(first) {
        return false;
    }
    if !ARTICLES.contains(first) {
        return english;
    }
    object
        .next()
        .is_some_and(|w| !POINTING.contains(w) && !DAYS.contains(w))
}

/// Keeps the offer of `payload` for a later tap, or takes it out when it cannot be kept.
/// `there` says whether the chat still has messages: it may be emptied or deleted meanwhile.
pub(crate) async fn keep(
    payload: &mut Value,
    store: Option<&SessionStateStore>,
    session_key: &str,
    run_id: &str,
    there: impl Future<Output = bool>,
) {
    let Some(fact) = payload.get(FIELD).and_then(Value::as_str) else {
        return;
    };
    let kept = match store {
        Some(store) => match store_offer(store, session_key, run_id, fact).await {
            // Asked after the write: whoever empties the chat drops its messages first.
            Ok(()) if there.await => true,
            Ok(()) => {
                forget_offers(store, session_key).await;
                false
            },
            Err(error) => {
                warn!(%error, "an offer to remember was not kept");
                false
            },
        },
        None => false,
    };
    if !kept && let Some(payload) = payload.as_object_mut() {
        payload.remove(FIELD);
    }
}

async fn store_offer(
    store: &SessionStateStore,
    session_key: &str,
    run_id: &str,
    fact: &str,
) -> Result<()> {
    let mut waiting = store.list(session_key, NAMESPACE).await?;
    if waiting.len() >= MAX_WAITING {
        waiting.sort_by_key(|entry| entry.updated_at);
        for old in &waiting[..=waiting.len() - MAX_WAITING] {
            store.delete(session_key, NAMESPACE, &old.key).await?;
        }
    }
    store.set(session_key, NAMESPACE, run_id, fact).await
}

/// What a tap on an offer did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Tap {
    /// Saved, as this text.
    Saved(String),
    /// An earlier tap saved it, from another tab for one.
    AlreadySaved,
    /// No such offer in this chat.
    Unknown,
}

/// Saves the offer of `run_id` with `save`, once: a second tap waits for the first. After a
/// failure the offer still waits.
pub(crate) async fn tap<F: Future<Output = anyhow::Result<String>>>(
    store: &SessionStateStore,
    session_key: &str,
    run_id: &str,
    save: impl FnOnce(String) -> F,
) -> anyhow::Result<Tap> {
    static SAVING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one_at_a_time = SAVING.lock().await;
    let Some(fact) = store.get(session_key, NAMESPACE, run_id).await? else {
        return Ok(Tap::Unknown);
    };
    if fact == SAVED {
        return Ok(Tap::AlreadySaved);
    }
    let content = save(fact.clone()).await?;
    if let Err(error) = settled(store, session_key, run_id, &fact).await {
        warn!(%error, "an offer that was saved still waits");
    }
    Ok(Tap::Saved(content))
}

/// Notes that the offer of `run_id` is saved, and with it the others of the chat for this fact.
async fn settled(
    store: &SessionStateStore,
    session_key: &str,
    run_id: &str,
    fact: &str,
) -> Result<()> {
    store.set(session_key, NAMESPACE, run_id, SAVED).await?;
    for other in store.list(session_key, NAMESPACE).await? {
        if other.value == fact {
            store.set(session_key, NAMESPACE, &other.key, SAVED).await?;
        }
    }
    Ok(())
}

/// Longest part of a fact shown in the question.
const MAX_ASKED: usize = 120;
const YES: &[&str] = &[
    "oui",
    "ouais",
    "yes",
    "yeah",
    "yep",
    "ok",
    "okay",
    "sure",
    "volontiers",
    "d accord",
    "vas y",
    "bien sûr",
    "avec plaisir",
    "go ahead",
    "please do",
];
/// What a bare yes may hold besides.
const YES_TOO: &[&str] = &[
    "s", "il", "te", "vous", "plaît", "plait", "stp", "svp", "merci", "please", "thanks", "thank",
    "you", "note", "retiens", "le", "la", "it", "do", "vesta",
];

/// An offer the user says yes to in words. Saved like a tap: once, the text kept here.
#[derive(Clone)]
pub(crate) struct Accepted {
    store: Arc<SessionStateStore>,
    session_key: String,
    run_id: String,
    pub(crate) fact: String,
    /// Whether the answer ended on our [`question`]. Otherwise the yes may be to something else.
    pub(crate) asked: bool,
}

impl Accepted {
    pub(crate) async fn tap<F: Future<Output = anyhow::Result<String>>>(
        &self,
        save: impl FnOnce(String) -> F,
    ) -> anyhow::Result<Tap> {
        tap(&self.store, &self.session_key, &self.run_id, save).await
    }
}

/// The offer `message` may accept: a bare yes, right after an answer whose own offer still
/// waits. It accepts it only when `asked`.
pub(crate) async fn accepted(
    store: Option<&Arc<SessionStateStore>>,
    session_key: &str,
    history: &[Value],
    message: &str,
) -> Option<Accepted> {
    let last = history.last().filter(|last| last["role"] == "assistant")?;
    if !says_yes(message) {
        return None;
    }
    let reply = crate::dates::stored_text(&last["content"])?.trim_end();
    let (store, run_id) = (store?, last["run_id"].as_str()?);
    let fact = match store.get(session_key, NAMESPACE, run_id).await {
        Ok(fact) => fact.filter(|fact| fact != SAVED)?,
        Err(error) => {
            warn!(%error, "an accepted offer could not be read");
            return None;
        },
    };
    let asked = [true, false]
        .iter()
        .any(|&french| reply.ends_with(&question(&fact, french)));
    Some(Accepted {
        store: Arc::clone(store),
        session_key: session_key.to_owned(),
        run_id: run_id.to_owned(),
        fact,
        asked,
    })
}

fn says_yes(message: &str) -> bool {
    if message.contains('?') {
        return false;
    }
    let message = plain(message);
    let said = words(&message).join(" ");
    YES.iter()
        .filter_map(|yes| said.strip_prefix(yes))
        .any(|rest| {
            (rest.is_empty() || rest.starts_with(' '))
                && rest
                    .split(' ')
                    .all(|word| word.is_empty() || YES_TOO.contains(&word) || YES.contains(&word))
        })
}

/// What an answer ends on when its offer waits. A yes counts right after these words only, so
/// they show what it would save.
pub(crate) fn question(fact: &str, french: bool) -> String {
    let mut shown = String::with_capacity(fact.len().min(MAX_ASKED) + '…'.len_utf8());
    for word in fact.split_whitespace() {
        if shown.len() + word.len() >= MAX_ASKED {
            if shown.is_empty() {
                shown.extend(word.chars().take(MAX_ASKED / 4));
            }
            shown.push('…');
            break;
        }
        if !shown.is_empty() {
            shown.push(' ');
        }
        shown.push_str(word);
    }
    if french {
        format!("Rien n'est encore enregistré. Je retiens « {shown} » ?")
    } else {
        format!("Nothing is saved yet. Should I remember “{shown}”?")
    }
}

/// The fact as it is written to memory.
pub(crate) fn dated_note(fact: &str, today: &str) -> String {
    let noted = match crate::language::written_language(fact) {
        Some(moltis_config::AnswerLanguage::Fr) => "noté le",
        _ => "noted",
    };
    format!("{fact} ({noted} {today})")
}

/// Drops the offers of a chat that is emptied: they quote it.
pub async fn forget_offers(store: &SessionStateStore, session_key: &str) {
    if let Err(error) = store.delete_all(session_key, NAMESPACE).await {
        warn!(%error, "the offers of a cleared chat were not dropped");
    }
}

/// Whether `memory` already says it: every telling word is on one of its lines, denied or not
/// as in `fact`.
pub(crate) fn known(fact: &str, memory: &str) -> bool {
    memory.lines().any(|line| says(line, fact))
}

/// Whether `text` holds every telling word of `fact`, and denies it only if `fact` does.
pub(crate) fn says(text: &str, fact: &str) -> bool {
    let (text, fact) = (plain(text), plain(fact));
    let (said, fact) = (words(&text), words(&fact));
    let denied = |words: &[&str]| {
        words
            .iter()
            .any(|w| DENIALS.contains(w) || ["n", "ne", "no"].contains(w))
    };
    let mut telling = fact.iter().filter(|w| !STOPWORDS.contains(w)).peekable();
    telling.peek().is_some() && denied(&said) == denied(&fact) && telling.all(|w| said.contains(w))
}

#[cfg(test)]
#[path = "offer_tests.rs"]
pub(crate) mod tests;

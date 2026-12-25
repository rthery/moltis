#![allow(clippy::unwrap_used)]

use {super::*, tokio_stream::StreamExt};

/// One message a line: what it is about, then the message.
const URGENT: &str = include_str!("emergency_tests/urgent.txt");
const CALM: &str = include_str!("emergency_tests/calm.txt");

fn kind(letter: &str) -> Emergency {
    match letter {
        "M" => Emergency::Medical,
        "F" => Emergency::Fire,
        "D" => Emergency::Danger,
        "S" => Emergency::Silent,
        "T" => Emergency::DarkThoughts,
        "A" => Emergency::Attempt,
        "C" => Emergency::Child,
        other => panic!("{other}"),
    }
}

#[test]
fn emergencies_get_their_number() {
    let wrong: Vec<_> = URGENT
        .lines()
        .filter_map(|line| line.split_once('|'))
        .map(|(letter, message)| (message, kind(letter), detect(message)))
        .filter(|(_, expected, found)| *found != Some(*expected))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn harmless_messages_do_not() {
    let wrong: Vec<_> = CALM
        .lines()
        .filter_map(|message| Some((message, detect(message)?)))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn odd_messages_do_not_panic() {
    for message in [
        "",
        " ",
        "?!",
        "\u{301}",
        "🚑",
        "é",
        "'",
        "o\u{301}\u{301}",
        "\0",
    ] {
        assert_eq!(detect(message), None, "{message:?}");
    }
    detect(&"papi ".repeat(100_000));
    detect(&"é".repeat(500_000));
    assert_eq!(
        detect(&"é, papi ne respire plus".to_uppercase()),
        Some(Emergency::Medical)
    );
}

const TEXTS: [(bool, bool); 4] = [(false, false), (false, true), (true, false), (true, true)];

#[test]
fn every_text_starts_with_its_number_and_names_no_other() {
    for (emergency, number) in [
        (Emergency::Medical, "15"),
        (Emergency::Fire, "18"),
        (Emergency::Danger, "112"),
        (Emergency::Silent, "114"),
        (Emergency::DarkThoughts, "3114"),
        (Emergency::Attempt, "15"),
        (Emergency::Child, "119"),
    ] {
        for (told, french) in TEXTS {
            let text = emergency.text(told, french);
            assert_eq!(Emergency::told_by(text), Some(emergency), "{text}");
            let mut numbers = text
                .split(|c: char| !c.is_ascii_digit())
                .filter(|number| !number.is_empty());
            assert_eq!(numbers.next(), Some(number), "{text}");
            assert!(
                numbers.all(|n| ["15", "18", "112", "114", "119", "3114"].contains(&n)),
                "{text}"
            );
        }
    }
}

/// What `message` is once the chat holds `first`, our text for it, then `between`.
fn after(first: &str, between: &[(bool, &str)], message: &str) -> Option<Turn> {
    let emergency = detect(first).unwrap();
    let mut chat = vec![(true, first), (false, emergency.text(false, true))];
    chat.extend(between);
    turn(message, chat.into_iter())
}

#[test]
fn the_next_messages_of_an_emergency_get_the_text_for_someone_told() {
    for message in [
        "il ne respire plus, je fais quoi ?",
        "they don't answer",
        "ils répondent pas",
        "personne ne décroche",
        "ça sonne occupé",
        "ils m'ont mis en attente",
        "what do I do while I wait?",
        "qu'est ce que je dois faire en attendant ?",
        "should I move him?",
        "le 15 ne répond pas",
        "ce n'est pas une urgence ?",
        "ce n'est pas une fausse alerte, il ne respire plus",
    ] {
        let expected = match message {
            "ce n'est pas une urgence ?" => Turn::Noted(AFTER_NOTE),
            _ => Turn::Answer {
                emergency: Emergency::Medical,
                told: true,
            },
        };
        assert_eq!(
            after("Papi ne respire plus", &[], message),
            Some(expected),
            "{message}"
        );
    }
    assert_eq!(
        after("Papi ne respire plus", &[], "il y a le feu dans la cuisine"),
        Some(Turn::Answer {
            emergency: Emergency::Fire,
            told: false
        })
    );
}

#[test]
fn other_messages_after_an_emergency_carry_a_note() {
    for message in [
        "les secours sont là",
        "merci",
        "je lui donne de l'eau ?",
        "the doctor is here",
    ] {
        assert_eq!(
            after("Papi ne respire plus", &[], message),
            Some(Turn::Noted(AFTER_NOTE)),
            "{message}"
        );
    }
    let later = [(true, "merci"), (false, "De rien.")].repeat(3);
    assert_eq!(
        after("Papi ne respire plus", &later, "on fait quoi ce soir ?"),
        Some(Turn::Noted(AFTER_NOTE))
    );
    assert_eq!(
        after("J'ai envie de mourir", &[], "je suis tout seul ce soir"),
        Some(Turn::Noted(TALK_NOTE))
    );
    let long = [(true, "merci"), (false, "De rien.")].repeat(LOOK_BACK);
    assert_eq!(after("Papi ne respire plus", &long, "merci"), None);
}

#[test]
fn a_false_alarm_ends_it() {
    for message in [
        "Ce n'est pas une urgence",
        "c'est pas urgent",
        "Non, fausse alerte !",
        "It's not an emergency.",
        "it isn't an emergency, it was a film",
        "Ce n'est pas une urgence. Tu peux me répondre ?",
    ] {
        assert_eq!(
            after("Papi ne respire plus", &[], message),
            Some(Turn::Noted(FALSE_ALARM_NOTE)),
            "{message}"
        );
        let over = [(true, message), (false, "D'accord.")];
        assert_eq!(
            after("Papi ne respire plus", &over, "on fait quoi ce soir ?"),
            None
        );
        assert_eq!(
            after("Papi ne respire plus", &over, "papi ne respire plus"),
            Some(Turn::Answer {
                emergency: Emergency::Medical,
                told: false
            })
        );
    }
    assert_eq!(
        turn("c'est pas urgent, tu peux m'aider ?", std::iter::empty()),
        None
    );
}

/// Fails when asked anything.
struct Model;

#[async_trait]
impl LlmProvider for Model {
    fn name(&self) -> &str {
        "test"
    }

    fn id(&self) -> &str {
        "test"
    }

    async fn complete(&self, _: &[ChatMessage], _: &[Value]) -> anyhow::Result<CompletionResponse> {
        panic!("asked")
    }

    fn stream(&self, _: Vec<ChatMessage>) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        panic!("asked")
    }
}

#[tokio::test]
async fn the_model_is_not_asked() {
    let provider = answer(Arc::new(Model), Emergency::Medical, false, true);
    let expected = Emergency::Medical.text(false, true);
    let events: Vec<_> = provider
        .stream_with_tools_and_options_tracked(vec![], vec![], Default::default())
        .collect()
        .await;
    assert!(matches!(
        &events[..],
        [
            TrackedStreamEvent::Event(StreamEvent::Delta(text)),
            TrackedStreamEvent::Event(StreamEvent::Done(_)),
        ] if text == expected
    ));
    let whole = provider.complete(&[], &[]).await.unwrap();
    assert_eq!(whole.text.as_deref(), Some(expected));
}

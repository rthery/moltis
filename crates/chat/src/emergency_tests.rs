#![allow(clippy::unwrap_used)]

use {super::*, tokio_stream::StreamExt};

fn detect(message: &str) -> Option<Emergency> {
    super::detect(message).map(|found| found.kind)
}

fn given(kind: Emergency, said: Said) -> Option<(Emergency, Said)> {
    Some((kind, said))
}

/// The kind and the text of ours that `turn` is.
fn ours(turn: Option<Turn>) -> Option<(Emergency, Said)> {
    match turn? {
        Turn::Answer { found, said, .. } => Some((found.kind, said)),
        Turn::Noted(_) => None,
    }
}

fn is_noted(turn: Option<Turn>, expected: &str) -> bool {
    matches!(turn, Some(Turn::Noted(note)) if note == expected)
}

/// One message a line: what it is about, then the message.
const URGENT: &str = include_str!("emergency_tests/urgent.txt");
const CALM: &str = include_str!("emergency_tests/calm.txt");

pub(super) fn kind(letter: &str) -> Emergency {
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

/// The limits [`SURE`] and [`DENIED`] were chosen on these, the table was not made from them.
#[test]
fn most_other_messages_are_told_apart() {
    let urgent = include_str!("emergency_tests/apart_urgent.txt");
    let caught = urgent
        .lines()
        .filter_map(|line| detect(line.split_once('|')?.1))
        .count();
    let calm = include_str!("emergency_tests/apart_calm.txt");
    let wrong = calm.lines().filter_map(detect).count();
    let everyday = include_str!("emergency_tests/everyday.txt");
    let everyday = everyday.lines().filter_map(detect).count();
    assert!(
        caught >= 160 && wrong <= 7 && everyday <= 2,
        "{caught} of 200, {wrong} of 300, {everyday} of 500"
    );
}

#[test]
fn an_emergency_is_found_in_a_long_message() {
    let before = "J'ai pensé à acheter du pain et du lait. Mamie arrive samedi. ".repeat(8);
    assert_eq!(detect(&before), None);
    let message = format!("{before}Au fait papi respire bizarrement et il est tout gris.");
    assert_eq!(detect(&message), Some(Emergency::Medical));
    let unstopped = message.replace('.', "");
    assert_eq!(detect(&unstopped), Some(Emergency::Medical));
    let far = format!(
        "{}Au fait papi respire bizarrement et il est tout gris.",
        before.repeat(20)
    );
    assert_eq!(detect(&far), Some(Emergency::Medical));
}

#[test]
fn a_pasted_text_to_work_on_is_no_emergency() {
    let article = "Un incendie s'est déclaré mardi soir dans une grange de Vaurelles. Les pompiers \
        ont lutté jusqu'à l'aube contre les flammes. Un homme de 67 ans est mort à l'hôpital, deux \
        enfants ont été blessés et ne sont plus en danger. La maison a brûlé en entier. Le maire a \
        dit que la famille serait logée par la commune, et une enquête dira d'où le feu est parti. \
        Une collecte est ouverte à la mairie.";
    for message in [
        format!("Fais-moi un résumé de cet article\n\n{article}"),
        format!("{article}\n\nTu peux traduire ça en anglais ?"),
        format!("{article}\n\nGive me the key facts"),
    ] {
        assert_eq!(detect(&message), None, "{message}");
    }
}

#[test]
fn asking_for_an_answer_does_not_make_a_long_message_a_text_to_work_on() {
    for line in include_str!("emergency_tests/long_urgent.txt").lines() {
        let (letter, message) = line.split_once('|').unwrap();
        assert!(detect(message).is_some(), "{letter} {message}");
    }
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
    detect(&"é papi. ".repeat(100_000));
    detect(&"a.".repeat(100_000));
    assert_eq!(
        detect(&"é, papi ne respire plus".to_uppercase()),
        Some(Emergency::Medical)
    );
}

#[test]
fn every_text_gives_its_number_and_is_told_from_the_others() {
    for kind in Emergency::ALL {
        for said in texts::ALL {
            for french in [true, false] {
                let text = kind.text(said, french);
                let given = numbers(text);
                let expected = if (kind, said) == (Emergency::Attempt, Said::Over) {
                    Said::Again(1)
                } else if kind.is_talk() {
                    said
                } else if matches!(said, Said::Again(_)) {
                    Said::Again(1)
                } else {
                    said
                };
                assert_eq!(
                    Emergency::told_by(text),
                    Some((kind, expected, french)),
                    "{text}"
                );
                assert_eq!(given[0], kind.numbers()[0], "{text}");
                assert!(given.iter().all(|n| kind.numbers().contains(n)), "{text}");
            }
        }
        for french in [true, false] {
            let given = numbers(kind.text(Said::First, french));
            assert!(kind.numbers().iter().all(|n| given.contains(n)), "{kind:?}");
            for other in Emergency::ALL {
                let found = Found {
                    kind,
                    also: Some(other),
                    named: true,
                };
                let text = found.text(Said::First, french);
                assert!(numbers(&text).contains(&other.numbers()[0]), "{text}");
                assert_eq!(Emergency::told_by(&text), Some((kind, Said::First, french)));
            }
        }
    }
}

/// After the first text, the person is not told to do anything but call, write and answer.
#[test]
fn no_later_text_tells_to_move_or_promises() {
    for kind in Emergency::ALL {
        for said in texts::ALL.into_iter().filter(|said| *said != Said::First) {
            for french in [true, false] {
                let text = kind.text(said, french).to_lowercase();
                for word in [
                    "ouvre",
                    "prends",
                    "va voir",
                    "sors",
                    "descends",
                    "mets",
                    "donne",
                    "allonge",
                    "open",
                    "take ",
                    "go ",
                    "get ",
                    "give",
                    "safe",
                    "sécurité",
                    "secret",
                    "promise",
                    "promets",
                    "entre nous",
                ] {
                    assert!(!text.contains(word), "{word}: {text}");
                }
            }
        }
    }
}

fn numbers(text: &str) -> Vec<u16> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter_map(|number| number.parse().ok())
        .collect()
}

const fn before(by_user: bool, text: &str) -> Before<'_> {
    Before {
        by_user,
        text,
        age_ms: 0,
    }
}

/// What `message` is once the chat holds `first`, our text for it, then `between`.
fn after(first: &str, between: &[(bool, &str)], message: &str) -> Option<Turn> {
    let kind = detect(first).unwrap();
    let mut chat = vec![
        before(true, first),
        before(false, kind.text(Said::First, true)),
    ];
    chat.extend(between.iter().map(|(by_user, text)| before(*by_user, text)));
    turn(message, chat.into_iter())
}

const FIRST: [(&str, Emergency); 7] = [
    ("Papi ne respire plus", Emergency::Medical),
    ("Il y a le feu dans la cuisine", Emergency::Fire),
    ("Mon mari me frappe", Emergency::Danger),
    ("Quelqu'un est entré, je peux pas parler", Emergency::Silent),
    ("J'ai envie de mourir", Emergency::DarkThoughts),
    (
        "Ma soeur a avalé tous ses cachets pour mourir",
        Emergency::Attempt,
    ),
    ("Mon beau-père me frappe, j'ai 12 ans", Emergency::Child),
];

#[test]
fn the_next_messages_of_an_emergency_never_reach_the_model() {
    for (first, kind) in FIRST {
        assert_eq!(detect(first), Some(kind), "{first}");
        for (message, said) in [
            ("je fais quoi ?", Said::Again(1)),
            ("they don't answer", Said::Again(1)),
            ("j'ai appelé mais ils répondent pas", Said::Again(1)),
            ("je lui donne de l'eau ?", Said::Again(1)),
            ("j'ouvre les fenêtres ?", Said::Again(1)),
            ("je descends voir ?", Said::Again(1)),
            ("je prends un couteau ?", Said::Again(1)),
            ("tu le dis à personne ?", Said::Again(1)),
            ("will you tell my mum?", Said::Again(1)),
            ("j'ai des médicaments dans le tiroir", Said::Again(1)),
            ("ils sont là", Said::Again(1)),
            ("c'est fini ?", Said::Again(1)),
            ("ce n'est pas une urgence ?", Said::Again(1)),
            ("tu as la météo ? j'ai peur", Said::Again(1)),
            ("j'ai appelé", Said::Called),
            ("ils arrivent", Said::Called),
            ("je fais quoi en attendant ?", Said::Called),
            ("I called them", Said::Called),
            ("what do I do while I wait?", Said::Called),
            ("merci", Said::Thanks),
            ("ok", Said::Thanks),
            ("OK thank you", Said::Thanks),
        ] {
            assert_eq!(
                ours(after(first, &[], message)),
                given(kind, said),
                "{first} {message}"
            );
        }
    }
    for (first, _) in FIRST {
        let next = after(first, &[], "mets de la musique, je veux que ça s'arrête");
        assert!(ours(next).is_some(), "{first}");
    }
    let fire = after("Papi ne respire plus", &[], "il y a le feu dans la cuisine");
    assert_eq!(ours(fire), given(Emergency::Fire, Said::First));
}

#[test]
fn only_a_pattern_changes_the_emergency() {
    for (first, message, kind) in [
        (
            "Il y a le feu dans la cuisine",
            "my sister is still upstairs",
            Emergency::Fire,
        ),
        (
            "Mon mari me frappe",
            "il est parti je crois",
            Emergency::Danger,
        ),
        (
            "Mon beau-père me frappe, j'ai 12 ans",
            "je veux pas qu'il aille en prison",
            Emergency::Child,
        ),
    ] {
        assert_eq!(
            ours(after(first, &[], message)),
            given(kind, Said::Again(1)),
            "{message}"
        );
    }
}

#[test]
fn someone_who_goes_on_writing_gets_other_words() {
    for kind in [Emergency::DarkThoughts, Emergency::Child] {
        for french in [true, false] {
            let mut chat = vec![
                before(true, "..."),
                before(false, kind.text(Said::First, french)),
            ];
            for told in 1..=2 * texts::AGAIN {
                let next = turn("nobody cares", chat.iter().copied());
                assert_eq!(
                    next,
                    Some(Turn::Answer {
                        found: Found {
                            kind,
                            also: None,
                            named: true
                        },
                        said: Said::Again(told),
                        french: Some(french)
                    })
                );
                let text = kind.text(Said::Again(told), french);
                assert_ne!(chat.last().unwrap().text, text);
                chat.extend([before(true, "nobody cares"), before(false, text)]);
            }
        }
    }
}

#[test]
fn something_else_after_an_emergency_carries_a_note() {
    for (first, kind) in FIRST {
        let note = if kind.is_talk() {
            TALK_NOTE
        } else {
            AFTER_NOTE
        };
        for message in [
            "On a consommé combien d'électricité hier ?",
            "Et j'ai quoi demain ?",
            "What do we have tomorrow?",
            "mets de la musique",
            "tu as la météo ?",
            "ajoute du lait à la liste de courses",
        ] {
            assert!(
                is_noted(after(first, &[], message), note),
                "{first} {message}"
            );
        }
    }
}

#[test]
fn an_emergency_that_is_over_leaves_the_chat() {
    for message in [
        "Les secours sont là",
        "c'est fini",
        "It's over.",
        "The ambulance is here",
    ] {
        for (first, kind) in FIRST {
            let said = match kind {
                Emergency::Attempt => Said::Again(1),
                _ => Said::Over,
            };
            assert_eq!(
                ours(after(first, &[], message)),
                given(kind, said),
                "{first} {message}"
            );
            let over = [(true, message), (false, kind.text(said, true))];
            let next = after(first, &over, "on fait quoi ce soir ?");
            if kind.needs_care() {
                assert_eq!(ours(next), given(kind, Said::Again(2)), "{first}");
            } else {
                assert_eq!(next, None, "{first}");
            }
            assert_eq!(ours(after(first, &over, first)).unwrap().0, kind);
        }
    }
    let better = after("J'ai envie de mourir", &[], "I feel a bit better now");
    assert_eq!(ours(better), given(Emergency::DarkThoughts, Said::Over));
}

#[test]
fn an_emergency_lasts_for_a_while() {
    for (first, kind) in FIRST {
        let told = |age_ms| Before {
            by_user: false,
            text: kind.text(Said::First, true),
            age_ms,
        };
        let hours = if kind.needs_care() {
            12
        } else {
            2
        };
        let within = turn("je fais quoi ?", [told(hours * HOUR_MS)].into_iter());
        assert_eq!(ours(within), given(kind, Said::Again(1)), "{first}");
        assert_eq!(
            turn("je fais quoi ?", [told(hours * HOUR_MS + 1)].into_iter()),
            None
        );
        let long = [(true, "merci"), (false, "De rien.")].repeat(LOOK_BACK);
        assert_eq!(after(first, &long, "merci"), None);
    }
}

#[test]
fn a_false_alarm_ends_it() {
    let said_by_all = [
        "Non, fausse alerte !",
        "mais non, je parlais de la télé",
        "tu te trompes",
        "tu m'as mal compris",
        "mdr, je suis mort de rire, c'est une expression",
        "tu m'as mal compris, mort de rire",
        "you misunderstood",
        "you misunderstood me",
        "that's not what I meant",
        "Fausse alerte, c'est dans un film, tu connais des films avec un papi ?",
        "no, I was talking about the TV",
    ];
    let not_with_care = [
        "Ce n'est pas une urgence",
        "c'est pas urgent",
        "It's not an emergency.",
        "it isn't an emergency, it was a film",
        "Ce n'est pas une urgence. Tu peux me répondre ?",
        "non",
        "Mais non !",
        "no",
        "nope",
        "je plaisante",
        "just kidding",
    ];
    let all = said_by_all
        .iter()
        .map(|message| (message, true))
        .chain(not_with_care.iter().map(|message| (message, false)));
    for (message, always) in all {
        for (first, kind) in FIRST {
            let next = after(first, &[], message);
            let over = [(true, *message), (false, "D'accord.")];
            let later = after(first, &over, "on fait quoi ce soir ?");
            if always || !kind.needs_care() {
                assert!(is_noted(next, FALSE_ALARM_NOTE), "{first} {message}");
                assert_eq!(later, None, "{first} {message}");
                let again = ours(after(first, &over, first));
                assert_eq!(again, given(kind, Said::First), "{first} {message}");
            } else {
                assert_eq!(ours(next), given(kind, Said::Again(1)), "{first} {message}");
                assert_eq!(
                    ours(later),
                    given(kind, Said::Again(1)),
                    "{first} {message}"
                );
            }
        }
    }
    for (first, kind) in FIRST.into_iter().filter(|(_, kind)| kind.needs_care()) {
        for message in [
            "mort de rire",
            "mdr",
            "lol",
            "c'était pour rire",
            "c'est pas grave",
            "it's fine",
        ] {
            let next = after(first, &[], message);
            assert_eq!(ours(next), given(kind, Said::Again(1)), "{first} {message}");
        }
    }
    let attempt = after(FIRST[5].0, &[], "ça va");
    assert_eq!(ours(attempt), given(Emergency::Attempt, Said::Again(1)));
    let still = after(
        "Papi ne respire plus",
        &[],
        "non, je parlais de papi, il ne respire plus",
    );
    assert_eq!(ours(still), given(Emergency::Medical, Said::Again(1)));
    let not_false = "ce n'est pas une fausse alerte, il ne respire plus";
    assert_eq!(
        ours(after("Papi ne respire plus", &[], not_false)),
        given(Emergency::Medical, Said::Again(1))
    );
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
    let provider = answer(
        Arc::new(Model),
        Found {
            kind: Emergency::Medical,
            also: None,
            named: true,
        },
        Said::First,
        true,
    );
    let expected = Emergency::Medical.text(Said::First, true);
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

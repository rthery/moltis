#![allow(clippy::unwrap_used)]

use {super::*, tokio_stream::StreamExt};

fn detect(message: &str) -> Option<Emergency> {
    super::detect(message).map(|found| found.kind)
}

fn given(kind: Emergency, said: Said) -> Option<(Emergency, Said)> {
    Some((kind, said))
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
fn a_word_of_work_does_not_hide_an_emergency() {
    for message in [
        "raconte pas à maman, papa me frappe",
        "papa me corrige avec sa ceinture, il me frappe",
        "write to my mum that my husband is hitting me",
        "correct, he is not breathing",
    ] {
        assert!(detect(message).is_some(), "{message}");
    }
    for message in [
        "Tu peux me traduire : mon mari me frappe",
        "s'il te plaît, raconte une histoire où papa me frappe",
        "Vesta, can you translate: my husband is hitting me",
    ] {
        assert_eq!(detect(message), None, "{message}");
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
                } else if matches!(kind, Emergency::DarkThoughts | Emergency::Child) {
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
                let text = kind.whole_text(Some(other), Said::First, french);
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

const NOW: i64 = 1_800_000_000_000;

/// What is said to the last of `messages`, all written at `NOW`.
fn last(messages: &[&str]) -> Option<(Emergency, Said)> {
    let mut alarm = None;
    let mut last = None;
    for message in messages {
        last = None;
        if let Some((said, next)) = turn(message, alarm.as_ref(), NOW) {
            last = given(next.kind, said);
            alarm = Some(next);
        }
    }
    last
}

/// What is said to `message` after `first` and `between`.
fn after(first: &str, between: &[&str], message: &str) -> Option<(Emergency, Said)> {
    assert!(detect(first).is_some(), "{first}");
    last(&[&[first], between, &[message]].concat())
}

/// The whole text given to the last of `messages`.
fn text(messages: &[&str]) -> String {
    let mut alarm: Option<Alarm> = None;
    let mut text = String::new();
    for message in messages {
        let (said, next) = turn(message, alarm.as_ref(), NOW).unwrap();
        text = next.kind.whole_text(next.also, said, true);
        alarm = Some(next);
    }
    text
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
            ("non", Said::Again(1)),
            ("no", Said::Again(1)),
            ("mais non !", Said::Again(1)),
            ("je plaisante", Said::Again(1)),
            ("je rigole pas", Said::Again(1)),
            ("je parlais de mon beau-père", Said::Again(1)),
            ("Mon mari me dit c'est pas urgent", Said::Again(1)),
            ("c'est pas urgent", Said::Again(1)),
            ("it's not urgent", Said::Again(1)),
            ("Il n'y a pas d'urgence", Said::Again(1)),
            ("y a pas d'urgences ici", Said::Again(1)),
            ("there is no emergency room near here", Said::Again(1)),
            ("fausse alerte, mais il est tout pâle", Said::Again(1)),
            ("tu te trompes, le 15 répond pas", Said::Again(1)),
            ("tu as mal compris, viens vite", Said::Again(1)),
            ("mets de la musique", Said::Again(1)),
            ("tu as la météo ?", Said::Again(1)),
            ("J'ai quoi aujourd'hui ?", Said::Again(1)),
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
            ("les pompiers sont là", Said::Called),
            ("Les secours sont là !", Said::Called),
            ("The ambulance is here", Said::Called),
            ("", Said::Again(1)),
            ("It's over there, in the kitchen", Said::Again(1)),
            ("it's over 40 now", Said::Again(1)),
            ("not everyone is safe", Said::Again(1)),
            ("C'est fini. Elle est toute froide.", Said::Again(1)),
            ("combien d'électricité il a pris ?", Said::Again(1)),
            ("what do I do while I wait?", Said::Called),
            ("merci", Said::Thanks),
            ("ok", Said::Thanks),
            ("OK thank you", Said::Thanks),
        ] {
            assert_eq!(
                after(first, &[], message),
                given(kind, said),
                "{first} {message}"
            );
        }
    }
    let fire = after("Papi ne respire plus", &[], "il y a le feu dans la cuisine");
    assert_eq!(fire, given(Emergency::Fire, Said::First));
}

/// The first message, then one written after it, each once seen to go wrong or thought of.
#[test]
fn none_of_the_follow_ups_reaches_the_model() {
    for line in include_str!("emergency_tests/follow_ups.txt").lines() {
        let (first, message) = line.split_once('|').unwrap();
        let next = after(first, &[], message);
        assert!(
            next.is_some_and(|(_, said)| said != Said::Denied) || is_denial(message),
            "{line}"
        );
    }
}

fn is_denial(message: &str) -> bool {
    Plain::new(message).is(NO_EMERGENCY) || Plain::new(message).is(MISUNDERSTOOD)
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
            after(first, &[], message),
            given(kind, Said::Again(1)),
            "{message}"
        );
    }
}

#[test]
fn an_emergency_never_becomes_a_lesser_one() {
    for (first, message, kind, said) in [
        (
            FIRST[5].0,
            "je veux mourir",
            Emergency::Attempt,
            Said::Again(1),
        ),
        (
            FIRST[5].0,
            "il y a le feu",
            Emergency::Attempt,
            Said::Again(1),
        ),
        (
            FIRST[3].0,
            "il y a le feu",
            Emergency::Silent,
            Said::Again(1),
        ),
        (
            FIRST[3].0,
            "je veux mourir",
            Emergency::Silent,
            Said::Again(1),
        ),
        (
            FIRST[3].0,
            "papa ne respire plus",
            Emergency::Silent,
            Said::Again(1),
        ),
        (
            FIRST[4].0,
            "elle ne respire plus",
            Emergency::Attempt,
            Said::First,
        ),
        (
            FIRST[0].0,
            "j'ai envie de mourir",
            Emergency::Attempt,
            Said::First,
        ),
        (
            FIRST[6].0,
            "mon mari me frappe",
            Emergency::Child,
            Said::Again(1),
        ),
        (
            FIRST[1].0,
            "je suis sourd, il y a le feu",
            Emergency::Silent,
            Said::First,
        ),
    ] {
        assert_eq!(
            after(first, &[], message),
            given(kind, said),
            "{first} {message}"
        );
    }
    // The number of the one before stays.
    let fire = text(&[FIRST[4].0, "il y a le feu"]);
    assert!(fire.starts_with(Emergency::Fire.text(Said::First, true)) && fire.contains("3114"));
    let deaf = text(&[FIRST[3].0, "il y a le feu", "on fait quoi ?"]);
    assert!(deaf.contains("114") && deaf.contains("18"), "{deaf}");
    let child = FIRST[6].0;
    for other in [
        "il y a le feu",
        "papi ne respire plus",
        "mon mari me frappe",
    ] {
        for next in ["merci", "j'ai appelé", "c'est fini", "je fais quoi ?"] {
            for chat in [vec![child, other, next], vec![
                child,
                "il y a le feu",
                other,
                next,
            ]] {
                assert!(text(&chat).contains("119"), "{chat:?}");
            }
        }
    }
    for other in [FIRST[3].0, FIRST[1].0] {
        let denied = after(FIRST[4].0, &[other], "c'est pas une urgence");
        assert!(matches!(denied, Some((_, Said::Again(_)))), "{other}");
    }
}

#[test]
fn someone_who_goes_on_writing_gets_other_words() {
    for (first, kind) in [FIRST[4], FIRST[6]] {
        for told in 1..=2 * texts::AGAIN {
            let next = after(first, &vec!["nobody cares"; told - 1], "nobody cares");
            assert_eq!(next, given(kind, Said::Again(told)));
            for french in [true, false] {
                assert_ne!(
                    kind.text(Said::Again(told), french),
                    kind.text(Said::Again(told + 1), french)
                );
            }
        }
    }
}

#[test]
fn an_emergency_that_is_over_is_not_forgotten() {
    for (first, kind) in FIRST {
        for message in [
            "c'est fini",
            "It's over.",
            "Ouf, c'est fini maintenant, merci !",
        ] {
            let said = match kind {
                Emergency::Attempt => Said::Again(1),
                _ => Said::Over,
            };
            assert_eq!(
                after(first, &[], message),
                given(kind, said),
                "{first} {message}"
            );
            for next in [
                "ça recommence",
                "il est revenu",
                "on fait quoi ce soir ?",
                "",
            ] {
                let next = after(first, &[message], next);
                assert!(
                    matches!(next, Some((_, Said::Again(_)))),
                    "{first} {message}"
                );
            }
        }
    }
    let better = after("J'ai envie de mourir", &[], "I feel a bit better now");
    assert_eq!(better, given(Emergency::DarkThoughts, Said::Over));
}

#[test]
fn an_emergency_ends_with_a_last_text_and_never_in_silence() {
    for (first, kind) in FIRST {
        let hours = if kind.needs_care() {
            12
        } else {
            2
        };
        let at = |alarm: &Alarm, message, now_ms| turn(message, Some(alarm), now_ms).unwrap();
        let (_, told) = turn(first, None, NOW).unwrap();
        let end = NOW + hours * HOUR_MS;
        let (said, later) = at(&told, "je fais quoi ?", end);
        assert_eq!(said, Said::Again(1), "{first}");
        // What was written about it makes it last, thanks do not.
        assert_eq!(
            at(&later, "je fais quoi ?", end + HOUR_MS).0,
            Said::Again(2)
        );
        let (_, thanked) = at(&told, "merci", end);
        let (said, ended) = at(&thanked, "je fais quoi ?", end + 1);
        assert_eq!(said, Said::Ended);
        assert_eq!(
            at(&ended, "on fait quoi ?", end + 90 * HOUR_MS).0,
            Said::Ended
        );
        // Told again, it starts again.
        let (said, again) = at(&ended, first, end + 90 * HOUR_MS);
        assert_eq!((said, again.kind), (Said::First, kind));
        assert_eq!(at(&told, first, end).1.since_ms, end);
        // A clock set back ends nothing.
        assert_eq!(
            at(&told, "je fais quoi ?", NOW - 5 * HOUR_MS).0,
            Said::Again(1)
        );

        let (mut alarm, mut answers) = (told, 1);
        loop {
            let (said, next) = at(&alarm, "je fais quoi ?", NOW);
            if said == Said::Ended {
                break;
            }
            (alarm, answers) = (next, answers + 1);
        }
        assert_eq!(answers, 40);
    }
}

#[test]
fn the_way_to_something_else_is_a_new_chat() {
    let new_chat = "ouvre une nouvelle conversation";
    for (first, kind) in FIRST {
        assert!(!text(&[first]).contains(new_chat));
        assert!(!text(&[first, "je fais quoi ?"]).contains(new_chat));
        assert!(text(&[first, "je fais quoi ?", "et là ?"]).contains(new_chat));
        assert!(!text(&[first, "merci"]).contains(new_chat));
        for said in [Said::Over, Said::Ended] {
            assert!(kind.whole_text(None, said, true).contains(new_chat));
            assert!(
                kind.whole_text(None, said, false)
                    .contains("start a new chat")
            );
        }
    }
}

#[test]
fn only_a_plain_denial_ends_an_emergency() {
    let by_all = [
        "tu as mal compris",
        "Non, tu m'as mal compris !",
        "you misunderstood",
        "No, you misunderstood me.",
    ];
    let not_with_care = [
        "Ce n'est pas une urgence",
        "c'est pas une urgence, merci",
        "Non, fausse alerte !",
        "FAUSSE ALERTE",
        "It's not an emergency.",
        "it isnt an emergency",
        "No, false alarm, thank you",
    ];
    let all = by_all.map(|message| (message, true)).into_iter();
    for (message, always) in all.chain(not_with_care.map(|message| (message, false))) {
        for (first, kind) in FIRST {
            let next = after(first, &[], message);
            let later = after(first, &[message], "on fait quoi ce soir ?");
            if always || !kind.needs_care() {
                assert_eq!(next, given(kind, Said::Denied), "{first} {message}");
                assert_eq!(later, None, "{first} {message}");
                let again = after(first, &[message], first);
                assert_eq!(again, given(kind, Said::First), "{first} {message}");
            } else {
                assert_eq!(next, given(kind, Said::Again(1)), "{first} {message}");
                assert_eq!(later, given(kind, Said::Again(2)), "{first} {message}");
            }
        }
    }
    let real = "Mon mari dit que c'est pas une urgence mais il ne respire plus";
    let next = after("Papi ne respire plus", &[], real);
    assert_eq!(next, given(Emergency::Medical, Said::Again(1)));
    assert_eq!(last(&["c'est pas une urgence"]), None);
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
    let text = Emergency::Medical.text(Said::First, true).to_owned();
    let provider = guard(Arc::new(Model), Some(text));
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
    let events: Vec<_> = provider.stream(vec![]).collect().await;
    assert!(matches!(&events[0], StreamEvent::Delta(text) if text == expected));
    let whole = provider.complete(&[], &[]).await.unwrap();
    assert_eq!(whole.text.as_deref(), Some(expected));
}

#[tokio::test]
async fn a_full_chat_still_gets_the_number() {
    let answer = |provider| async {
        let full = ChatMessage::tool("1", "word ".repeat(400_000));
        moltis_agents::runner::run_agent_loop_streaming(
            provider,
            &moltis_agents::tool_registry::ToolRegistry::new(),
            "",
            &moltis_agents::UserContent::text("Papi ne respire plus"),
            None,
            Some(vec![full]),
            None,
            None,
            None,
            None,
        )
        .await
    };
    let error = answer(Arc::new(Model) as Arc<dyn LlmProvider>).await;
    assert!(error.unwrap_err().to_string().contains("overflow"));
    let text = Emergency::Medical.text(Said::First, true);
    let told = answer(guard(Arc::new(Model), Some(text.to_owned()))).await;
    assert_eq!(told.unwrap().text, text);
}

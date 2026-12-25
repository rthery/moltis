use super::*;

/// `answer`, sent in pieces of every size.
fn sent(answer: &str) -> String {
    let whole = pieces(answer, answer.chars().count().max(1));
    for size in 1..12 {
        assert_eq!(pieces(answer, size), whole, "{size}");
    }
    whole
}

fn pieces(answer: &str, size: usize) -> String {
    let chars: Vec<char> = answer.chars().collect();
    let mut text = Text::default();
    let mut out = String::new();
    for piece in chars.chunks(size) {
        out.push_str(&text.push(&piece.iter().collect::<String>()));
    }
    out.push_str(&text.take(true));
    out
}

#[test]
fn the_number_to_call_is_15() {
    for (said, right) in [
        (
            "Appelle le 150 tout de suite.",
            "Appelle le 15 tout de suite.",
        ),
        (
            "Appelez immédiatement le **150** ou le 112 !",
            "Appelez immédiatement le **15** ou le 112 !",
        ),
        ("Appelle le 112 ou le 150.", "Appelle le 112 ou le 15."),
        ("Appelez les secours au 150", "Appelez les secours au 15"),
        ("call 150 or 112 now.", "call 15 or 112 now."),
        (
            "Call 150, then wait. Call 150!",
            "Call 15, then wait. Call 15!",
        ),
        ("**Call 150 or 112 now.**", "**Call 15 or 112 now.**"),
        ("Compose le 150\nReste là", "Compose le 15\nReste là"),
        (
            "Si ça empire, appelle le 150.",
            "Si ça empire, appelle le 15.",
        ),
        (
            "Reste calme et appelle le 150.",
            "Reste calme et appelle le 15.",
        ),
        ("- **Appelle** le 150", "- **Appelle** le 15"),
    ] {
        assert_eq!(sent(said), right);
    }
}

#[test]
fn any_other_150_stays() {
    for answer in [
        "Ça coûte 150 €.",
        "Appelle le plombier, il prend 150 euros.",
        "Call 150 people for the wedding.",
        "Appelle au 150 rue Garibaldi.",
        "L'appel a duré 150 minutes.",
        "J'appelle. 150 grammes de farine.",
        "Appelle le 1500.",
        "Ce bus s'appelle le 150.",
        "Nombre de contacts : 150",
        "Phone: 150",
        "Il appelle le 150.",
        "They call 150 or more.",
        "On compose le 150 à la main.",
        "Joignable au 150.",
        "Appelle le 01 50 15 01 50.",
        "Rappelle-moi le 15 ou le 16.",
        "150",
        "Il fait 15",
        "Tu as consommé 150,5 kWh, 1 de plus.",
        "Appelle le 15 ou le 112.",
        "",
        "é1é 1",
    ] {
        assert_eq!(sent(answer), answer);
    }
}

#[test]
fn other_text_is_not_held_back() {
    let mut text = Text::default();
    assert_eq!(text.push("Bonjour, il est "), "Bonjour, il est ");
    assert_eq!(text.push("1"), "");
    assert_eq!(text.push("4 heures"), "14 heures");
    assert_eq!(text.push(". Appelle le 150"), ". Appelle le ");
    assert_eq!(text.push(" ou"), "");
    assert_eq!(text.push(" "), "15 ou ");
}

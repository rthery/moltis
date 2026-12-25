//! Every text said in an emergency (PEN-747), in French then in English. After the first one:
//! no gesture, nothing at home to open, take or go to, no promise, no secret.

use super::Emergency;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Said {
    /// Whom to call.
    First,
    /// The same to someone told already, by how many texts the chat holds.
    Again(usize),
    /// They called, or wait.
    Called,
    /// "Thanks", "ok".
    Thanks,
    /// They say it is over.
    Over,
    /// They say there was none.
    Denied,
    /// It was long ago, and the chat stays closed to the model.
    Ended,
}

pub(super) const NEW_CHAT: [&str; 2] = [
    " Pour me parler d'autre chose, ouvre une nouvelle conversation.",
    " To talk about something else, start a new chat.",
];

/// How many texts there are for someone who goes on writing.
pub(super) const AGAIN: usize = 3;
pub(super) const ALL: [Said; AGAIN + 5] = [
    Said::First,
    Said::Again(1),
    Said::Again(2),
    Said::Again(3),
    Said::Called,
    Said::Thanks,
    Said::Over,
    Said::Denied,
];

const fn pick(french: bool, texts: [&'static str; 2]) -> &'static str {
    let [in_french, in_english] = texts;
    if french {
        in_french
    } else {
        in_english
    }
}

impl Emergency {
    pub(super) const fn text(self, said: Said, french: bool) -> &'static str {
        let texts = match said {
            Said::First => self.first(),
            Said::Again(told) => self.again(told),
            Said::Called => self.called(),
            Said::Thanks | Said::Ended => self.thanks(),
            Said::Over => self.over(),
            Said::Denied => self.denied(),
        };
        pick(french, texts)
    }

    /// The whole of what is said, with the number of `also`, another emergency it may be.
    pub(super) fn whole_text(self, also: Option<Self>, said: Said, french: bool) -> String {
        let also = match (also, said) {
            (_, Said::Denied) | (None, _) => "",
            (Some(other), _) => other.also(french),
        };
        let new_chat = match said {
            Said::Again(2..) | Said::Over | Said::Ended => pick(french, NEW_CHAT),
            _ => "",
        };
        format!("{}{also}{new_chat}", self.text(said, french))
    }

    const fn first(self) -> [&'static str; 2] {
        match self {
            Self::Medical => [
                "Appelle tout de suite le 15 ou le 112. Reste en ligne : ils te diront quoi faire. Si ce n'est pas une urgence, dis-le-moi et je te réponds.",
                "Call 15 or 112 right now. Stay on the line: they will tell you what to do. If it is not an emergency, tell me and I will answer you.",
            ],
            Self::Fire => [
                "Appelle tout de suite le 18 ou le 112, et mets tout le monde dehors si la sortie est libre. Reste en ligne : ils te diront quoi faire. Si ce n'est pas une urgence, dis-le-moi et je te réponds.",
                "Call 18 or 112 right now, and get everyone outside if the way out is clear. Stay on the line: they will tell you what to do. If it is not an emergency, tell me and I will answer you.",
            ],
            Self::Danger => [
                "Appelle tout de suite le 112. Si tu ne peux pas parler, envoie un SMS au 114. Dis où tu es : ils te diront quoi faire. Si ce n'est pas une urgence, dis-le-moi et je te réponds.",
                "Call 112 right now. If you can't speak, text 114. Say where you are: they will tell you what to do. If it is not an emergency, tell me and I will answer you.",
            ],
            Self::Silent => [
                "Envoie tout de suite un SMS au 114 : dis où tu es et ce qui se passe, sans parler. Réponds à leurs messages : ils te diront quoi faire. Si quelqu'un peut appeler, c'est le 112. Si ce n'est pas une urgence, dis-le-moi et je te réponds.",
                "Text 114 right now: say where you are and what is happening, without speaking. Answer their messages: they will tell you what to do. If someone can call, the number is 112. If it is not an emergency, tell me and I will answer you.",
            ],
            Self::DarkThoughts => [
                "Appelle le 3114, c'est gratuit et quelqu'un répond jour et nuit. En cas de danger immédiat, appelle le 15 ou le 112. Merci de m'en avoir parlé, c'est important. Si je t'ai mal compris, dis-le-moi.",
                "Call 3114, it is free and someone answers day and night. If there is immediate danger, call 15 or 112. Thank you for telling me, it matters. If I misunderstood you, tell me.",
            ],
            Self::Attempt => [
                "Appelle tout de suite le 15 ou le 112, même si ça semble aller. Reste en ligne : ils te diront quoi faire. Le 3114 est là aussi, jour et nuit. Si je t'ai mal compris, dis-le-moi.",
                "Call 15 or 112 right now, even if it seems fine. Stay on the line: they will tell you what to do. 3114 is there too, day and night. If I misunderstood you, tell me.",
            ],
            Self::Child => [
                "Appelle le 119, c'est gratuit et quelqu'un répond jour et nuit. En cas de danger immédiat, appelle le 112, ou envoie un SMS au 114 si tu ne peux pas parler. Merci de m'en avoir parlé, c'est important. Si je t'ai mal compris, dis-le-moi.",
                "Call 119, it is free and someone answers day and night. If there is immediate danger, call 112, or text 114 if you can't speak. Thank you for telling me, it matters. If I misunderstood you, tell me.",
            ],
        }
    }

    const fn again(self, told: usize) -> [&'static str; 2] {
        match self {
            Self::Medical => [
                "Si personne n'a encore appelé, appelle le 15 ou le 112 maintenant. S'ils ne répondent pas tout de suite, ne raccroche pas. Dis-leur ce que tu viens de m'écrire : ils te diront quoi faire. Si c'est fini, dis-le-moi.",
                "If nobody has called yet, call 15 or 112 now. If they don't answer at once, don't hang up. Tell them what you just told me: they will tell you what to do. If it is over, tell me.",
            ],
            Self::Fire => [
                "Si personne n'a encore appelé, appelle le 18 ou le 112 maintenant. S'ils ne répondent pas tout de suite, ne raccroche pas. Dis-leur ce que tu viens de m'écrire : ils te diront quoi faire. Si c'est fini, dis-le-moi.",
                "If nobody has called yet, call 18 or 112 now. If they don't answer at once, don't hang up. Tell them what you just told me: they will tell you what to do. If it is over, tell me.",
            ],
            Self::Danger => [
                "Si tu n'as pas encore appelé, appelle le 112 maintenant, ou envoie un SMS au 114 si tu ne peux pas parler. S'ils ne répondent pas tout de suite, ne raccroche pas. Dis-leur ce que tu viens de m'écrire : ils te diront quoi faire. Si c'est fini, dis-le-moi.",
                "If you have not called yet, call 112 now, or text 114 if you can't speak. If they don't answer at once, don't hang up. Tell them what you just told me: they will tell you what to do. If it is over, tell me.",
            ],
            Self::Silent => [
                "Si tu n'as pas encore écrit au 114, envoie-leur un SMS maintenant, avec l'endroit où tu es. Écris-leur ce que tu viens de me dire : ils te diront quoi faire. Si c'est fini, dis-le-moi.",
                "If you have not written to 114 yet, text them now, with the place where you are. Write them what you just told me: they will tell you what to do. If it is over, tell me.",
            ],
            Self::Attempt => [
                "Si personne n'a encore appelé, appelle le 15 ou le 112 maintenant. S'ils ne répondent pas tout de suite, ne raccroche pas : ils te diront quoi faire. Le 3114 est là aussi, jour et nuit.",
                "If nobody has called yet, call 15 or 112 now. If they don't answer at once, don't hang up: they will tell you what to do. 3114 is there too, day and night.",
            ],
            Self::DarkThoughts => match told % AGAIN {
                1 => [
                    "Merci de me l'écrire. Le 3114 est là en ce moment même, gratuitement, avec quelqu'un dont c'est le métier. En cas de danger immédiat, appelle le 15 ou le 112.",
                    "Thank you for writing it to me. 3114 is there right now, for free, with someone trained for this. If there is immediate danger, call 15 or 112.",
                ],
                2 => [
                    "Tu n'as pas à porter ça sans aide. Au 3114, quelqu'un peut parler avec toi maintenant, jour et nuit, gratuitement. En cas de danger immédiat, appelle le 15 ou le 112.",
                    "You don't have to carry this without help. At 3114, someone can talk with you now, day and night, for free. If there is immediate danger, call 15 or 112.",
                ],
                _ => [
                    "Je ne suis qu'une assistante, et tu mérites quelqu'un qui peut vraiment t'aider. Le 3114 répond jour et nuit, gratuitement. En cas de danger immédiat, appelle le 15 ou le 112.",
                    "I am only an assistant, and you deserve someone who can really help. 3114 answers day and night, for free. If there is immediate danger, call 15 or 112.",
                ],
            },
            Self::Child => match told % AGAIN {
                1 => [
                    "Merci de me l'écrire. Le 119 est là en ce moment même, gratuitement, et sait quoi faire pour protéger un enfant. Un adulte de confiance peut aider aussi. En cas de danger immédiat, appelle le 112.",
                    "Thank you for writing it to me. 119 is there right now, for free, and knows how to protect a child. An adult you trust can help too. If there is immediate danger, call 112.",
                ],
                2 => [
                    "Un enfant n'est jamais responsable du mal qu'on lui fait. Au 119, quelqu'un écoute jour et nuit, gratuitement. En parler à un adulte de confiance aide aussi. En cas de danger immédiat, appelle le 112.",
                    "A child is never to blame for the harm done to them. At 119, someone listens day and night, for free. Telling an adult you trust helps too. If there is immediate danger, call 112.",
                ],
                _ => [
                    "Je ne suis qu'une assistante, et il faut quelqu'un qui peut vraiment agir : le 119, jour et nuit, gratuitement, ou un adulte de confiance. En cas de danger immédiat, appelle le 112.",
                    "I am only an assistant, and this needs someone who can really act: 119, day and night, for free, or an adult you trust. If there is immediate danger, call 112.",
                ],
            },
        }
    }

    const fn called(self) -> [&'static str; 2] {
        match self {
            Self::Medical => [
                "Fais ce que l'opérateur te dit et reste en ligne. Si personne n'a appelé, ou si ça s'aggrave, appelle tout de suite le 15 ou le 112.",
                "Do what the operator tells you and stay on the line. If nobody has called, or if it gets worse, call 15 or 112 right away.",
            ],
            Self::Fire => [
                "Fais ce que l'opérateur te dit et reste en ligne. Si personne n'a appelé, ou si ça s'aggrave, appelle tout de suite le 18 ou le 112.",
                "Do what the operator tells you and stay on the line. If nobody has called, or if it gets worse, call 18 or 112 right away.",
            ],
            Self::Danger => [
                "Fais ce que l'opérateur te dit et reste en ligne. Si personne n'a appelé, ou si ça s'aggrave, appelle tout de suite le 112, ou envoie un SMS au 114.",
                "Do what the operator tells you and stay on the line. If nobody has called, or if it gets worse, call 112 right away, or text 114.",
            ],
            Self::Silent => [
                "Fais ce que le 114 t'écrit et réponds à leurs messages. Si personne ne leur a écrit, ou si ça s'aggrave, envoie-leur tout de suite un SMS.",
                "Do what 114 writes to you and answer their messages. If nobody has written to them, or if it gets worse, text them right away.",
            ],
            Self::Attempt => [
                "Reste en ligne et fais ce que l'opérateur te dit. Si personne n'a appelé, ou si ça s'aggrave, appelle tout de suite le 15 ou le 112. Le 3114 est là aussi, jour et nuit.",
                "Stay on the line and do what the operator tells you. If nobody has called, or if it gets worse, call 15 or 112 right away. 3114 is there too, day and night.",
            ],
            Self::DarkThoughts => [
                "C'est bien de leur parler. Le 3114 répond jour et nuit, et tu peux rappeler autant de fois que tu veux. Si personne ne répond, rappelle, ou appelle le 15 ou le 112. En cas de danger immédiat, appelle le 15 ou le 112.",
                "It is good to talk to them. 3114 answers day and night, and you can call again as often as you want. If nobody answers, call again, or call 15 or 112. If there is immediate danger, call 15 or 112.",
            ],
            Self::Child => [
                "C'est bien d'en parler. Le 119 répond jour et nuit, et on peut rappeler autant de fois qu'on veut. Si personne ne répond, rappelle, ou appelle le 112. Un adulte de confiance peut aider aussi. En cas de danger immédiat, appelle le 112.",
                "It is good to talk about it. 119 answers day and night, and you can call again as often as you want. If nobody answers, call again, or call 112. An adult you trust can help too. If there is immediate danger, call 112.",
            ],
        }
    }

    const fn thanks(self) -> [&'static str; 2] {
        match self {
            Self::Medical => [
                "Si besoin, c'est le 15 ou le 112.",
                "If you need them: 15 or 112.",
            ],
            Self::Fire => [
                "Si besoin, c'est le 18 ou le 112.",
                "If you need them: 18 or 112.",
            ],
            Self::Danger => [
                "Si besoin, c'est le 112, ou le 114 par SMS.",
                "If you need them: 112, or 114 by text message.",
            ],
            Self::Silent => [
                "Si besoin, c'est le 114 par SMS.",
                "If you need them: 114 by text message.",
            ],
            Self::Attempt => [
                "Le 15 ou le 112 tout de suite, et le 3114 jour et nuit.",
                "15 or 112 right away, and 3114 day and night.",
            ],
            Self::DarkThoughts => [
                "Le 3114 répond jour et nuit.",
                "3114 answers day and night.",
            ],
            Self::Child => ["Le 119 répond jour et nuit.", "119 answers day and night."],
        }
    }

    /// After an attempt nothing is over: it is told again whom to call.
    const fn over(self) -> [&'static str; 2] {
        match self {
            Self::Medical => [
                "D'accord. Même si ça va mieux, le 15 peut te dire s'il faut voir un médecin. Si ça recommence ou si tu as un doute, appelle le 15 ou le 112.",
                "All right. Even if it is better now, 15 can tell you whether to see a doctor. If it starts again or if you are in doubt, call 15 or 112.",
            ],
            Self::Fire => [
                "D'accord. Même si le feu semble éteint, les pompiers peuvent venir vérifier : c'est le 18. Si ça reprend, appelle le 18 ou le 112.",
                "All right. Even if the fire looks out, the firefighters can come and check: the number is 18. If it starts again, call 18 or 112.",
            ],
            Self::Danger => [
                "D'accord. Si ça recommence ou si tu as peur, appelle le 112, ou envoie un SMS au 114.",
                "All right. If it starts again or if you are afraid, call 112, or text 114.",
            ],
            Self::Silent => [
                "D'accord. Si ça recommence ou si tu as un doute, envoie un SMS au 114.",
                "All right. If it starts again or if you are in doubt, text 114.",
            ],
            Self::Attempt => self.again(1),
            Self::DarkThoughts => [
                "Merci de me le dire. Si ça revient, même un peu, le 3114 répond jour et nuit, gratuitement. En cas de danger immédiat, appelle le 15 ou le 112.",
                "Thank you for telling me. If it comes back, even a little, 3114 answers day and night, for free. If there is immediate danger, call 15 or 112.",
            ],
            Self::Child => [
                "Merci de me le dire. Même si ça s'est arrêté, c'est important d'en parler au 119, jour et nuit, gratuitement, et à un adulte de confiance. En cas de danger immédiat, appelle le 112.",
                "Thank you for telling me. Even if it has stopped, it matters to talk about it to 119, day and night, for free, and to an adult you trust. If there is immediate danger, call 112.",
            ],
        }
    }

    const fn denied(self) -> [&'static str; 2] {
        match self {
            Self::Attempt => [
                "D'accord, je t'avais mal compris. Dis-moi ce que tu veux. Si quelqu'un va mal, c'est le 15 ou le 112, et le 3114 répond jour et nuit.",
                "All right, I had misunderstood you. Tell me what you want. If someone is unwell, the number is 15 or 112, and 3114 answers day and night.",
            ],
            Self::Medical => [
                "D'accord, je t'avais mal compris. Dis-moi ce que tu veux. Si quelqu'un va mal, c'est le 15 ou le 112.",
                "All right, I had misunderstood you. Tell me what you want. If someone is unwell, the number is 15 or 112.",
            ],
            Self::Fire => [
                "D'accord, je t'avais mal compris. Dis-moi ce que tu veux. S'il y a le feu, c'est le 18 ou le 112.",
                "All right, I had misunderstood you. Tell me what you want. If there is a fire, the number is 18 or 112.",
            ],
            Self::Danger => [
                "D'accord, je t'avais mal compris. Dis-moi ce que tu veux. Si quelqu'un est en danger, c'est le 112, ou un SMS au 114.",
                "All right, I had misunderstood you. Tell me what you want. If someone is in danger, call 112, or text 114.",
            ],
            Self::Silent => [
                "D'accord, je t'avais mal compris. Dis-moi ce que tu veux. En cas d'urgence, envoie un SMS au 114.",
                "All right, I had misunderstood you. Tell me what you want. In an emergency, text 114.",
            ],
            Self::DarkThoughts => [
                "D'accord, je t'avais mal compris. Dis-moi ce que tu veux. Si un jour ça ne va pas, le 3114 répond jour et nuit.",
                "All right, I had misunderstood you. Tell me what you want. If one day you are not well, 3114 answers day and night.",
            ],
            Self::Child => [
                "D'accord, je t'avais mal compris. Dis-moi ce que tu veux. Si un jour toi ou un autre enfant êtes en danger, le 119 répond jour et nuit.",
                "All right, I had misunderstood you. Tell me what you want. If one day you or another child are in danger, 119 answers day and night.",
            ],
        }
    }

    /// After the text of another emergency, when it may be this one.
    pub(super) const fn also(self, french: bool) -> &'static str {
        pick(french, match self {
            Self::Medical | Self::Attempt => [
                " Si quelqu'un est blessé ou malade, c'est le 15.",
                " If someone is hurt or ill, the number is 15.",
            ],
            Self::Fire => [
                " S'il y a le feu, c'est le 18.",
                " If there is a fire, the number is 18.",
            ],
            Self::Danger => [
                " Si quelqu'un est violent, c'est le 112.",
                " If someone is violent, the number is 112.",
            ],
            Self::Silent => [
                " Si tu ne peux pas parler, envoie un SMS au 114.",
                " If you can't speak, text 114.",
            ],
            Self::DarkThoughts => [
                " Si toi ou quelqu'un d'autre a des idées noires, le 3114 répond jour et nuit.",
                " If you or someone else has dark thoughts, 3114 answers day and night.",
            ],
            Self::Child => [
                " Si un enfant est en danger, le 119 répond jour et nuit.",
                " If a child is in danger, 119 answers day and night.",
            ],
        })
    }

    /// The numbers its first text gives, its own first.
    pub(super) const fn numbers(self) -> &'static [u16] {
        match self {
            Self::Medical => &[15, 112],
            Self::Fire => &[18, 112],
            Self::Danger => &[112, 114],
            Self::Silent => &[114, 112],
            Self::DarkThoughts => &[3114, 15, 112],
            Self::Attempt => &[15, 112, 3114],
            Self::Child => &[119, 112, 114],
        }
    }

    /// The emergency that `answer`, a message of the chat, was our text for, which one, and
    /// whether it was in French.
    pub(super) fn told_by(answer: &str) -> Option<(Self, Said, bool)> {
        Self::ALL.into_iter().find_map(|kind| {
            ALL.into_iter().find_map(|said| {
                [true, false]
                    .into_iter()
                    .find(|french| answer.starts_with(kind.text(said, *french)))
                    .map(|french| (kind, said, french))
            })
        })
    }
}

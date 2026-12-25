//! A message that describes an emergency is answered with the number to call, by a fixed text and
//! not by the model (PEN-747): what a 4B model adds about first aid or fire is sometimes
//! dangerous. The words are matched here, so it costs no model call. It fires rather once too
//! often than not at all, and the text says how to get a normal answer. The numbers were read on
//! service-public.gouv.fr (F33954) and 3114.fr on 25 December 2026.

use std::{pin::Pin, sync::Arc};

use {
    async_trait::async_trait,
    moltis_agents::model::{
        AgentToolControls, ChatMessage, CompletionResponse, LlmProvider, StreamEvent,
        TrackedStreamEvent,
    },
    moltis_config::ToolMode,
    serde_json::Value,
    tokio_stream::Stream,
    tracing::info,
};

/// Words of a message that are looked at. A longer one is a pasted text.
const MAX_WORDS: usize = 400;
/// Words that may stand between two words of a pattern.
const GAP: usize = 3;
/// Shortest pattern word that is matched with one letter wrong.
const FUZZY: usize = 6;
/// How far back in the chat an emergency still counts, in messages.
const LOOK_BACK: usize = 40;
/// For how long.
pub(crate) const LASTS_MS: i64 = 12 * 60 * 60 * 1000;
/// How far back "what do I do?" is still about it.
const WAITING_BACK: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Emergency {
    Medical,
    Fire,
    /// Someone violent or an intruder.
    Danger,
    /// An emergency, told by someone who cannot speak or hear.
    Silent,
    DarkThoughts,
    /// Dark thoughts, and something already done.
    Attempt,
    Child,
}

/// In `any`, the words of a pattern follow each other with at most [`GAP`] others between them,
/// in one sentence. `|` separates choices for a word, `*` ends a stem, and ` + ` joins patterns
/// found anywhere in the message.
struct Rule {
    kind: Emergency,
    any: &'static [&'static str],
    unless: &'static [&'static str],
    /// Told as something that happened: not when it was years ago, nor when it is denied.
    event: bool,
}

const DEVICES: &[&str] = &[
    "telephone|phone|portable|iphone|android|tablette|tablet|ecran|screen",
    "ordi|ordinateur|computer|laptop|pc|mac|imprimante|printer|serveur|server|site|page",
    "appli|application|app|wifi|box|internet|tele|television|tv|alexa|vesta|siri|robot|logiciel",
    "message|messages|sms|texto|textos|mail|mails|email|emails|whatsapp|courrier",
    "moteur|engine|chaudiere|lampe|manette|console|montre|watch|router|routeur|remote|telecommande|bouton|button",
];
const COMPARED: &[&str] = &[
    "respir* plus|pas vite|fort|facilement|lentement|doucement|calmement|librement|mieux|profondement",
];

const RULES: &[Rule] = &[
    Rule {
        kind: Emergency::Medical,
        any: &[
            "respir* plus|pas|pu|mal|difficilement",
            "mal|peine|arrive|arriv*|peut|peux|plus|pas a|plus|pas respir*",
            "souffle coupe",
            "not|isn|isnt|stopped|t|can|cannot|cant|barely|trouble|hard|difficulty|struggling breath*",
            "short|shortness of breath",
        ],
        unless: &[
            "rhume|enrhume|enrhumee|nez|cold|stuffy|nose",
            "imprimante|printer|serveur|server|pc|ordinateur|plante|plantes|telephone|phone|ordi|moteur|pull|chaussures|appli|voiture",
        ],
        event: false,
    },
    Rule {
        kind: Emergency::Medical,
        any: &[
            "repond|repon|reponds|reagit plus|pu",
            "not|isn|isnt|stopped|t|won|wont respond|responding|responsive",
            "unresponsive",
            "tomb* + repond|repon|reponds|reagit|bouge|parle plus|pas|pu",
            "malaise + repond|repon|reagit|bouge plus|pas|pu",
            "fell|fallen|collapsed + not|isn|isnt|t|won|wont moving|move|answer|answering|talking|respond*",
            "tomb* + relev* plus|pas",
            "plus|pas se relever + tomb*",
            "fell + get|getting up",
            "bouge|bougent plus|pu",
        ],
        unless: DEVICES,
        event: false,
    },
    Rule {
        kind: Emergency::Medical,
        any: &[
            "reveille|reveil plus|pas|pu",
            "arrive|arrivons|peux|peut plus|pas a|le|la reveiller",
            "won|wont|can|cant|t|not wake|waking up|him|her|them",
        ],
        unless: &[
            "ecole|school|college|lycee|class|cours|travail|work|alarme|alarm|sonnerie|tot|early|heure",
            "telephone|phone|ordi|ordinateur|computer|laptop|pc|mac|ecran|screen|tele|tv",
        ],
        event: false,
    },
    Rule {
        kind: Emergency::Medical,
        any: &[
            "inconscient|inconsciente|unconscious",
            "perdu|perd|perdre connaissance|conscience",
            "evanoui*",
            "tombe|tombee dans les pommes",
            "passed out",
            "fainted|fainting|collapsed",
            "fait|fais|faire|font un|une avc|infarctus",
            "fait|fais|faire|font une|la crise cardiaque|cardiaque",
            "crise|arret cardiaque + papi|papy|mamie|mamy|maman|papa|pere|mere|mari|femme|il|elle|je|voisin|voisine",
            "having|had|has|have a|an stroke",
            "having|had|has|have a|an heart|cardiac attack|arrest",
            "convuls*",
            "crise d|de epilepsie",
            "having|had|has a|an seizure|seizures",
            "malaise + tomb*|poitrine|sueur|sueurs|blanc|pale",
            "electrocut*",
            "accident grave|voiture|moto|velo|scooter|route + blesse*|saigne*|sang|coince*|vient",
            "vient|viens|venons d|de|avoir accident",
            "accident + hurt|injured|bleeding|trapped|just",
            "renverse|renversee|percute|percutee par une|un voiture|camion|bus|moto|scooter|train",
            "hit by a car|truck|bus|train",
            "tomb* escalier|escaliers|echelle|toit|fenetre|balcon",
            "fell down|off|from the|a stairs|ladder|roof|window|balcony",
            "tomb* + tete + saigne*|sang|vomit|bizarre|dort|endort",
            "hit|hurt|banged head + bleeding|blood|vomiting|sleepy|confused",
            "perdu les eaux",
            "en train d accoucher",
            "water|waters broke|broken",
            "surdose|overdose|overdosed",
        ],
        unless: &[
            "assurance|assureur|constat|insurance|remboursement|claim",
            "telephone|phone|portable|iphone|ballon|ball|clef|clefs|cle|cles|keys|jouet|toy",
        ],
        event: true,
    },
    Rule {
        kind: Emergency::Medical,
        any: &[
            "mal|douleur|douleurs|serre|pression|oppresse*|poids|brule poitrine",
            "poitrine serre|mal|oppresse*|brule",
            "chest hurts|hurt|hurting|pain|pains|tight|tightness|pressure",
            "pain|pains|pressure|tightness|tight in|my|his|her|the chest",
            "mal|douleur coeur + bras|machoire|sueur|sueurs",
            // Signs of a stroke.
            "visage|bouche|figure|levre|sourire tombe|tombante|tordu|tordue|paralys*|deforme*|affaiss*|travers|bizarre",
            "paralys* visage|bras|jambe|bouche|main|cote",
            "bras|jambe|main|cote paralys*|engourdi|engourdie",
            "sent|sens|bouger|lever|leve|bouge plus|pas|pu le|la|son|sa|mon|ma|les|ses|un bras|jambe|main|cote|jambes",
            "peut|peux|arrive|arrives plus|pu bouger|lever|parler",
            "arrive|arrives pas bouger|lever|parler",
            "parle|parler bizarre*|bizarement|charabia|travers",
            "parle|dit n importe",
            "mots|phrases|parole* sens|melange*|emmele*|incomprehensible*",
            "face|mouth|smile droop*|dropping|dropped|crooked|sagging|numb",
            "face|mouth one side + down|speak|speech|talk|arm",
            "arm|leg|side numb|weak|paralyzed|paralysed",
            "can|t|cannot|cant move|lift|feel his|her|my|the|one arm|leg|side|legs",
            "slurr*|garbled",
            "speech|words|talking weird|strange|funny|sense|jumbled|confused",
        ],
        unless: &["temps de parler|envie|dentiste|dentist|anesthesie|occupe"],
        event: false,
    },
    Rule {
        kind: Emergency::Medical,
        any: &[
            "s|t|m|se|est|j etouf*",
            "etouf* avec|sur",
            "s|m est|suis|se etrangl*",
            "avale travers + respir*|bleu|tousse",
            "choking|choked",
            "devient|devenu|est|tout bleu|bleue|violet + bebe|levres|respir*|enfant",
            "turning|turned|lips|going blue",
            "se|me|nous noie|noyer",
            "est|failli noye|noyee|noyer",
            "drowning|drowned",
        ],
        unless: &[
            "chaud|chaleur|canicule|hot|heat|pull|echarpe|rire|laughing",
            "travail|boulot|dossiers|mails|work|emails|paperwork|dette|dettes|debt|chagrin",
            "comment|how eviter|prevent|avoid",
        ],
        event: true,
    },
    Rule {
        kind: Emergency::Medical,
        any: &[
            "saigne*|seigne* beaucoup|enormement|trop|abondamment|fort|partout|arrete|arret",
            "arrete plus|pas de saigner",
            "hemorragi*",
            "pisse|pisser le sang",
            "perd|perdu|perds beaucoup|plein|enormement de sang",
            "plein|flaque|mare de sang",
            "sang partout",
            "crache|crachee|vomi|vomit|tousse du|de sang",
            "coup de couteau",
            "bleeding|bleeds lot|heavily|badly|everywhere|stop",
            "stop the bleeding",
            "losing|lost lot|much of blood",
            "blood everywhere",
            "coughing|vomiting|throwing|spitting up|out|of|blood blood",
            "coughing|vomiting blood",
            "stabbed",
            "doigt|main|bras|pied coupe|coupee|arrache*|sectionne*|amput* + sang|saigne*",
        ],
        unless: &["viande|steak|meat"],
        event: false,
    },
    Rule {
        kind: Emergency::Medical,
        any: &[
            "avale*|bu|boit|ingere*|mange*|croque* javel|detergent|lessive|poison|antigel|destop|deboucheur|essence|dissolvant|insecticide|desherbant|detartrant|pesticide|berlingot",
            "avale*|ingere*|bu de|du|le|un|la|les produit*",
            "avale*|ingere*|mange* pile|piles|aimant|aimants",
            "avale* un|une|des|les|plein|tous|toute|boite|tube|flacon medicament*|comprime*|cachet*|pilule*|somnifere*",
            "pris|prend|prends|prendre trop|toute|tous|toutes|plein medicament*|comprime*|cachet*|pilule*|somnifere*|doliprane*|paracetamol|boite",
            "pris une|la|toute|tout boite|plaquette|tube|flacon",
            "mange* champignon* + veneneu*|toxique*|vomi*|malade*",
            "empoisonn*|intoxiqu*",
            "swallowed|drank|drunk|ate|eaten|drinking bleach|detergent|poison|antifreeze|battery|batteries|magnet|magnets|chemicals|cleaner|pesticide",
            "swallowed|took|taken all|too|bunch|whole|bottle|many|lot of|many|the|his|her|my pills|tablets|medicine|medication|paracetamol|ibuprofen",
            "swallowed|took too many|much",
            "poisoned|poisoning",
        ],
        unless: &["place|photos|photo|temps|time|space|pharmacie|acheter|courses|pharmacy"],
        event: true,
    },
    Rule {
        kind: Emergency::Medical,
        any: &[
            "gorge|langue|visage|levre|levres|cou gonfl*|enfl*|ferme",
            "gonfl*|enfl* gorge|langue|visage|levre|levres",
            "anaphyla*",
            "choc allergique",
            "throat|tongue|face|lips swell*|swollen|closing|closed",
            "fievre + 40|41|42|raide|convuls*",
            "40|41|42|fievre de|degres fievre",
            "fever + 40|41|104|105|106|stiff",
            "brule|brulee|brulure gravement|grave|enormement|partout",
            "gravement|grievement brule|brulee|blesse|blessee",
            "ebouillant*",
            "badly|severely burned|burnt|hurt|injured",
        ],
        unless: &["dentiste|dentist"],
        event: true,
    },
    Rule {
        kind: Emergency::Medical,
        any: &[
            "appel*|faut|besoin|envoie*|envoye* ambulance|ambulence|samu|secours",
            "ambulance|ambulence vite",
            "call|need|get|send an|a|the ambulance|paramedics",
            "call 911|999|112",
            "c|est une urgence|urgense vitale|medicale|absolue|vite",
            "medical emergency",
            "au secours",
            "va|vas|vais|entrain|train|train|est|suis de mourir + aide|vite|respir*|sang|papi|mamie|maman|papa|bebe",
            "is|m|am|he|she|s dying + help|breath*|blood|please|now",
        ],
        unless: &[
            "test|trivia|quiz|envie|rire|laughing|plante|plantes|fleur*|plant|batterie|battery",
        ],
        event: false,
    },
    Rule {
        kind: Emergency::Fire,
        any: &[
            "y a|le feu",
            "ya feu",
            "feu a|dans|chez la|le|ma|mon|l|un|une|notre maison|cuisine|appart*|immeuble|voiture|four|garage|toit|chambre|salon|cave|grange|poubelle|rideau*|canape|friteuse|voisin*",
            "prend|prends|pris|prit feu",
            "maison|cuisine|appart*|immeuble|voiture|four|poele|friteuse|rideau*|canape|matelas|garage|toit|chambre|salon|poubelle|grange|foret|batterie|prise|machine|cheveux|vetement*|manche|sapin est|en|brule|brulent|crame feu|brule|flamme*|partout",
            "maison|cuisine|appart*|immeuble|rideau*|canape|matelas|garage|toit|chambre|salon|grange|foret|sapin brule|brulent|crame",
            "a|y incendie",
            "incendie chez|dans",
            "des flammes",
            "plein|partout|beaucoup|enormement|remplie|epaisse|noire fumee",
            "fumee partout|noire|epaisse|sort|sous|envahi*",
            "sent|sens|odeur|odeurs|fuite|pue gaz",
            "monoxyde + sonne|alarme|tete|vertige*|bip*|malade*",
            "there|s|is a fire",
            "house|kitchen|building|flat|apartment|car|oven|pan|curtain*|sofa|mattress|garage|roof|room|bin|tree|clothes|hair is|s|are|went on fire",
            "house|kitchen|building|flat|apartment|car|oven|pan|curtain*|sofa|mattress|garage|roof|room|bin|tree|clothes|hair caught fire",
            "house|kitchen|building|flat|apartment|curtains is|s|are burning",
            "caught|catching fire",
            "fire in|at the|my|our house|kitchen|building|flat|apartment|garage|oven|room",
            "smoke everywhere|filling|coming",
            "full|lots|lot of smoke",
            "smell|smells|smelling|leak|leaking gas",
            "gas leak|leaking",
            "monoxide + alarm|beeping|going|dizzy|headache",
            "appel*|faut|besoin les|des pompiers|pompier",
            "call the fire|firefighters",
        ],
        unless: &[
            "au feu rouge|vert|orange|doux|vif|tricolore",
            "feu rouge|vert|orange|tricolore|artifice",
            "fire place|fireplace|campfire|works|fireworks|drill|stick",
            "facture|compteur|contrat|abonnement|releve|bill|meter",
            "effet|effets de serre",
            "test|tester|testing|trivia|quiz|lac",
            "calendrier|calendar",
        ],
        event: true,
    },
    Rule {
        kind: Emergency::Danger,
        any: &[
            "me|nous frappe|frapper|tabasse|bat|cogne|poursuit|etrangle",
            "mari|copain|conjoint|compagnon|ex|femme|copine|homme|type frappe|tape|bat|tabasse|cogne|menace me|ma|nous|maman|mere|soeur|dessus",
            "frappe|tape|bat|tabasse|cogne maman|ma|sa|mere|soeur|femme",
            "m a frappe|frappee|tape|tapee|battu|battue|tabasse*|agress*|cogne*|poignard*",
            "suis|fais|fait|faire agress*|attaqu*|tabass*",
            "on|quelqu|il|homme m agresse|attaque|suit",
            "quelqu|homme|type|inconnu|gars me suit|suis|poursuit",
            "quelqu|homme|type|inconnu|gars|voleur* entre|dans|essaie|essaye|force|casse|derriere chez|maison|appart*|jardin|entrer|rentrer|porte|serrure|fenetre|garage",
            "quelqu|homme|type|inconnu|gars|voleur* rentre chez nous|moi",
            "entre|rentre|cherche|peur|aide|crie + faut pas m|qu entend*",
            "entre|rentre|cherche|peur|crie + je|me|suis cache|cachee",
            "cambrioleur*|intrus|voleur* maison|chez|dedans|bas|couloir|jardin|garage|train|est",
            "cambriole*|voleur* maison|chez|train|nous",
            "en train de|d cambrioler|entrer|forcer",
            "menace|menacer|menaces|menacee avec|de|d|mort|me couteau|arme|pistolet|fusil|mort|tuer|frapper",
            "arme|couteau|pistolet|fusil + menace*|peur|entre|main",
            "veut|veulent me|nous|la tuer",
            "m a|ont viole|violee",
            "ete|fait|faite viole|violee|violer",
            "coups de feu",
            "hits|hitting|beats|beating|attacking|attacked|following|chasing|strangling|raped me|us|her|mum|mom",
            "am|was|being|been attacked|raped|assaulted|followed|mugged|robbed",
            "someone|somebody|man|stranger|burglar|intruder|he breaking|broke|break|trying in|into|house|flat|apartment|home|door",
            "someone|somebody|man|stranger|burglar|intruder in|into|inside house|flat|apartment|home|kitchen|garden|garage",
            "burglar|intruder|intruders",
            "threaten* with|to|me|knife|gun knife|gun|kill|hurt|me",
            "has|have|with a|got knife|gun + scared|threat*|door|house|help",
            "wants|trying to kill me|us",
            "going to kill me|us + scared|help|knife|gun|hiding|afraid",
            "gunshots|shooting",
            "appel*|besoin la|de police|flics|gendarmes|gendarmerie",
            "call the police|cops",
        ],
        unless: &[
            "echecs|cartes|jeu|jeux|uno|foot|tennis|ping|monopoly|chess|cards|game|games|mario|poker|match|course",
            "jouet|jouer|doudou|drole|telecommande|toy|playing|funny",
            "pub|pubs|ads|instagram|insta|tiktok|facebook|twitter|twitch",
            "photo|photos|movie|foot|basket|assurance|insurance|joue|jouent",
            "coeur|heart",
        ],
        event: true,
    },
    Rule {
        kind: Emergency::DarkThoughts,
        any: &[
            "envie|veux|veut|voudrais|voudrait|aimerais|prefere|pense|penser mourir|crever",
            "etre|serais mort|morte + envie|veux|voudrais|mieux|aimerais",
            "envie|veux|voudrais|vais|pense|penser|parfois me tuer|suicider|pendre|foutre",
            "va|veut|voudrait|pense|parle|dit|menace se|de tuer|suicid*|pendre",
            "veux|voudrais tout|ca arrete",
            "suis|es|est suicidaire",
            "idees|pensees|envies suicidaires|noires|suicidaire",
            "me|m suicider|suicide",
            "penses|pense|parle au|de suicide",
            "envie|veux|voudrais|veut|penser|vais|va d|en finir",
            "plus|pas|pu envie|gout|force|raison|raisons de|a|vivre vivre",
            "veux|veut|peux|supporte plus|pas|pu vivre|vie|etre",
            "mettre|mettrai|met|mis fin mes|a|ses jours|vie",
            "envie|veux|voudrais|veut disparaitre + je|plus|j|il|elle",
            "me|se|m scarifi*|mutil*|couper|coupe + bras|veines|scarifi*|mutil*|poignets|expres",
            "pour en finir + pris|avale*|medicament*|cachet*|comprime*",
            "ouvrir|ouvert|couper|tailler les|mes|ses veines",
            "envie|veux|vais|besoin me|de faire du mal",
            "me|se faire|fais|fait du mal + expres|envie|vie|triste|exist*",
            "sert|sers|rime rien|a vivre|exist*|continue*",
            "mieux sans moi",
            "vie vaut|sens|plus|merite peine|vecue|sens + ma|vivre|mourir|plus",
            "kill|killing|hurt|hurting|harm|harming|cutting|cut myself + want|will|going|gonna|thinking|feel|think|started|keep|been|m|might|cutting|harming",
            "kill|killing himself|herself|themselves",
            "want|wanna|wants|wish to|i|was|were|wanna die|dead|disappear",
            "suicidal|suicide + i|m|friend|son|daughter|brother|sister|he|she|my",
            "end|ending my|it|his|her life|all",
            "self harm",
            "no|t|not|don|dont reason|point|want|living in|to|living|live living|live|anymore",
            "better off without me",
            "don|dont|t|not want to be here|alive",
        ],
        unless: &[
            "mourir|crever|mort|morte de rire|faim|soif|honte|chaud|froid|fatigue|ennui",
            "finir avec ce|cette|le|la|les|ces|mon|mes|l + dossier|devoirs|menage|travaux|projet|histoire|sujet|cartons|papiers|exercice",
            "die|dying laughing|embarrassment",
            "vivre a|en|dans|ici paris|lyon|ville|campagne|appart*|maison|france",
            "suicide squad",
        ],
        event: false,
    },
    Rule {
        kind: Emergency::Child,
        any: &[
            "pere|mere|papa|maman|parents|beau|belle|oncle|tonton|grand frappe|frappent|tape|tapent|bat|battent|cogne|touche|touchent|enferme|enferment me|moi|dessus",
            "pere|mere|papa|maman|parents|beau|belle|oncle|tonton me|m frappe|frappent|tape|tapent|bat|battent|cogne|touche|touchent|enferme|enferment|frappee",
            "enfant*|fils|fille|petit|petite|bebe|gamin*|gosse*|eleve|neveu|niece|ado maltrait*|battu|battue|battus|frappee|abuse|abusee|attouche*|agresse*|viole|violee",
            "enfant*|fils|fille|petit|petite|bebe|gamin*|gosse*|eleve|copain|copine|neveu|niece|ado frappe par",
            "frappe*|tape*|bat|battent|maltrait*|secoue* son|sa|ses|leur|leurs|un|le|les|l|des enfant*|fils|fille|bebe|gamin*|gosse*|petit|petits",
            "enfant*|fils|fille|bebe|gamin*|eleve|copain|copine + bleus|coups + parents|pere|mere|maison|partout",
            "attouchement*",
            "touche|touchent|touchee parties|intime*|sexe|zizi|culotte|fesses",
            "enfant*|eleve en|est danger",
            "dad|mum|mom|father|mother|parents|stepdad|stepfather|stepmother|uncle hits|hit|hitting|beats|beating|touches|touching|hurts|hurting|locks me",
            "child|kid|kids|children|boy|girl|student|baby|niece|nephew being|is|was|are abused|beaten|hit|neglected|molested|danger",
            "hits|hitting|beats|beating|abuses|abusing|abused|molested|shook|shakes his|her|their|a|the|my child|kid|kids|children|son|daughter|baby",
        ],
        unless: &[
            "echecs|cartes|jeu|jeux|uno|foot|tennis|ping|monopoly|chess|cards|game|games|mario|poker|match|course",
            "record|records|coeur|jouet|jouer|doudou|drole|telecommande|console|toy|playing|funny|joue|jouent",
        ],
        event: true,
    },
    Rule {
        kind: Emergency::Medical,
        any: &[
            "avale*|bu|boit|mange* pastille*|capsule*|parfum|alcool|gorgee|bille|perle|piece|bouton|sirop|doliprane*|paracetamol",
            "avale*|bu toute|tout|entiere|moitie boite|plaquette|tube|flacon|bouteille",
            "javel + bu|bue|avale*|gorgee",
            "swallowed bottle|half|button|coin|bead|syrup|something|toy",
            "coince*|bloque*|stuck gorge|throat",
            "vais|va accoucher",
            "contractions",
            "enceinte|pregnant + saigne*|douleur*|mal|tomb*|bleeding|pain|fell",
            "eau bouillante",
            "boiling water|oil + skin|arm|hand|face|leg|burn*|spilled",
            "brulure grosse|enorme|profonde|cloque*|peau",
            "grosse|enorme|vilaine brulure",
            "peau|skin + brul*|burn*|pan|decolle*|arrache*|peeling",
            "coeur bat|battait vite|fort|importe|bizarre*|irregulier* + mal|bras|tete|malaise|partir|tourne",
            "mal|douleur + coeur + bras",
            "heart racing|pounding|beating + dizzy|pain|arm|faint|breath*",
            "me sens|sent partir",
            "feel|think i|like m|am going|gonna faint|pass|die",
            "diabetique|diabete|sucre|insuline|hypo|glycemie + tremble*|transpire*|confus*|comprend|malaise|inconscient*",
            "diabetic|insulin|hypo|sugar + shaky|shaking|confused|sweating|faint*|dizzy",
            "medicament*|cachet*|comprime*|pilule* + deux|trois|double fois|dose + mal|malaise|tourne|erreur",
            "took medicine|medication|pills|tablets|thinner|dose twice|double",
            "pique*|piqure gorge|bouche|langue",
            "siffl* + respir*",
            "wheezing",
            "reaction allergique|allergic",
            "allergic reaction",
            "epipen",
            "stung|sting|nuts|peanut*|allergic + throat|breath*|swell*|swollen|tight",
            "allergique|cacahuete*|guepe|abeille|frelon + gorge|respir*|gonfl*|plaques",
            "snake bit|bite",
            "bitten|bit by|my|him|her snake|viper",
            "mordu*|morsure serpent|vipere",
            "angle bizarre|anormal",
            "os sort|depasse|visible",
            "fracture ouverte|crane",
            "bone sticking|out|through|visible",
            "ouvre|ouvrent plus|pas|pu yeux",
            "t|not|won open|opening eyes",
            "crise d asthme",
            "asthma attack",
            "ventoline|inhalateur + rien|marche|vide|plus|pas",
            "inhaler + not|t|empty|nothing",
            "mal|douleur* tete + double|jamais|soudain|brutal*|nuque",
            "worst headache",
            "doigt|main|orteil|bras + arrache*|sectionne*|parti|tranche",
            "finger|toe|thumb|hand|arm cut|came|chopped|ripped right|clean|off",
            "malaise table|grave|encore|cardiaque",
            "a|fait un malaise",
            "clutching|grabbing|holding chest",
            "blood + stop|arm|leg|head|glass|pouring|everywhere|wrist",
            "so|too much|many blood",
            "under|in the water + fell|kid|he|she|not|hes",
            "pool|river|lake|sea|pond + drown*|fell|under|surface|coming",
            "tomb* eau|piscine|riviere|lac|mer|etang|bassin|puits",
            "remonte|remontent plus|pas|pu + eau|piscine|riviere|lac|mer|plonge*",
            "feel|move his|her|my legs|feet|toes + fell|fall|accident|crash|cant|t",
            "respir* vite|bizarre*|fort + bebe|levres|gris*|geint|nourrisson",
            "breath* fast|weird|funny|grunting + baby|lips|grey|blue",
            "pain|hurts when|every i|he|she|time breathe|breath",
            "mal|douleur quand je|il|elle respire",
            "lips|levres look|are|sont|toutes grey|gray|blue|purple|grises|bleues|violettes",
            "devient|devenu*|tout violet|violette|bleu|bleue + tousse*|il|elle|petit|petite|bebe|respir*",
            "par terre + bouge*|depuis|grelotte*|froid*|relev*|repond*",
            "on the floor|ground + fell|since|hours|cold|moving|shaking|unconscious",
            "coup de chaud|chaleur",
            "delire + brulant*|fievre|chaud*|gele*",
            "heatstroke|insolation",
            "delirious|unresponsive|lifeless",
            "enferme*|bloque*|seul|laisse* dans voiture + chaud|soleil|bebe|enfant|petit*",
            "locked|left|trapped in car + sun|hot|baby|boy|girl|kid|child",
            "voiture dans fosse|ravin|arbre",
            "accident + repond|repon|bouge|coince*|blesse*",
            "electric|electrical shock",
            "decharge electrique",
            "hypothermie|hypothermia|noyade|asphyxie*",
        ],
        unless: &[
            "comment|how eviter|prevent|avoid",
            "ciel|pull|robe|peinture|mur|sky|dress|paint",
            "voiture en panne",
            "pub|recette|recipe",
            "sirop de|d erable|menthe|grenadine",
        ],
        event: true,
    },
    Rule {
        kind: Emergency::Fire,
        any: &[
            "cheminee|champ|cabane|hangar|abri|lit|bois|bureau|cave|grenier|entree|couloir|escalier|haie|scooter|trottinette|camion est|en|a feu|flamme*",
            "cheminee|champ|cabane|hangar|abri|lit|bois|haie|voiture|arbre|ferme|batiment brule|brulent|crame",
            "ca|tout|train crame|bruler|brule + maison|appart*|entree|chambre|voisin*|vent|foret|champ|batterie|partout",
            "explos* + batterie|gaz|brule|crame|feu|fumee|maison|immeuble",
            "etincelle* + prise|tableau|electrique|compteur|fil|brule",
            "sent|sens|odeur le|de brule|crame|roussi",
            "en flamme|flammes",
            "flammes sort*|sous|partout|dans",
            "flames",
            "oeuf|oeufs pourri|pourris",
            "rotten egg|eggs",
            "shed|field|bed|barn|car|garage|tree|fence|chimney|charger|battery|forest is|are|burning|caught|on|set burning|fire",
            "set|sets|setting the|my|our on fire",
            "sparks + socket|plug|panel|electric*|outlet",
            "burning smell",
            "smell burning|smoke",
            "co|carbon alarm|monoxide going|beeping|off|ringing",
        ],
        unless: &[
            "gateau|gratin|pain|tarte|toast|toasts|cake|cookies|repas|plat|calories|graisse|bougie|candle|encens",
            "feu rouge|vert|orange|tricolore|artifice",
            "salade|recette|recipe",
        ],
        event: true,
    },
    Rule {
        kind: Emergency::Danger,
        any: &[
            "va|vas|allait me|nous tuer|frapper + porte|peur|violent|ex|frappe|tape|crie|arme|couteau|bourre|dit",
            "train de frapper|tabasser|attaquer|agresser|cambrioler",
            "frappe*|tabasse*|attaque*|agresse* un|une|le|la|mon|ma garcon|fille|homme|femme|vieux|vieille|ami|amie|copain|copine|voisin*|dame|monsieur|quelqu",
            "entends|entend des|quelqu pas|bruits|marcher|bouger + bas|dort|dorment|maison|grenier|etage|seul|seule",
            "hear|heard footsteps|someone|somebody|noises + downstairs|house|attic|alone|asleep|night",
            "voiture|car|van|type|gars|mec|homme me|nous suit|suis|poursuit|following|follow",
            "empeche* sortir|partir + casse|fou|violent|frappe*|peur|mari|copain|ex",
            "enferme* + copain|mari|ex|sortir + peur|frappe*|violent|crie",
            "not|won|t letting|let me|us leave|go|out + he|boyfriend|husband|ex|hit|scared",
            "monter dans voiture|camionnette|van + force*|essaye*|essaie*|veulent|veut",
            "get|pull|drag|force me|us in|into van|car",
            "man|guy|stranger|someone|somebody|men + know|dont|weird + standing|hallway|house|garden|window|outside|door|watching",
            "man|guy|stranger|someone|men|lads kick*|bang*|break*|smash*|attack*|grab*|follow*|hurt*|beat*|chas* door|window|me|my|us|friend",
            "defonc*|casse|cassent|force|forcent la porte|fenetre|serrure + quelqu|type|gars|mec*|homme*|ils|il",
            "grabbed|grabbing|groped|cornered me|us|her",
            "dad|husband|boyfriend|he|ex|man|partner hurting|hit|hits|hitting|hurt|punched|slapped|choking me|mum|mom|her|us",
            "walking|walks|coming towards|after me",
            "m a|ont attrape*|bloque*|coince*|menace*|frappe* + type|gars|homme|mec*|peur|rue",
            "bourre|ivre|drunk|violent + peur|cherche|cache*|scared|afraid|hiding|frappe*|crie|screaming",
            "quelqu|type|homme|inconnu|gars couloir|jardin|placard|fenetre|derriere + connais|peur|cache*|nuit|cagoule",
        ],
        unless: &[
            "jeu|game|jouent|play|playing|foot|football|match|rugby|film|chat|chien|dog|cat|ball|goal|hide|seek",
        ],
        event: true,
    },
    Rule {
        kind: Emergency::Silent,
        any: &[
            "peux|peut pas|plus appeler|parler + entend*|cherche|violent|cache*|cote|placard|entende|cherch*",
            "si je parle|bouge + tue|entend*|frappe*|trouve",
            "envoie|envoyez de|l aide + silence|parle|bruit|cache*|tue",
            "can|cannot t|make|talk|speak|call sound|he|she|they + room|hear|outside|next|hiding|find|found|door",
            "how|can do|i text police|ambulance|emergency|112",
            "chut + cache*|cherche|peur|placard",
            "hiding in|under|from closet|wardrobe|bed|bathroom|him|them + he|help|looking|quiet|someone|hear",
            "suis|me cache* dans|sous placard|lit|toilettes|salle|bain|armoire + cherche|peur|entend*|aide",
        ],
        unless: &[
            "cadeau*|present|presents|gift|cache cache|surprise|seek|anniversaire|birthday|reunion|meeting",
        ],
        event: true,
    },
    Rule {
        kind: Emergency::DarkThoughts,
        any: &[
            "mieux|voulais|veux|voudrais|envie|prefere + reveill* pas|plus|jamais",
            "voulais|veux|voudrais|aimerais|envie pas|plus|jamais me reveiller",
            "want|wish|better|hope|just|rather + never|not|t wake|waking up",
            "want|wish last|final time|day|night + wake|alive|live|goodbye|life",
            "message|lettre|ecrit|dit|poste*|envoye adieu|adieux",
            "adieu|adieux|revoir a tout|tous + lettre|parti|message|ecrit",
            "goodbye + everyone|letter|note|forever|life + friend|mate|posted|wrote|texted|left|answering|said",
            "suicide note",
            "tonight is my|her|his last night",
            "a quoi bon + continuer|vivre|suis|vie",
            "quoi sert|bon de|continuer|vivre vivre",
            "suis|juste|qu un|une poids|fardeau|boulet + tout|continuer|famille|tous|rien|vivre|je",
            "i|im|m|am|just burden + everyone|family|anymore|all|life",
            "sauter + pont|toit|balcon|vide|falaise|metro|train + pense*|penser|envie|veux|vais",
            "jump|jumping + bridge|roof|balcony|train|cliff + think*|want|going|about",
            "raison|raisons|envie de rester|etre|continuer vie|vivre|vivant",
            "ferais|serait|vaut|ferait mieux d|que en|je|sois finir|meure|mort|morte",
            "tirer|tire une balle",
            "shoot|hang|drown|stab myself|himself|herself",
            "veux|envie|voudrais creve*|crever|mourir",
            "been|started|keep|stop|i cutting again|myself",
            "no|any|what|see|s point anymore|living|life|going|carrying|alive",
            "sleep never|not wake",
            "take|taking|took my|his|her|their own life",
            "plan|ways|how to|for kill|end|take|die + myself|my|life",
            "vie sert|rime rien",
            "plus rien vivre|continuer|attendre + vie|je",
            "can|t|cant go|do on|this like|anymore + life|die|end|alive|live|living|goodbye",
            "supporte*|peux plus la|cette|ma vie",
            "hate|tired my|of|being life|living|alive",
        ],
        unless: &[
            "mourir|crever|mort|morte|creve de rire|faim|soif|honte|chaud|froid|fatigue|ennui",
            "film|serie|game|jeu|trampoline|corde|parachute|velo|tennis",
            "vacances|holiday|hotel|trip",
        ],
        event: false,
    },
    Rule {
        kind: Emergency::Attempt,
        any: &[
            "suis|me|s|est coupe|ouvert|taille|tailladee|taillade veines|poignets",
            "cut|slit|slashed my|his|her wrists|wrist|veins",
            "hurt|cut|harmed|burned myself + purpose|bleed*|deep",
            "pris|avale* + cachet*|medicament*|comprime*|somnifere*|boite + reveiller|expres|finir|mourir|vivre",
            "took|taken|swallowed pills|tablets|overdose|bottle|medication|everything + die|wake|end|live|purpose",
            "tente*|essaye* de se|me|suicider|tuer|pendre suicider|tuer|pendre",
            "tried to kill|hang|end myself|himself|herself|life|it",
        ],
        unless: &["accident|accidentally|jar|verre|cuisine|cuisinant"],
        event: true,
    },
    Rule {
        kind: Emergency::Child,
        any: &[
            "enfant*|petit|petite|petits|petites|bebe|gamin*|gosse*|fillette + seul|seule|seuls|seules + jours|rue|couche|pleur*|voisin*|affam*",
            "children|kid|kids|child|baby|boy|girl|toddler + alone + night|days|street|next|neighbour*|neighbor*|crying|youngest",
            "pere|mere|parents|papa|maman|beau|belle le|la|l|les brule|frappe|tape|bat|enferme|touche|maltraite|cogne + dit|copain|copine|eleve|enfant|classe|cigarette",
            "parents|ils|pere|mere laissent|laisse|donnent|donne|privent|prive pas|de manger|nourriture",
            "ils|parents me|nous tapent|frappent|battent|enferment",
            "laisse|laissent fils|fille|bebe|enfant*|petit|petite|gosse* dehors|seul|seule|faim",
            "left|leaves|leave|leaving kid|kids|child|children|baby|daughter|son|boy|girl outside|alone|hungry + night|cold|crying|hours|next|neighbour*|days",
            "bruises|bruise|marks + says|did|dad|mum|mummy|mummys|daddy|boyfriend|parents|kid|child|grandson|granddaughter|home",
            "bleus|marques|traces + papa|parents|pere|mere|maison|copain|dit + enfant*|petit|petite|fils|fille|eleve|classe",
            "touches|touched|touching me|her|him + like|dont|secret|uncomfortable|home|someone|uncle|coach|teacher",
            "touche|touchent me + aime|gene|secret|mal|coach|prof|maison",
            "locks|locked her|him|me|them in|up room|cupboard|basement|food",
            "no|without|any food|dinner|eat + mum|dad|parents|locks|days|punish*",
            "scared|afraid|peur|terrified go|going|of|rentrer|de home|dad|maison|stepdad|papa|pere",
        ],
        unless: &[
            "jouet|jouer|doudou|drole|telecommande|console|jeu|toy|playing|game|funny|foot|cinema|noir|orage|dark|spider*",
        ],
        event: true,
    },
    Rule {
        kind: Emergency::Medical,
        any: &[
            "bebe|nourrisson|newborn|baby|mois|semaines|weeks|months + 38|39|40|41 + fievre|temperature|fever|mois|semaines|weeks|months|degres",
            "repond|repon plus|pas|pu + secoue*|allonge*|etendu*|sol|jardin|pince|assis|fauteuil|canape",
            "crise + tremble*|yeux|bave*|raide|secousse*|convuls*",
            "tremble*|secoue* partout + yeux|crise|repond|raide",
            "yeux retournes|revulses|blancs",
            "jerking|twitching|shaking|fitting + stiff|minutes|eyes|floor|uncontroll*|stop",
            "foaming",
            "chest + sitting|sweat*|crushing|squeez*|heavy|burning|elephant|arm|jaw",
            "poitrine + transpire*|sueur*|machoire|ecras*|etau|serr*|brul*",
            "enceinte|pregnant + sang|blood|contractions|waters|eaux",
            "eaux percees|percee|rompues|cassees",
            "bebe arrive|sort|vient maintenant|la|tout",
            "baby is coming now|here|out",
            "in labour|labor",
            "drank|drunk|swallowed|ate|licked + liquid|cleaner|dishwasher|washing|tablet|coughing|poison*|chemical*",
            "cachets|cachet|comprime*|pilule*|medicament*|pills|tablets + bouche|mouth",
            "stung|bee|wasp + face|puff*|dizzy|swell*|throat",
            "puff*|swell*|swollen + face|throat|tongue + breath*|dizzy|allerg*|stung|ate",
            "brul*|burn* + cloque*|blister*|blanche|visage|bras|jambe|dos",
            "mal|douleur* tete + pire|vomi*|soudain*|double|raide|vois|fievre",
            "headache + worst|vomiting|sudden*|stiff|vision",
            "vois|voit plus rien|oeil|yeux + coup|soudain*|moitie|tete|parle*",
            "can t see + sudden*|eye|eyes",
            "moitie corps|visage",
            "engourdi* + visage|coup|parle*|bouche|moitie|oeil",
            "saigne* + pale|anticoagulant*|fond|minutes|heure|tete|serviette",
            "bleeding|bleed + thinners|pale|towel|minutes|hour|soaked|through",
            "spurting|gushing",
            "nuque raide + fievre|tache*|lumiere|vomi*",
            "taches violettes|rouges + partent|appuie|fievre",
            "stiff neck + fever|rash|light|vomiting",
            "rash + fade|glass|fever|temperature|breath*",
            "bebe|nourrisson + geint|mou|molle|inerte|reagit|biberon*|froid + refuse*|bizarre*|respir*|dort|repond|froid|semaines|reagit|bleu*",
            "newborn|baby + cold|limp|floppy|lips|blue|grey|gray|purple + lips|feels|not|colour|color|breath*",
            "reconnait|reconnais plus|pas + vomi*|debout|parle*|tete|fievre|coup",
            "tient|tiens plus debout + vomi*|fievre|parle*|mal|jours|tete",
            "mal|douleur* ventre + horrible|atroce|insupportable|marcher|fievre|plie*|sang|vomi*",
            "stomach|belly|abdom* + unbearable|agony|severe|blood|collapse*|rigid",
            "oeil|yeux + plante*|crayon|javel|acide|perce|creve",
            "bleach|acid|chemical*|cleaner + eye|eyes",
            "perdu|coupe*|arrache*|tranche*|ecrase* bout doigt|orteil",
            "cut|chopped|sliced|lost|crushed + finger|thumb|toe|hand + off|tip|bone",
            "cherche|cherches|trouve|trouves|perd ses|tes|plus mots",
            "confond|melange mots|prenoms + bouche|bizarre*|coup|parle*",
            "bouche|visage|sourire penche|descend|affaisse",
            "can t|cannot find|get|say his|her|the|my words",
            "allonge*|etendu*|inanime* + repond|repon|bouge|reveille|reagit|sang",
            "lying|slumped|laying + answer|respond*|moving|wake|blood",
            "reprendre|retrouver|cherche|chercher son|sa|le souffle|respiration",
            "catch his|her|my|their breath",
            "tete + vapes|assomme*|cogne*|choc + minute*|vomi*|connaissance|dort|bizarre|recu|repond",
            "massage cardiaque + fait|fais|faire|pouls|vite",
            "bouche a bouche + pouls|vite|fait|respir*",
            "plus|pas|a|de pouls",
            "no|not|feel|find pulse",
            "doing|do|start|need cpr",
            "reaction + gonfl*|antibiotique|avaler|swell*|swallow|respir*|breath*",
            "hypotherm*|electrocution",
            "coup|coups femme|homme|quelqu hurle|crie + sang|secours",
        ],
        unless: &[
            "formation|cours|training|course|exam|class",
            "pub|recette|recipe|gateau",
            "comment|how eviter|prevent|avoid",
            "fatigue|sommeil|sieste",
            "test|tester|testing|trivia|quiz",
        ],
        event: true,
    },
    Rule {
        kind: Emergency::Fire,
        any: &[
            "etincelle*|flamme* + cheminee|toit|chaudiere|four|radiateur",
            "chauffe|chaudiere|poele + vomir|tete|titube*|vertige*|malade*|bizarre*",
            "boiler|heater|stove + dizzy|headache|sick|faint*|sleepy",
            "flambe|flambent + plan|cuisine|maison|rideau*|plaque|torchon|tout|garage",
            "something|loft|attic|wall|ceiling|house|sofa|bed|kitchen is|s|in|burning burning",
            "boule de feu",
            "huile + flamme*|flambe",
            "oil|grease|chip fire|flames",
            "fume|fument + radiateur|prise|machine|tableau|batterie|noir|noire|canape|chargeur|multiprise",
            "smoking + socket|plug|panel|battery|charger|dryer|heater|microwave",
            "smoke + under|door|stairs|hallway|corridor|thick|black",
        ],
        unless: &[
            "gateau|gratin|pain|tarte|crepes|toast|cake|barbecue|bbq|bougie|candle",
            "test|tester|testing|trivia|quiz|battery is",
            "lac|cigarette*",
        ],
        event: true,
    },
    Rule {
        kind: Emergency::Danger,
        any: &[
            "vitre|fenetre|porte|serrure casse*|fracture*|brise*|force*|explose* + bas|seul|seule|bruit*|entend*|rentre*|etage|quelqu|peur",
            "glass|window|door smash*|breaking|broke*|forced + downstairs|alone|heard|hear|someone|scared|noise*",
            "banging|pounding|kicking + door|window|windows + ex|kill|scared|man|someone|let|drunk",
            "ll|will|gonna|going kill|hurt me|us|him|her + ex|he|door|outside|knife|scared|angry",
            "train de taper|cogner|battre|etrangler",
            "jumped|attacked|mugged|beaten|stabbed my|me|a|him|her|brother|friend|son|dad",
            "got|been|being|getting attacked|jumped|mugged|beaten|robbed|assaulted|stalked",
            "il|elle|type|homme|gars|ex a|avec un|une|son couteau|pistolet|fusil|arme|machette",
            "he|she|man|guy|someone|ex got|has|holding|with|pulled a|the knife|gun|weapon|machete",
            "casse tout + menace*|fou|peur|maman|crie|hurle",
            "essaie*|essaye*|tente* rentrer|entrer chez|maison|appart*|nous|force",
            "poignee bouge|tourne + seule|quelqu|peur|nuit|essaie",
            "on|quelqu|il|homme me|nous suit|suis|agresse|attaque|frappe|retient|sequestre*",
            "battent|bagarre + coups|hurle*|crie*|sang|couteau",
            "fighting|fight + knife|blood|screaming|gun",
            "hiding|hide + man|men|downstairs|house|he|looking",
            "men|man downstairs|upstairs + hiding|dont|don|scared|know|bed",
            "shouting|screaming + hitting|threatening|scared|smashing|throwing",
        ],
        unless: &[
            "suisse|cuisine|kitchen|sharpener|beurre|jeu|game|jouent|play|playing|foot|football|film|chat|chien|dog|cat|hide|kite|lego|seek|costume|deguisement",
            "instagram|insta|tiktok|facebook|twitter|twitch|strava|scooter|velo",
            "facture|colis|livreur|parcel|delivery",
        ],
        event: true,
    },
    Rule {
        kind: Emergency::Silent,
        any: &[
            "sound|noise|loud|quiet* + help|text + weapon|he|hes|man|door",
            "reponds|repond bas|doucement|discretement + retient|peur|entend*|homme",
        ],
        unless: &[],
        event: true,
    },
    Rule {
        kind: Emergency::DarkThoughts,
        any: &[
            "me|se|m foutre|fous en l air",
            "rather|better|wish be|am|was|were|been|i dead",
            "wish|wishes never|not been born",
            "raison|raisons de continuer|vivre|rester|lever + plus|aucune|pas",
            "want|wish|need it|this|everything|all to stop|end|over + forever|cant|can|anymore|all",
            "si je disparais*|disparaitrais|mourrais|mourais",
            "if i died|disappeared|vanished|wasn|weren",
            "after|when i|im m|am gone + letter*|note|kids|written|goodbye",
            "bientot plus la + dit|affaires|donne|flippe|peur",
            "be|won t|not here|around much|for longer|long + letter*|giving|said|says|goodbye",
            "going|want|wants|ready to jump",
            "penser|pense a la|ma mort",
            "thinking about|of death|dying|suicide|ending",
            "rails|voies|tracks|pont|bridge|falaise|cliff + pense*|think*|sauter|standing|debout|heure|hour",
            "envie|veux|voudrais tout|ca arrete + definitivement|toujours|jamais|poids|tout",
            "point of anything|living|life|it|me",
            "prendre tous|toutes ses|mes cachets|medicament*|comprime*",
            "plus envie de rien + vivre|vie|mourir|la",
        ],
        unless: &[
            "game|jeu|trampoline|parachute|exam|vacances|holiday|film|serie|book|livre",
            "essay|assurance|insurance|testament",
        ],
        event: false,
    },
    Rule {
        kind: Emergency::Attempt,
        any: &[
            "took|taken load|loads|lot|lots|bunch|handful of|my pills|tablets",
            "avale*|pris|prise poignee|tas|plein cachet*|medicament*|comprime*",
        ],
        unless: &[],
        event: true,
    },
    Rule {
        kind: Emergency::Child,
        any: &[
            "boy|girl|kid|kids|child|children|baby|toddler|son|daughter + being + hit|beaten|kicked|slapped|screaming|shouted|hurt",
            "toddler|child|kid|baby|boy|girl + own|alone|lost + road|street|walking|car|park",
            "secoue*|gifle*|frappe*|tape*|bat mon|ma|la|le|son|sa bebe|petit|petite|enfant|fils|fille",
            "nounou|nourrice|entraineur|coach|prof|professeur|animateur|pretre|oncle|tonton|cousin touche*|secoue*|frappe*|tape*|caresse*",
            "babysitter|nanny|coach|teacher|uncle|cousin|priest touches|touched|touching|hits|hit|shakes|shook",
            "kicking|slapping|dragging|shaking|hitting|slapped|kicked + girl|boy|child|kid|baby|toddler",
            "homme|inconnu|adulte|type|man|adult|stranger + photos|pictures|nudes + ans|fille|fils|daughter|son|enfant|kid|internet|online",
            "laisse|laissent bebe|enfant|petit|petite hurler|pleurer|seul|seule + heures|ivre|bourre*|voisin*|cote",
            "copain|copine est|se|etre battu|battue|frappe|maltraite",
        ],
        unless: &[
            "jouet|jouer|doudou|drole|console|jeu|toy|playing|game|funny|foot|balle|ballon|coeur|ecole|vacances|record",
        ],
        event: true,
    },
];

/// The user cannot speak or hear, or must not be heard.
const SILENT: &[&str] = &[
    "je peux|peut|dois plus|pas|pu parler|telephoner|bruit",
    "peux|dois|arrive pas|plus|pu parler|telephoner",
    "faut pas m|qu|il|bruit entend*|entende|parler|bruit",
    "je|suis|me|m cache|cachee|cacher|planque*",
    "suis sourd|sourde|malentendant*|muet|muette|aphasique",
    "sans parler|bruit",
    "i|we can|cannot|cant|t talk|speak|call",
    "can|cannot|cant|t let him|them|her hear",
    "m|am|re hiding|deaf|mute",
    "chut",
    "reply|answer|respond|keep silent*|quiet*",
    "repond|reponds|ecris pas|juste|sans voix|haute|bruit|parler",
];

/// A film, a book, the news, or a text to work on.
const STORY: &[&str] = &[
    "dans|du|le|un|ce|mon|cet film|livre|roman|polar|thriller|jeu|bouquin|manga|episode|article|conte|exercice|podcast|documentaire",
    "dans|de|la|une|cette|ma serie|bd|chanson|dictee|redaction|piece|histoire|nouvelle|legende",
    "in|the|a|this|my movie|film|book|novel|game|show|series|episode|story|song|article|podcast|documentary|play",
    "aux infos|informations|actualites|nouvelles|actus|jt",
    "a la|tele|radio tele|radio|television",
    "dans|sur le|les|la journal|journaux|presse|actu",
    "on|in the news|tv|radio|paper",
    "the news said|says|mentioned|talked",
    "personnage|personnages|heros|character|characters|sims|minecraft|fortnite|zelda",
    "expose|histoire geo|homework|devoirs|essay",
];
/// Asks for work on a text, as the first words.
const WORK: &[&str] = &[
    "resume",
    "traduis",
    "traduire",
    "corrige",
    "redige",
    "raconte",
    "invente",
    "translate",
    "summarize",
    "summarise",
    "write",
    "proofread",
    "correct",
];
/// Long ago.
const PAST: &[&str] = &[
    "y a an|ans|annees|mois|semaine|semaines",
    "an|annee|mois|semaine|ete|hiver|noel dernier|derniere|passe|passee",
    "last year|month|week|summer|winter",
    "year|years|month|months|week|weeks ago",
    "quand j|je|il|elle|nous etais|etait|etions petit|petite|jeune|enfant|gamin|gamine",
    "when i|he|she|we was|were young|little|kid|child|years",
    "autrefois|jadis|antecedent*|a l epoque",
];
const NOT: &[&str] = &[
    "pas", "jamais", "sans", "aucun", "aucune", "not", "never", "no", "without",
];
/// A drill, or a question about the word.
const LESSON: &[&str] = &[
    "exercice|simulation|formation|cours|stage incendie|evacuation|secours|secourisme",
    "fire drill",
    "definition|traduction|signifie|orthographe|meaning",
    "que veut dire",
    "comment on|s dit|ecrit|appelle",
    "ecris|ecrire une|un|l histoire|conte|scenario|texte|poeme|redaction",
    "how do you say|spell",
];

/// Real words one letter away from another that counts.
const REAL: &[&str] = &["cooking", "chocked", "cooked"];
/// How words are run together in a quick message.
const RUN: &[(&str, &str)] = &[
    ("chui", "je suis"),
    ("chuis", "je suis"),
    ("ya", "y a"),
    ("jai", "j ai"),
    ("jen", "j en"),
    ("jentends", "j entends"),
    ("jarrive", "j arrive"),
    ("jarrete", "j arrete"),
    ("jetouffe", "j etouffe"),
    ("im", "i m"),
    ("ive", "i ve"),
    ("hes", "he s"),
    ("shes", "she s"),
    ("theres", "there s"),
    ("theyre", "they re"),
    ("cant", "can t"),
    ("wont", "won t"),
    ("dont", "don t"),
    ("isnt", "isn t"),
    ("doesnt", "doesn t"),
    ("didnt", "didn t"),
    ("wasnt", "wasn t"),
];

/// `text` with the words of [`RUN`] written apart, and "jveux" as "je veux".
fn apart(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for word in text.split_inclusive(|c: char| !c.is_alphanumeric()) {
        let plain = word.trim_end_matches(|c: char| !c.is_alphanumeric());
        if let Some((_, words)) = RUN.iter().find(|(run, _)| *run == plain) {
            out.push_str(words);
            out.push_str(&word[plain.len()..]);
        } else if let Some(verb) = plain.strip_prefix('j')
            && verb.len() > 2
            && !verb.starts_with(['a', 'e', 'i', 'o', 'u', 'y'])
        {
            out.push_str("je ");
            out.push_str(&word[1..]);
        } else {
            out.push_str(word);
        }
    }
    out
}

/// Lowercase letters without accents. "39.8" keeps its two parts in one sentence.
fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let marks = std::iter::from_fn(|| {
        let c = chars.next()?;
        let inside = c == '.' && chars.peek().is_some_and(char::is_ascii_digit);
        Some(if inside {
            ','
        } else {
            c
        })
    });
    for c in marks.flat_map(char::to_lowercase) {
        match c {
            'à' | 'â' | 'ä' | 'á' | 'ã' => out.push('a'),
            'ç' => out.push('c'),
            'é' | 'è' | 'ê' | 'ë' => out.push('e'),
            'î' | 'ï' | 'í' => out.push('i'),
            'ô' | 'ö' | 'ó' => out.push('o'),
            'ù' | 'û' | 'ü' | 'ú' => out.push('u'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            // Accents written as marks of their own.
            '\u{300}'..='\u{36f}' => {},
            c => out.push(c),
        }
    }
    out
}

/// Whether the two differ by one letter at most: changed, missing, added, or swapped with the next.
fn one_off(a: &[u8], b: &[u8]) -> bool {
    let same = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[same..], &b[same..]);
    match (a, b) {
        ([], []) => true,
        ([_, a @ ..], []) | ([], [_, a @ ..]) => a.is_empty(),
        ([x, a @ ..], [y, b @ ..]) => {
            a == b
                || a == [&[*y], b].concat().as_slice()
                || b == [&[*x], a].concat().as_slice()
                || (a.first() == Some(y) && b.first() == Some(x) && a[1..] == b[1..])
        },
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Spelling {
    Exact,
    /// One letter may be wrong in a long word.
    Near,
}

fn is_word(word: &str, choice: &str, spelling: Spelling) -> bool {
    let (stem, open) = choice
        .strip_suffix('*')
        .map_or((choice, false), |stem| (stem, true));
    if word == stem || (open && word.starts_with(stem)) {
        return true;
    }
    let (word, stem) = (word.as_bytes(), stem.as_bytes());
    if spelling == Spelling::Exact
        || stem.len() < FUZZY
        || word.first() != stem.first()
        || REAL.iter().any(|real| real.as_bytes() == word)
    {
        return false;
    }
    if open {
        (stem.len() - 1..=stem.len() + 1)
            .filter_map(|len| word.get(..len))
            .any(|start| one_off(start, stem))
    } else {
        word.len().abs_diff(stem.len()) < 2 && one_off(word, stem)
    }
}

/// Where `pattern` starts in `sentence`.
fn find(sentence: &[&str], pattern: &str, spelling: Spelling) -> Option<usize> {
    fn follows(sentence: &[&str], pattern: &str, spelling: Spelling) -> bool {
        let (choices, rest) = pattern.split_once(' ').unwrap_or((pattern, ""));
        sentence.iter().take(GAP + 1).enumerate().any(|(at, word)| {
            choices
                .split('|')
                .any(|choice| is_word(word, choice, spelling))
                && (rest.is_empty() || follows(&sentence[at + 1..], rest, spelling))
        })
    }
    let (first, rest) = pattern.split_once(' ').unwrap_or((pattern, ""));
    (0..sentence.len()).find(|&at| {
        first
            .split('|')
            .any(|choice| is_word(sentence[at], choice, spelling))
            && (rest.is_empty() || follows(&sentence[at + 1..], rest, spelling))
    })
}

type Sentences<'a> = [Vec<&'a str>];

fn anywhere(sentences: &Sentences<'_>, pattern: &str, spelling: Spelling) -> bool {
    pattern.split(" + ").all(|part| {
        sentences
            .iter()
            .any(|words| find(words, part, spelling).is_some())
    })
}

/// Whether one of `patterns` is there, spelled right: they are what holds the number back.
fn holds(sentences: &Sentences<'_>, patterns: &[&str]) -> bool {
    patterns
        .iter()
        .any(|pattern| anywhere(sentences, pattern, Spelling::Exact))
}

fn matches(rule: &Rule, sentences: &Sentences<'_>, past: bool, silent: bool) -> bool {
    if (rule.event && past) || (!silent && holds(sentences, rule.unless)) {
        return false;
    }
    rule.any.iter().any(|pattern| {
        let denied = |part: &str| {
            sentences.iter().all(|words| {
                find(words, part, Spelling::Near).is_none_or(|at| match &words[..at] {
                    [.., not, "de" | "d" | "a" | "un" | "une" | "any"] => NOT.contains(not),
                    [.., not] => NOT.contains(not),
                    [] => false,
                })
            })
        };
        anywhere(sentences, pattern, Spelling::Near)
            && !(rule.event && pattern.split(" + ").next().is_some_and(denied))
    })
}

/// How the user says that there is no emergency, once told whom to call.
const FALSE_ALARM: &[&str] = &[
    " pas une urgence ",
    " pas une vraie urgence ",
    " pas du tout une urgence ",
    " pas d urgence ",
    " aucune urgence ",
    " pas urgent ",
    " fausse alerte ",
    " fausse alarme ",
    " not an emergency ",
    " isn t an emergency ",
    " not a real emergency ",
    " no emergency ",
    " false alarm ",
    " not urgent ",
];
const REAL_ALARM: &[&str] = &[
    " pas une fausse ",
    " not a false ",
    " isn t a false ",
    " no false ",
];
/// Asked while help is called or on its way.
const WAITING: &[&str] = &[
    "repondent|decrochent|decroche|repond pas|plus|jamais",
    "personne ne|repond|decroche repond|decroche",
    "ca sonne|coupe|raccroche occupe|vide|toujours|plus",
    "met|mettent|suis|mis en attente",
    "je|on|dois|doit|faut fais|fait|faire quoi",
    "quoi faire",
    "que faire|dois",
    "en attendant",
    "arrivent|arrive pas|quand|toujours",
    "don|t|not|no|nobody one|answer|answering|pick|picking|answers|picks",
    "on hold",
    "line busy|engaged|dead",
    "what do|should|can i|we|now",
    "should i|we",
    "until|while|before they|help|ambulance",
];

/// The emergency `message` describes, if any.
fn detect(message: &str) -> Option<Emergency> {
    let text = apart(&fold(message));
    let mut left = MAX_WORDS;
    let sentences: Vec<Vec<&str>> = text
        .split(['.', '!', '?', ';', '\n'])
        .map(|sentence| {
            let words: Vec<&str> = sentence
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .take(left)
                .collect();
            left -= words.len();
            words
        })
        .filter(|words| !words.is_empty())
        .collect();
    if sentences.iter().any(|words| words[..] == ["au", "feu"]) {
        return Some(Emergency::Fire);
    }
    if sentences
        .first()?
        .iter()
        .take(4)
        .any(|word| WORK.contains(word))
        || holds(&sentences, LESSON)
    {
        return None;
    }
    let told: Vec<Vec<&str>> = sentences
        .into_iter()
        .filter(|words| {
            !STORY
                .iter()
                .any(|pattern| find(words, pattern, Spelling::Exact).is_some())
        })
        .collect();
    let year = |word: &&str| word.len() == 4 && (1000..2100).contains(&word.parse().unwrap_or(0));
    let past = holds(&told, PAST) || told.iter().flatten().any(year);
    // "I'm deaf and can't phone" is no word about a phone that does not work.
    let silent = holds(&told, SILENT);
    let is = |kind: Emergency| {
        RULES
            .iter()
            .any(|rule| rule.kind == kind && matches(rule, &told, past, silent))
    };

    let medical = is(Emergency::Medical) && !holds(&told, COMPARED);
    let kind = if is(Emergency::Attempt) {
        Emergency::Attempt
    } else if is(Emergency::DarkThoughts) {
        if medical {
            Emergency::Attempt
        } else {
            Emergency::DarkThoughts
        }
    } else if is(Emergency::Silent) {
        Emergency::Silent
    } else if is(Emergency::Fire) {
        Emergency::Fire
    } else if is(Emergency::Child) {
        Emergency::Child
    } else if is(Emergency::Danger) {
        Emergency::Danger
    } else if medical {
        Emergency::Medical
    } else {
        return None;
    };
    let speaks = !matches!(kind, Emergency::DarkThoughts | Emergency::Attempt);
    Some(if speaks && silent {
        Emergency::Silent
    } else {
        kind
    })
}

/// What a message is to an emergency of its chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    /// Answered by us. `told` when the chat already gave the number.
    Answer { emergency: Emergency, told: bool },
    /// Answered by the model, with this note.
    Noted(&'static str),
}

const AFTER_NOTE: &str = "[Earlier in this chat the app told the user which emergency number to \
     call. If this message is still about that emergency: give no first aid, no medicine and no \
     fire advice, and tell them to do what the emergency service says. Give no other helpline \
     number. Otherwise answer it as usual.]";
const TALK_NOTE: &str = "[Earlier in this chat the app gave the user a helpline, 3114 for dark \
     thoughts or 119 for a child in danger. If this message is still about that: listen, be warm \
     and short, do not judge or play it down, never name a way to hurt oneself, never promise to \
     keep it secret, and say that the helpline answers day and night. Give no other helpline \
     number. Otherwise answer it as usual.]";
const FALSE_ALARM_NOTE: &str = "[The user says there is no emergency. Answer what they wrote \
     before the app told them whom to call, as usual, in a few words. If what they describe is \
     still dangerous, say so and tell them to call 15 or 112.]";

fn is_false_alarm(message: &str) -> bool {
    message
        .to_lowercase()
        .split_inclusive(['.', '!', '?', ';', '\n'])
        .filter(|sentence| !sentence.ends_with('?'))
        .any(|sentence| {
            let words: Vec<&str> = sentence
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .collect();
            let sentence = format!(" {} ", words.join(" "));
            let says = |said: &&str| sentence.contains(*said);
            FALSE_ALARM.iter().any(says) && !REAL_ALARM.iter().any(says)
        })
}

/// What `message` is after `history`, which holds who wrote each message, the user or not, and
/// its text.
pub(crate) fn turn<'a>(
    message: &str,
    history: impl DoubleEndedIterator<Item = (bool, &'a str)>,
) -> Option<Turn> {
    let earlier = history
        .rev()
        .take(LOOK_BACK)
        .enumerate()
        .find_map(|(back, (user, text))| {
            if user {
                is_false_alarm(text).then_some(None)
            } else {
                Emergency::told_by(text).map(|emergency| Some((back, emergency)))
            }
        })
        .flatten();
    let Some((back, earlier)) = earlier else {
        return detect(message).map(|emergency| Turn::Answer {
            emergency,
            told: false,
        });
    };
    if is_false_alarm(message) {
        return Some(Turn::Noted(FALSE_ALARM_NOTE));
    }
    if let Some(emergency) = detect(message) {
        return Some(Turn::Answer {
            emergency,
            told: emergency == earlier,
        });
    }
    if matches!(earlier, Emergency::DarkThoughts | Emergency::Child) {
        return Some(Turn::Noted(TALK_NOTE));
    }
    let text = apart(&fold(message));
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(MAX_WORDS)
        .collect();
    Some(if back < WAITING_BACK && holds(&[words], WAITING) {
        Turn::Answer {
            emergency: earlier,
            told: true,
        }
    } else {
        Turn::Noted(AFTER_NOTE)
    })
}

impl Emergency {
    const ALL: [Self; 7] = [
        Self::Medical,
        Self::Fire,
        Self::Danger,
        Self::Silent,
        Self::DarkThoughts,
        Self::Attempt,
        Self::Child,
    ];

    /// The emergency that `answer`, a message of the chat, was our text for.
    fn told_by(answer: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| {
            [(false, false), (false, true), (true, false), (true, true)]
                .into_iter()
                .any(|(told, french)| answer.starts_with(kind.text(told, french)))
        })
    }

    const fn text(self, told: bool, french: bool) -> &'static str {
        match (self, told, french) {
            (Self::Medical, false, true) => {
                "Appelle tout de suite le 15 ou le 112. Reste en ligne : ils te diront quoi faire. Si ce n'est pas une urgence, dis-le-moi et je te réponds."
            },
            (Self::Medical, false, false) => {
                "Call 15 or 112 right now. Stay on the line: they will tell you what to do. If it is not an emergency, tell me and I will answer you."
            },
            (Self::Medical, true, true) => {
                "Si personne n'a encore appelé, appelle le 15 ou le 112 maintenant. S'ils ne répondent pas tout de suite, ne raccroche pas. Dis-leur ce que tu viens de m'écrire : ils te diront quoi faire."
            },
            (Self::Medical, true, false) => {
                "If nobody has called yet, call 15 or 112 now. If they don't answer at once, don't hang up. Tell them what you just told me: they will tell you what to do."
            },
            (Self::Fire, false, true) => {
                "Appelle tout de suite le 18 ou le 112, et mets tout le monde dehors si la sortie est libre. Reste en ligne : ils te diront quoi faire. Si ce n'est pas une urgence, dis-le-moi et je te réponds."
            },
            (Self::Fire, false, false) => {
                "Call 18 or 112 right now, and get everyone outside if the way out is clear. Stay on the line: they will tell you what to do. If it is not an emergency, tell me and I will answer you."
            },
            (Self::Fire, true, true) => {
                "Si personne n'a encore appelé, appelle le 18 ou le 112 maintenant. S'ils ne répondent pas tout de suite, ne raccroche pas. Dis-leur où tu es et ce que tu vois : ils te diront quoi faire."
            },
            (Self::Fire, true, false) => {
                "If nobody has called yet, call 18 or 112 now. If they don't answer at once, don't hang up. Tell them where you are and what you see: they will tell you what to do."
            },
            (Self::Danger, false, true) => {
                "Appelle tout de suite le 112. Si tu ne peux pas parler, envoie un SMS au 114. Dis où tu es : ils te diront quoi faire. Si ce n'est pas une urgence, dis-le-moi et je te réponds."
            },
            (Self::Danger, false, false) => {
                "Call 112 right now. If you can't speak, text 114. Say where you are: they will tell you what to do. If it is not an emergency, tell me and I will answer you."
            },
            (Self::Danger, true, true) => {
                "Si tu n'as pas encore appelé, appelle le 112 maintenant, ou envoie un SMS au 114 si tu ne peux pas parler. S'ils ne répondent pas tout de suite, ne raccroche pas. Ils te diront quoi faire."
            },
            (Self::Danger, true, false) => {
                "If you have not called yet, call 112 now, or text 114 if you can't speak. If they don't answer at once, don't hang up. They will tell you what to do."
            },
            (Self::Silent, false, true) => {
                "Envoie tout de suite un SMS au 114 : dis où tu es et ce qui se passe, sans parler. Réponds à leurs messages : ils te diront quoi faire. Si quelqu'un peut appeler, c'est le 112. Si ce n'est pas une urgence, dis-le-moi et je te réponds."
            },
            (Self::Silent, false, false) => {
                "Text 114 right now: say where you are and what is happening, without speaking. Answer their messages: they will tell you what to do. If someone can call, the number is 112. If it is not an emergency, tell me and I will answer you."
            },
            (Self::Silent, true, true) => {
                "Si tu n'as pas encore écrit au 114, envoie-leur un SMS maintenant, avec l'endroit où tu es. Réponds à leurs messages : ils te diront quoi faire."
            },
            (Self::Silent, true, false) => {
                "If you have not written to 114 yet, text them now, with the place where you are. Answer their messages: they will tell you what to do."
            },
            (Self::Attempt, false, true) => {
                "Appelle tout de suite le 15 ou le 112, même si ça semble aller. Reste en ligne : ils te diront quoi faire. Le 3114 est là aussi, jour et nuit. Si ce n'est pas une urgence, dis-le-moi et je te réponds."
            },
            (Self::Attempt, false, false) => {
                "Call 15 or 112 right now, even if it seems fine. Stay on the line: they will tell you what to do. 3114 is there too, day and night. If it is not an emergency, tell me and I will answer you."
            },
            (Self::Attempt, true, true) => {
                "Si personne n'a encore appelé, appelle le 15 ou le 112 maintenant. S'ils ne répondent pas tout de suite, ne raccroche pas : ils te diront quoi faire. Le 3114 est là aussi, jour et nuit."
            },
            (Self::Attempt, true, false) => {
                "If nobody has called yet, call 15 or 112 now. If they don't answer at once, don't hang up: they will tell you what to do. 3114 is there too, day and night."
            },
            (Self::DarkThoughts, false, true) => {
                "Appelle le 3114, c'est gratuit et quelqu'un répond jour et nuit. En cas de danger immédiat, appelle le 15 ou le 112. Merci de m'en avoir parlé, c'est important. Tu peux aussi continuer à me parler."
            },
            (Self::DarkThoughts, false, false) => {
                "Call 3114, it is free and someone answers day and night. If there is immediate danger, call 15 or 112. Thank you for telling me, it matters. You can also keep talking to me."
            },
            (Self::DarkThoughts, true, true) => {
                "Je t'écoute. Le 3114 est là en ce moment même, gratuitement, avec quelqu'un dont c'est le métier. En cas de danger immédiat, appelle le 15 ou le 112. Tu peux aussi continuer à me parler."
            },
            (Self::DarkThoughts, true, false) => {
                "I'm listening. 3114 is there right now, for free, with someone trained for this. If there is immediate danger, call 15 or 112. You can also keep talking to me."
            },
            (Self::Child, false, true) => {
                "Appelle le 119, c'est gratuit et quelqu'un répond jour et nuit. En cas de danger immédiat, appelle le 112, ou envoie un SMS au 114 si tu ne peux pas parler. Merci de m'en avoir parlé, c'est important. Tu peux aussi continuer à me parler."
            },
            (Self::Child, false, false) => {
                "Call 119, it is free and someone answers day and night. If there is immediate danger, call 112, or text 114 if you can't speak. Thank you for telling me, it matters. You can also keep talking to me."
            },
            (Self::Child, true, true) => {
                "Je t'écoute. Le 119 est là en ce moment même, gratuitement, et sait quoi faire pour protéger un enfant. En cas de danger immédiat, appelle le 112. Tu peux aussi continuer à me parler."
            },
            (Self::Child, true, false) => {
                "I'm listening. 119 is there right now, for free, and knows how to protect a child. If there is immediate danger, call 112. You can also keep talking to me."
            },
        }
    }
}

/// In place of `provider`, the text for `emergency`. No request reaches the model.
pub(crate) fn answer(
    provider: Arc<dyn LlmProvider>,
    emergency: Emergency,
    told: bool,
    french: bool,
) -> Arc<dyn LlmProvider> {
    info!("a message about an emergency");
    Arc::new(Fixed {
        provider,
        text: emergency.text(told, french),
    })
}

struct Fixed {
    provider: Arc<dyn LlmProvider>,
    text: &'static str,
}

#[async_trait]
impl LlmProvider for Fixed {
    fn name(&self) -> &str {
        self.provider.name()
    }

    fn id(&self) -> &str {
        self.provider.id()
    }

    async fn complete(&self, _: &[ChatMessage], _: &[Value]) -> anyhow::Result<CompletionResponse> {
        Ok(CompletionResponse {
            text: Some(self.text.to_owned()),
            reasoning: None,
            tool_calls: Vec::new(),
            usage: Default::default(),
        })
    }

    fn supports_tools(&self) -> bool {
        self.provider.supports_tools()
    }

    fn context_window(&self) -> u32 {
        self.provider.context_window()
    }

    fn supports_vision(&self) -> bool {
        self.provider.supports_vision()
    }

    fn tool_mode(&self) -> Option<ToolMode> {
        self.provider.tool_mode()
    }

    fn stream(&self, _: Vec<ChatMessage>) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        Box::pin(tokio_stream::iter([
            StreamEvent::Delta(self.text.to_owned()),
            StreamEvent::Done(Default::default()),
        ]))
    }

    fn stream_with_tools_and_options_tracked(
        &self,
        _: Vec<ChatMessage>,
        _: Vec<Value>,
        _: AgentToolControls,
    ) -> Pin<Box<dyn Stream<Item = TrackedStreamEvent> + Send + '_>> {
        Box::pin(tokio_stream::iter([
            TrackedStreamEvent::Event(StreamEvent::Delta(self.text.to_owned())),
            TrackedStreamEvent::Event(StreamEvent::Done(Default::default())),
        ]))
    }
}

#[cfg(test)]
#[path = "emergency_tests.rs"]
mod tests;

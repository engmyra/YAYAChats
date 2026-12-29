//! Plans made in a chat: one person proposes something for a day or time
//! ("amanhã vamos pra reunião?"), someone else agrees ("bora"), and the
//! pair becomes a [`Suggestion`] for the calendar. Read by rules, on this
//! computer: nothing leaves it.

use std::collections::HashMap;

use chrono::{NaiveDateTime, TimeDelta};
use natizap_protocol::ChatId;

use crate::when::{self, When};
use crate::words::{has_phrase, words};

/// How long a proposal waits for someone to agree.
const ANSWER_WITHIN: TimeDelta = TimeDelta::hours(12);
/// The most words an answer may have and still be read as agreeing: a
/// long message that happens to hold "ok" is about something else.
const SHORT_ANSWER: usize = 14;

/// Who said something in a chat.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Author {
    /// The account's own user.
    Me,
    /// Someone else, by their address.
    Them(ChatId),
}

/// A message, as the detector reads it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Said<'a> {
    /// The chat it was sent in.
    pub(crate) chat: &'a ChatId,
    /// Its WhatsApp id.
    pub(crate) id: &'a str,
    /// Who sent it.
    pub(crate) author: &'a Author,
    /// When it was sent, in local time.
    pub(crate) sent_at: NaiveDateTime,
    /// What it says: its text or caption.
    pub(crate) text: &'a str,
}

/// A plan agreed in a chat, to offer for the calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// The chat the plan was made in.
    pub chat: ChatId,
    /// What it is: "Reunião", "Almoço", or the proposal's own words.
    pub title: String,
    /// When it happens.
    pub when: When,
    /// The people who made the plan, the user left out.
    pub people: Vec<ChatId>,
    /// The ids of the proposal and of the answer agreeing to it.
    pub proposal: String,
    pub agreement: String,
}

/// A proposal waiting for an answer.
#[derive(Debug, Clone)]
struct Proposal {
    id: String,
    author: Author,
    title: String,
    when: When,
    sent_at: NaiveDateTime,
}

/// Follows chats message by message for plans being agreed.
#[derive(Debug, Default)]
pub(crate) struct Detector {
    /// The latest proposal in each chat still waiting for an answer.
    waiting: HashMap<ChatId, Proposal>,
}

impl Detector {
    /// Reads `said`, the next message in its chat; returns the plan it
    /// agrees to, when it does.
    pub(crate) fn hear(&mut self, said: Said<'_>) -> Option<Suggestion> {
        let words = words(said.text);
        if let Some(proposal) = self.waiting.get(said.chat)
            && proposal.author != *said.author
            && said.sent_at >= proposal.sent_at
            && said.sent_at - proposal.sent_at <= ANSWER_WITHIN
        {
            match answer(said.text, &words) {
                Answer::Agrees => {
                    let proposal = self.waiting.remove(said.chat)?;
                    let when = proposal.when.amended(when::read(&words, said.sent_at));
                    let people = [&proposal.author, said.author]
                        .into_iter()
                        .filter_map(|author| match author {
                            Author::Them(person) => Some(person.clone()),
                            Author::Me => None,
                        })
                        .collect();
                    return Some(Suggestion {
                        chat: said.chat.clone(),
                        title: proposal.title,
                        when,
                        people,
                        proposal: proposal.id,
                        agreement: said.id.to_owned(),
                    });
                }
                Answer::Refuses => {
                    self.waiting.remove(said.chat);
                    return None;
                }
                Answer::Other => {}
            }
        }
        if let Some(when) = proposes(said.text, &words, said.sent_at) {
            self.waiting.insert(
                said.chat.clone(),
                Proposal {
                    id: said.id.to_owned(),
                    author: said.author.clone(),
                    title: title(said.text, &words),
                    when,
                    sent_at: said.sent_at,
                },
            );
        }
        None
    }
}

/// When `text` proposes a plan: it names a day or time, and asks or uses
/// a word plans are made with.
fn proposes(text: &str, words: &[String], sent_at: NaiveDateTime) -> Option<When> {
    let said = when::read(words, sent_at);
    if !said.any() {
        return None;
    }
    let plans = text.contains('?')
        || words
            .iter()
            .any(|word| PLAN_WORDS.contains(&word.as_str()) || activity(word).is_some())
        || has_phrase(words, &["let", "s"]);
    let when = said.resolve(sent_at)?;
    // Plans are for later, not for what already happened today.
    (plans && when.start() >= sent_at.date().and_time(chrono::NaiveTime::MIN)).then_some(when)
}

const PLAN_WORDS: &[&str] = &[
    "vamos",
    "vamo",
    "bora",
    "marcar",
    "marcamos",
    "marca",
    "combinar",
    "combinamos",
    "encontrar",
    "nos",
    "podemos",
    "pode",
    "consegue",
    "rola",
    "lets",
    "meet",
    "schedule",
    "shall",
    "can",
    "could",
    "want",
];

/// How an answer takes a proposal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Agrees,
    Refuses,
    Other,
}

fn answer(text: &str, words: &[String]) -> Answer {
    // "no" is also Portuguese for "in the": only leading off is it a no.
    let refuses = words.iter().any(|word| REFUSALS.contains(&word.as_str()))
        || words.first().is_some_and(|word| word == "no")
        || has_phrase(words, &["can", "t"])
        || has_phrase(words, &["won", "t"]);
    if refuses {
        return Answer::Refuses;
    }
    let short = words.len() <= SHORT_ANSWER;
    let agrees = AGREEING_EMOJI.iter().any(|emoji| text.contains(emoji))
        || words.iter().any(|word| AGREEMENTS.contains(&word.as_str()))
        || AGREEING_PHRASES
            .iter()
            .any(|phrase| has_phrase(words, phrase));
    if short && agrees {
        Answer::Agrees
    } else {
        Answer::Other
    }
}

const REFUSALS: &[&str] = &[
    "nao",
    "nn",
    "talvez",
    "impossivel",
    "infelizmente",
    "ocupado",
    "ocupada",
    "nope",
    "cant",
    "cannot",
    "maybe",
    "busy",
    "unfortunately",
];

const AGREEMENTS: &[&str] = &[
    "bora",
    "boraa",
    "fechado",
    "fechou",
    "combinado",
    "beleza",
    "blz",
    "show",
    "ok",
    "okay",
    "okk",
    "sim",
    "ss",
    "claro",
    "vamos",
    "vamo",
    "partiu",
    "confirmado",
    "confirmo",
    "perfeito",
    "otimo",
    "top",
    "demorou",
    "firmeza",
    "certo",
    "pode",
    "yes",
    "yeah",
    "yep",
    "sure",
    "deal",
    "great",
    "perfect",
    "definitely",
    "absolutely",
    "agreed",
];

const AGREEING_PHRASES: &[&[&str]] = &[
    &["to", "dentro"],
    &["pode", "ser"],
    &["sounds", "good"],
    &["count", "me", "in"],
    &["i", "m", "in"],
    &["works", "for", "me"],
];

const AGREEING_EMOJI: &[&str] = &["👍", "👌", "✅", "🤝", "🙌"];

/// What the plan is: the activity the proposal names, or its own words.
fn title(text: &str, words: &[String]) -> String {
    if let Some(activity) = words.iter().find_map(|word| activity(word)) {
        return activity.to_owned();
    }
    let text = text.trim().trim_end_matches(['?', '!', '.']).trim();
    let mut title: String = text.chars().take(TITLE_LENGTH).collect();
    if text.chars().count() > TITLE_LENGTH {
        // Never cut through a mention (fix422): `@<digits>` cut at
        // the limit stored a prefix no resolver could name, and
        // the calendar showed the raw code. Finish the mention.
        let rest: String = text.chars().skip(TITLE_LENGTH).collect();
        if title
            .rsplit('@')
            .next()
            .is_some_and(|tail| !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()))
        {
            title.extend(rest.chars().take_while(char::is_ascii_digit));
        }
        title.push('…');
    }
    title
}

/// The longest title taken from a proposal's own words.
const TITLE_LENGTH: usize = 60;

/// The activity `word` names, as a calendar shows it.
fn activity(word: &str) -> Option<&'static str> {
    Some(match word {
        "reuniao" | "reunir" => "Reunião",
        "almoco" | "almocar" => "Almoço",
        "jantar" => "Jantar",
        "cafe" => "Café",
        "cinema" => "Cinema",
        "festa" => "Festa",
        "aniversario" | "niver" => "Aniversário",
        "medico" | "medica" => "Médico",
        "dentista" => "Dentista",
        "consulta" => "Consulta",
        "academia" | "treino" | "treinar" => "Treino",
        "call" | "chamada" | "ligacao" => "Call",
        "entrevista" => "Entrevista",
        "aula" => "Aula",
        "prova" => "Prova",
        "viagem" => "Viagem",
        "churrasco" => "Churrasco",
        "praia" => "Praia",
        "futebol" | "pelada" => "Futebol",
        "encontro" => "Encontro",
        "meeting" => "Meeting",
        "lunch" => "Lunch",
        "dinner" => "Dinner",
        "coffee" => "Coffee",
        "party" => "Party",
        "movie" | "movies" => "Movie",
        "interview" => "Interview",
        "class" => "Class",
        "trip" => "Trip",
        "appointment" => "Appointment",
        "doctor" => "Doctor",
        "gym" | "workout" => "Workout",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    struct Talk {
        detector: Detector,
        chat: ChatId,
        ana: Author,
        bia: Author,
        next: u32,
    }

    impl Talk {
        fn new() -> Self {
            Self {
                detector: Detector::default(),
                chat: ChatId::new("group@g.us"),
                ana: Author::Them(ChatId::new("ana@lid")),
                bia: Author::Them(ChatId::new("bia@lid")),
                next: 0,
            }
        }

        /// `author` says `text` at `minute` past 10:00 on Tue 1 Dec 2026.
        fn say(&mut self, author: &Author, minute: u32, text: &str) -> Option<Suggestion> {
            self.next += 1;
            let id = self.next.to_string();
            let sent_at = NaiveDate::from_ymd_opt(2026, 12, 1)
                .and_then(|date| date.and_hms_opt(10 + minute / 60, minute % 60, 0))
                .unwrap_or_default();
            self.detector.hear(Said {
                chat: &self.chat,
                id: &id,
                author,
                sent_at,
                text,
            })
        }
    }

    fn date(text: &str) -> Option<NaiveDate> {
        text.parse().ok()
    }

    #[test]
    fn a_title_never_cuts_through_a_mention() {
        // fix422: the 60-char cut landed inside the mention and
        // stored a prefix no resolver could name.
        let text = "Tomorrow's plan for the rollout team at the site T3048 @75595853598825 please";
        let words = words(text);
        assert!(title(text, &words).contains("@75595853598825"));
    }

    #[test]
    fn a_proposal_agreed_by_someone_else_is_suggested() {
        let mut chat = Talk::new();
        let (ana, bia) = (chat.ana.clone(), chat.bia.clone());
        assert_eq!(chat.say(&ana, 0, "Amanhã vamos pra reunião às 15h?"), None);
        let suggestion = chat.say(&bia, 2, "bora!");
        let suggestion = suggestion.as_ref();
        assert_eq!(suggestion.map(|s| s.title.as_str()), Some("Reunião"));
        assert_eq!(suggestion.map(|s| s.when.date), date("2026-12-02"));
        assert_eq!(
            suggestion.and_then(|s| s.when.time).map(|t| t.to_string()),
            Some("15:00:00".to_owned())
        );
        assert_eq!(suggestion.map(|s| s.people.len()), Some(2));
        assert_eq!(
            suggestion.map(|s| (s.proposal.as_str(), s.agreement.as_str())),
            Some(("1", "2"))
        );
    }

    #[test]
    fn the_user_counts_but_is_not_listed() {
        let mut chat = Talk::new();
        let ana = chat.ana.clone();
        chat.say(&Author::Me, 0, "let's have lunch tomorrow at noon");
        let suggestion = chat.say(&ana, 5, "sounds good 👍");
        assert_eq!(suggestion.as_ref().map(|s| s.title.as_str()), Some("Lunch"));
        assert_eq!(
            suggestion.map(|s| s.people),
            Some(vec![ChatId::new("ana@lid")])
        );
    }

    #[test]
    fn an_answer_can_move_the_time() {
        let mut chat = Talk::new();
        let (ana, bia) = (chat.ana.clone(), chat.bia.clone());
        chat.say(&ana, 0, "sexta almoço meio dia?");
        let suggestion = chat.say(&bia, 1, "fechado, mas 13h");
        assert_eq!(suggestion.as_ref().map(|s| s.when.date), date("2026-12-04"));
        assert_eq!(
            suggestion.and_then(|s| s.when.time).map(|t| t.to_string()),
            Some("13:00:00".to_owned())
        );
    }

    #[test]
    fn refusals_own_agreement_and_late_answers_suggest_nothing() {
        let mut chat = Talk::new();
        let (ana, bia) = (chat.ana.clone(), chat.bia.clone());
        chat.say(&ana, 0, "amanhã cinema?");
        assert_eq!(chat.say(&bia, 1, "não posso, ok?"), None);
        assert_eq!(
            chat.say(&bia, 2, "ok"),
            None,
            "the refusal ended the proposal"
        );

        chat.say(&ana, 3, "amanhã cinema?");
        assert_eq!(
            chat.say(&ana, 4, "bora"),
            None,
            "the proposer agreeing alone"
        );

        chat.say(&ana, 5, "amanhã cinema?");
        assert_eq!(
            chat.say(&bia, 5 + 13 * 60, "bora"),
            None,
            "answered too late"
        );
    }

    #[test]
    fn talk_without_a_day_or_a_question_is_not_a_proposal() {
        let mut chat = Talk::new();
        let (ana, bia) = (chat.ana.clone(), chat.bia.clone());
        chat.say(&ana, 0, "a reunião foi ótima");
        assert_eq!(chat.say(&bia, 1, "show"), None);
        chat.say(&ana, 2, "amanhã eu trabalho cedo");
        assert_eq!(chat.say(&bia, 3, "ok"), None);
    }

    #[test]
    fn a_long_message_holding_ok_is_not_agreeing() {
        let mut chat = Talk::new();
        let (ana, bia) = (chat.ana.clone(), chat.bia.clone());
        chat.say(&ana, 0, "reunião amanhã 9h?");
        let long = "ok então deixa eu ver aqui com o pessoal do trabalho se alguém consegue cobrir meu turno de manhã";
        assert_eq!(chat.say(&bia, 1, long), None);
    }
}

//! What the pages say, in each language.
//!
//! A language is a value of [`Texts`]: adding a text means adding a field,
//! and the compiler then asks for it in every language.

/// The languages the pages exist in. The first is the one served to someone
/// whose browser asks for none of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    English,
    French,
}

pub struct Texts {
    pub sign_in_title: &'static str,
    pub sign_in_lead: &'static str,
    pub sign_in_action: &'static str,
    /// Given the name of the brig·id server.
    pub sign_in_note: fn(&str) -> String,

    pub identities_title: &'static str,
    pub identities_lead: &'static str,
    /// Said instead of the lead when the server shows one identity at a time.
    pub identities_one_only: &'static str,
    /// The name shown for an identity whose name the server did not give.
    pub identity_unnamed: &'static str,
    pub sign_out: &'static str,

    pub problem_title: &'static str,
    pub problem_cancelled: &'static str,
    pub problem_expired: &'static str,
    pub problem_server: &'static str,
    pub try_again: &'static str,

    pub not_found_title: &'static str,
    pub not_found_text: &'static str,
    pub back_home: &'static str,
}

const ENGLISH: Texts = Texts {
    sign_in_title: "Sign in to Lévrier",
    sign_in_lead: "Lévrier uses your brig·id account. There, you choose which of your identities it sees.",
    sign_in_action: "Sign in with brig·id",
    sign_in_note: |server| format!("You will go to {server}, then come back here."),

    identities_title: "Your identities",
    identities_lead: "The ones you chose to show to Lévrier.",
    identities_one_only: "Your brig·id server shows Lévrier one identity at a time, without its name.",
    identity_unnamed: "Identity",
    sign_out: "Sign out",

    problem_title: "Sign-in did not complete",
    problem_cancelled: "The sign-in was cancelled. Nothing was shared.",
    problem_expired: "This sign-in took too long, or started in another browser.",
    problem_server: "The brig·id server did not answer as expected. Try again in a moment.",
    try_again: "Try again",

    not_found_title: "Page not found",
    not_found_text: "There is nothing at this address.",
    back_home: "Back to Lévrier",
};

const FRENCH: Texts = Texts {
    sign_in_title: "Se connecter à Lévrier",
    sign_in_lead: "Lévrier utilise votre compte brig·id. C’est là que vous choisissez lesquelles de vos identités il voit.",
    sign_in_action: "Se connecter avec brig·id",
    sign_in_note: |server| format!("Vous irez sur {server}, puis reviendrez ici."),

    identities_title: "Vos identités",
    identities_lead: "Celles que vous avez choisi de montrer à Lévrier.",
    identities_one_only: "Votre serveur brig·id montre à Lévrier une identité à la fois, sans son nom.",
    identity_unnamed: "Identité",
    sign_out: "Se déconnecter",

    problem_title: "La connexion n’a pas abouti",
    problem_cancelled: "La connexion a été annulée. Rien n’a été partagé.",
    problem_expired: "Cette connexion a pris trop de temps, ou a commencé dans un autre navigateur.",
    problem_server: "Le serveur brig·id n’a pas répondu comme prévu. Réessayez dans un instant.",
    try_again: "Réessayer",

    not_found_title: "Page introuvable",
    not_found_text: "Il n’y a rien à cette adresse.",
    back_home: "Revenir à Lévrier",
};

impl Language {
    pub const ALL: [Self; 2] = [Self::English, Self::French];

    /// The language as HTML and HTTP name it.
    #[must_use]
    pub fn tag(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::French => "fr",
        }
    }

    #[must_use]
    pub fn texts(self) -> &'static Texts {
        match self {
            Self::English => &ENGLISH,
            Self::French => &FRENCH,
        }
    }

    /// The language to answer in, from the `Accept-Language` header of a
    /// request: the one the browser prefers among those the pages exist in.
    #[must_use]
    pub fn preferred(accept_language: Option<&str>) -> Self {
        let mut best: Option<(f32, Self)> = None;
        for entry in accept_language.unwrap_or_default().split(',') {
            let mut parts = entry.split(';');
            let range = parts.next().unwrap_or_default().trim().to_ascii_lowercase();
            let weight = parts
                .find_map(|part| part.trim().strip_prefix("q="))
                .map_or(Some(1.0), |q| q.parse::<f32>().ok());
            let Some(weight) = weight.filter(|weight| *weight > 0.0) else {
                continue;
            };
            // `fr-CA` is French here; `*` is whatever comes first.
            let primary = range.split('-').next().unwrap_or_default();
            let language = Self::ALL
                .into_iter()
                .find(|language| primary == language.tag() || primary == "*");
            if let Some(language) = language {
                // On a tie the browser's own order decides: the first stays.
                if best.is_none_or(|(kept, _)| weight > kept) {
                    best = Some((weight, language));
                }
            }
        }
        best.map_or(Self::ALL[0], |(_, language)| language)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_in_the_language_the_browser_prefers() {
        use Language::{English, French};
        for (header, expected) in [
            (None, English),
            (Some(""), English),
            (Some("fr"), French),
            (Some("fr-CA,fr;q=0.9,en;q=0.8"), French),
            (Some("en-GB,en;q=0.9,fr;q=0.8"), English),
            (Some("de,fr;q=0.5,en;q=0.4"), French),
            (Some("de, es;q=0.9"), English),
            (Some("fr;q=0.3, en;q=0.7"), English),
            (Some("fr;q=0, *;q=0.1"), English),
            (Some("FR"), French),
            (Some("fr;q=abc, en"), English),
        ] {
            assert_eq!(Language::preferred(header), expected, "{header:?}");
        }
    }

    #[test]
    fn every_language_names_the_server_in_its_note() {
        for language in Language::ALL {
            let note = (language.texts().sign_in_note)("id.example");
            assert!(note.contains("id.example"), "{note}");
        }
    }
}

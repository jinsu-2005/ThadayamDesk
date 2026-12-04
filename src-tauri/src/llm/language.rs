//! Bilingual language detection (English, Tamil, and mixed Tamil/English "Tanglish")
//! satisfying FR-7.2 (respond in the language used by the Investigating Officer).

use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SupportedLanguage {
    #[serde(rename = "en")]
    En,
    #[serde(rename = "ta")]
    Ta,
    #[serde(rename = "ta-en")]
    TaEn,
}

impl SupportedLanguage {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ta => "ta",
            Self::TaEn => "ta-en",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim().to_ascii_lowercase().as_str() {
            "en" | "english" => Some(Self::En),
            "ta" | "tamil" => Some(Self::Ta),
            "ta-en" | "ta_en" | "tanglish" | "bilingual" => Some(Self::TaEn),
            _ => None,
        }
    }
}

impl std::fmt::Display for SupportedLanguage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Romanized Tamil (Tanglish) investigative and conversational lexicon.
static TANGLISH_WORDS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    [
        "kaattu",
        "kaatu",
        "kattu",
        "kaattunga",
        "kaatunga",
        "kaamikkum",
        "kaami",
        "iravu",
        "iravil",
        "panam",
        "panathai",
        "enakku",
        "enaku",
        "eppo",
        "eppothu",
        "eppodhu",
        "yaaru",
        "yaru",
        "yaar",
        "enna",
        "ennadhu",
        "adutha",
        "aduthu",
        "aduththu",
        "sollu",
        "sollunga",
        "paar",
        "paaru",
        "paarunga",
        "vazhakku",
        "valakku",
        "kadantha",
        "kadandha",
        "maatham",
        "madham",
        "maasam",
        "masam",
        "athe",
        "adhe",
        "andha",
        "antha",
        "indha",
        "intha",
        "sattam",
        "satta",
        "pirivu",
        "pirivugal",
        "thayari",
        "thayarikkavum",
        "anuppu",
        "anuppunga",
        "vanki",
        "vangi",
        "surukkam",
        "sandhegam",
        "sandegam",
        "thodarbu",
        "thodarpu",
        "evvalavu",
        "evalavu",
        "irukka",
        "irukku",
        "irukkum",
        "illa",
        "illai",
        "thedu",
        "thedunga",
        "venum",
        "vendum",
        "panna",
        "pannunga",
        "kudunga",
        "kodunga",
        "theriyuma",
        "paththi",
        "pathi",
        "kurithu",
        "neram",
        "kaalai",
        "maalai",
        "munbu",
        "pinbu",
        "ellam",
        "ella",
        "nadanthuchu",
        "nadandhadhu",
        "nadanthathu",
        "ennai",
        "ennirku",
        "azaippu",
        "azhaippu",
        "azhaippugal",
        "nambar",
        "seiyya",
        "seyya",
    ]
    .into_iter()
    .collect()
});

/// Common English investigative/conversational prose words used to distinguish
/// mixed Tamil/English ("ta-en") from pure Tamil containing proper nouns or acronyms
/// (e.g., "Airtel-க்கு நோட்டீஸ் தயாரி" or "9876543210-இன் CDR அழைப்புகளைக் காட்டு").
static ENGLISH_PROSE_WORDS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    [
        "show",
        "list",
        "find",
        "get",
        "give",
        "tell",
        "what",
        "who",
        "when",
        "where",
        "which",
        "how",
        "why",
        "and",
        "the",
        "for",
        "from",
        "with",
        "about",
        "between",
        "same",
        "number",
        "last",
        "month",
        "next",
        "step",
        "steps",
        "suggest",
        "summary",
        "summarize",
        "summarise",
        "case",
        "call",
        "calls",
        "night",
        "late",
        "bank",
        "transaction",
        "transactions",
        "transfer",
        "transfers",
        "account",
        "money",
        "legal",
        "section",
        "sections",
        "applicable",
        "law",
        "generate",
        "prepare",
        "draft",
        "create",
        "notice",
        "letter",
        "email",
        "report",
        "pattern",
        "patterns",
        "suspicious",
        "cross",
        "linked",
        "contact",
        "contacts",
        "frequent",
        "top",
        "records",
        "record",
        "details",
        "subscriber",
        "profile",
        "suspect",
        "please",
        "check",
        "verify",
        "all",
        "any",
        "this",
        "that",
        "these",
        "those",
        "there",
        "have",
        "has",
        "are",
        "is",
        "was",
        "were",
    ]
    .into_iter()
    .collect()
});

/// Returns true if a Unicode scalar value lies inside the Tamil Unicode block `U+0B80..=U+0BFF`.
#[inline]
pub fn is_tamil_char(ch: char) -> bool {
    ('\u{0B80}'..='\u{0BFF}').contains(&ch)
}

/// Detects the query language (`en`, `ta`, or `ta-en`) from the text and optional preference.
///
/// Rules:
/// - Tamil Unicode characters (`U+0B80..=U+0BFF`) combined with English prose words -> `TaEn`
/// - Tamil Unicode characters without English prose words (acronyms/brand names like `Airtel`, `CDR`, `UPI` allowed) -> `Ta`
/// - Romanized Tamil (Tanglish) words (e.g. `kaattu`, `iravu`, `panam`, `enakku`, `eppo`, `yaaru`) or Tamil-suffixed English tokens (e.g. `airtel-ku`, `bank-la`) -> `TaEn`
/// - Pure English/Latin text -> `En`
/// - Ambiguous/numeric-only input (e.g. just `"9876543210"`) -> honors `preferred_language` if valid, else `En`.
pub fn detect_language(text: &str, preferred_language: Option<&str>) -> SupportedLanguage {
    let tamil_char_count = text.chars().filter(|&c| is_tamil_char(c)).count();

    let mut tanglish_hits = 0usize;
    let mut english_prose_hits = 0usize;
    let mut latin_word_count = 0usize;

    for raw_token in text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                ',' | '.' | '?' | '!' | ';' | ':' | '(' | ')' | '[' | ']' | '"' | '\'' | '/'
            )
    }) {
        let token = raw_token.trim();
        if token.is_empty() {
            continue;
        }

        // Handle hyphenated mixed forms like "Airtel-க்கு" or "airtel-ku" or "bank-la"
        if let Some((left, right)) = token.split_once('-') {
            let left_lower = left.to_ascii_lowercase();
            let right_lower = right.to_ascii_lowercase();
            let right_has_tamil = right.chars().any(is_tamil_char);
            if right_has_tamil {
                // Only count as mixed English+Tamil prose if the left side is an English prose word
                if ENGLISH_PROSE_WORDS.contains(left_lower.as_str()) {
                    english_prose_hits += 1;
                }
                continue;
            }
            if !left_lower.is_empty()
                && left_lower.chars().all(|c| c.is_ascii_alphabetic())
                && matches!(
                    right_lower.as_str(),
                    "ku" | "kku" | "la" | "oda" | "gal" | "kaga" | "kitta" | "irundhu"
                )
            {
                tanglish_hits += 1;
                latin_word_count += 1;
                continue;
            }
        }

        // Pure Latin word inspection
        if token.chars().all(|c| c.is_ascii_alphabetic() || c == '-')
            && token.chars().any(|c| c.is_ascii_alphabetic())
        {
            let lower = token.to_ascii_lowercase();
            latin_word_count += 1;

            if TANGLISH_WORDS.contains(lower.as_str()) {
                tanglish_hits += 1;
            } else if ENGLISH_PROSE_WORDS.contains(lower.as_str()) {
                english_prose_hits += 1;
            }
        }
    }

    if tamil_char_count > 0 {
        // Presence of explicit English prose words alongside Tamil script -> mixed ta-en
        if english_prose_hits > 0 || tanglish_hits > 0 {
            return SupportedLanguage::TaEn;
        }
        return SupportedLanguage::Ta;
    }

    if tanglish_hits > 0 {
        return SupportedLanguage::TaEn;
    }

    if latin_word_count > 0 {
        return SupportedLanguage::En;
    }

    // Ambiguous (e.g., digits/punctuation only): defer to explicit preference if provided
    preferred_language
        .and_then(SupportedLanguage::from_code)
        .unwrap_or(SupportedLanguage::En)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_english() {
        assert_eq!(
            detect_language("Show all night calls for 9876543210", None),
            SupportedLanguage::En
        );
    }

    #[test]
    fn detects_pure_tamil_with_telecom_acronyms() {
        assert_eq!(
            detect_language("வழக்கு சுருக்கம் காட்டு", None),
            SupportedLanguage::Ta
        );
        assert_eq!(
            detect_language("Airtel-க்கு நோட்டீஸ் தயாரி", None),
            SupportedLanguage::Ta
        );
        assert_eq!(
            detect_language("அதே எண்ணிற்கு கடந்த மாதம்?", None),
            SupportedLanguage::Ta
        );
    }

    #[test]
    fn detects_mixed_tanglish_and_bilingual() {
        assert_eq!(
            detect_language("Enakku iravu calls kaattu", None),
            SupportedLanguage::TaEn
        );
        assert_eq!(
            detect_language("Panam eppo transfer nadanthuchu yaaru anuppina", None),
            SupportedLanguage::TaEn
        );
        assert_eq!(
            detect_language("Show night calls மற்றும் bank transactions", None),
            SupportedLanguage::TaEn
        );
    }

    #[test]
    fn ambiguous_numeric_input_uses_preferred_language() {
        assert_eq!(
            detect_language("9876543210", Some("ta")),
            SupportedLanguage::Ta
        );
        assert_eq!(detect_language("9876543210", None), SupportedLanguage::En);
    }
}

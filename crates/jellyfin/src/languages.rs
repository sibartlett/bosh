//! Languages as Jellyfin names them (`/Localization/Cultures`, and the
//! audio and subtitle languages to filter by): the languages with an
//! ISO 639-1 code that apps offer for audio and subtitles, each with its
//! English name and its ISO 639-2 codes, bibliographic first, as
//! Jellyfin's own list has them.

use axum::Json;
use serde::Serialize;

use crate::Caller;

/// A language: its English name, ISO 639-1 code, and ISO 639-2
/// bibliographic and terminology codes (the same for most).
type Language = (&'static str, &'static str, &'static str, &'static str);

/// By name.
const LANGUAGES: &[Language] = &[
    ("Afrikaans", "af", "afr", "afr"),
    ("Albanian", "sq", "alb", "sqi"),
    ("Amharic", "am", "amh", "amh"),
    ("Arabic", "ar", "ara", "ara"),
    ("Armenian", "hy", "arm", "hye"),
    ("Assamese", "as", "asm", "asm"),
    ("Azerbaijani", "az", "aze", "aze"),
    ("Bashkir", "ba", "bak", "bak"),
    ("Basque", "eu", "baq", "eus"),
    ("Belarusian", "be", "bel", "bel"),
    ("Bengali", "bn", "ben", "ben"),
    ("Bosnian", "bs", "bos", "bos"),
    ("Breton", "br", "bre", "bre"),
    ("Bulgarian", "bg", "bul", "bul"),
    ("Burmese", "my", "bur", "mya"),
    ("Catalan", "ca", "cat", "cat"),
    ("Chechen", "ce", "che", "che"),
    ("Chinese", "zh", "chi", "zho"),
    ("Corsican", "co", "cos", "cos"),
    ("Croatian", "hr", "hrv", "hrv"),
    ("Czech", "cs", "cze", "ces"),
    ("Danish", "da", "dan", "dan"),
    ("Dutch", "nl", "dut", "nld"),
    ("English", "en", "eng", "eng"),
    ("Esperanto", "eo", "epo", "epo"),
    ("Estonian", "et", "est", "est"),
    ("Faroese", "fo", "fao", "fao"),
    ("Finnish", "fi", "fin", "fin"),
    ("French", "fr", "fre", "fra"),
    ("Galician", "gl", "glg", "glg"),
    ("Georgian", "ka", "geo", "kat"),
    ("German", "de", "ger", "deu"),
    ("Greek", "el", "gre", "ell"),
    ("Gujarati", "gu", "guj", "guj"),
    ("Haitian Creole", "ht", "hat", "hat"),
    ("Hausa", "ha", "hau", "hau"),
    ("Hebrew", "he", "heb", "heb"),
    ("Hindi", "hi", "hin", "hin"),
    ("Hungarian", "hu", "hun", "hun"),
    ("Icelandic", "is", "ice", "isl"),
    ("Igbo", "ig", "ibo", "ibo"),
    ("Indonesian", "id", "ind", "ind"),
    ("Irish", "ga", "gle", "gle"),
    ("Italian", "it", "ita", "ita"),
    ("Japanese", "ja", "jpn", "jpn"),
    ("Javanese", "jv", "jav", "jav"),
    ("Kannada", "kn", "kan", "kan"),
    ("Kazakh", "kk", "kaz", "kaz"),
    ("Khmer", "km", "khm", "khm"),
    ("Kinyarwanda", "rw", "kin", "kin"),
    ("Korean", "ko", "kor", "kor"),
    ("Kurdish", "ku", "kur", "kur"),
    ("Kyrgyz", "ky", "kir", "kir"),
    ("Lao", "lo", "lao", "lao"),
    ("Latin", "la", "lat", "lat"),
    ("Latvian", "lv", "lav", "lav"),
    ("Lithuanian", "lt", "lit", "lit"),
    ("Luxembourgish", "lb", "ltz", "ltz"),
    ("Macedonian", "mk", "mac", "mkd"),
    ("Malagasy", "mg", "mlg", "mlg"),
    ("Malay", "ms", "may", "msa"),
    ("Malayalam", "ml", "mal", "mal"),
    ("Maltese", "mt", "mlt", "mlt"),
    ("Maori", "mi", "mao", "mri"),
    ("Marathi", "mr", "mar", "mar"),
    ("Mongolian", "mn", "mon", "mon"),
    ("Nepali", "ne", "nep", "nep"),
    ("Norwegian", "no", "nor", "nor"),
    ("Norwegian Bokmål", "nb", "nob", "nob"),
    ("Norwegian Nynorsk", "nn", "nno", "nno"),
    ("Occitan", "oc", "oci", "oci"),
    ("Odia", "or", "ori", "ori"),
    ("Oromo", "om", "orm", "orm"),
    ("Pashto", "ps", "pus", "pus"),
    ("Persian", "fa", "per", "fas"),
    ("Polish", "pl", "pol", "pol"),
    ("Portuguese", "pt", "por", "por"),
    ("Punjabi", "pa", "pan", "pan"),
    ("Romanian", "ro", "rum", "ron"),
    ("Russian", "ru", "rus", "rus"),
    ("Samoan", "sm", "smo", "smo"),
    ("Scottish Gaelic", "gd", "gla", "gla"),
    ("Serbian", "sr", "srp", "srp"),
    ("Shona", "sn", "sna", "sna"),
    ("Sindhi", "sd", "snd", "snd"),
    ("Sinhala", "si", "sin", "sin"),
    ("Slovak", "sk", "slo", "slk"),
    ("Slovenian", "sl", "slv", "slv"),
    ("Somali", "so", "som", "som"),
    ("Spanish", "es", "spa", "spa"),
    ("Sundanese", "su", "sun", "sun"),
    ("Swahili", "sw", "swa", "swa"),
    ("Swedish", "sv", "swe", "swe"),
    ("Tagalog", "tl", "tgl", "tgl"),
    ("Tajik", "tg", "tgk", "tgk"),
    ("Tamil", "ta", "tam", "tam"),
    ("Tatar", "tt", "tat", "tat"),
    ("Telugu", "te", "tel", "tel"),
    ("Thai", "th", "tha", "tha"),
    ("Tibetan", "bo", "tib", "bod"),
    ("Tigrinya", "ti", "tir", "tir"),
    ("Turkish", "tr", "tur", "tur"),
    ("Turkmen", "tk", "tuk", "tuk"),
    ("Ukrainian", "uk", "ukr", "ukr"),
    ("Urdu", "ur", "urd", "urd"),
    ("Uyghur", "ug", "uig", "uig"),
    ("Uzbek", "uz", "uzb", "uzb"),
    ("Vietnamese", "vi", "vie", "vie"),
    ("Welsh", "cy", "wel", "cym"),
    ("Western Frisian", "fy", "fry", "fry"),
    ("Xhosa", "xh", "xho", "xho"),
    ("Yiddish", "yi", "yid", "yid"),
    ("Yoruba", "yo", "yor", "yor"),
    ("Zulu", "zu", "zul", "zul"),
];

/// The English name of a language code, two letters or three, in any
/// case; `None` for one not in the list.
pub(crate) fn name_of(code: &str) -> Option<&'static str> {
    language(code).map(|(name, ..)| *name)
}

fn language(code: &str) -> Option<&'static Language> {
    let code = code.trim().to_ascii_lowercase();
    LANGUAGES.iter().find(|(_, one, b, t)| *one == code || *b == code || *t == code)
}

/// The one code a language is listed by, of those it has: ISO 639-2's
/// bibliographic, as files' own tracks mostly have it; one that isn't in
/// the list, as it is.
pub(crate) fn code_of(code: &str) -> String {
    language(code).map_or_else(|| code.to_owned(), |(_, _, b, _)| (*b).to_owned())
}

/// Every code of each language asked for, as files' tracks and subtitle
/// files' names may have it, in lower case, each with the region asked
/// (`pt-BR` is `por-br` too); one that isn't in the list, as it is.
pub(crate) fn every_code(asked: &[String]) -> Vec<String> {
    asked.iter().flat_map(|code| codes_of(code)).collect()
}

/// Every code of the language `code` is one of, in lower case, each with
/// `code`'s region (`pt-BR` is `por-br` too); `code` alone where it isn't
/// in the list.
fn codes_of(code: &str) -> Vec<String> {
    let code = code.trim().to_lowercase();
    let (base, region) = code.split_at(code.find('-').unwrap_or(code.len()));
    match language(base) {
        Some((_, one, b, t)) => [one, b, t].into_iter().map(|c| format!("{c}{region}")).collect(),
        None => vec![code],
    }
}

/// A language as Jellyfin's `CultureDto` has it.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Culture {
    name: &'static str,
    display_name: &'static str,
    #[serde(rename = "TwoLetterISOLanguageName")]
    two_letter: &'static str,
    #[serde(rename = "ThreeLetterISOLanguageName")]
    three_letter: &'static str,
    #[serde(rename = "ThreeLetterISOLanguageNames")]
    three_letters: Vec<&'static str>,
}

/// `/Localization/Cultures`: every language in the list, by name.
pub(crate) async fn cultures(_caller: Caller) -> Json<Vec<Culture>> {
    Json(
        LANGUAGES
            .iter()
            .map(|(name, one, b, t)| Culture {
                name,
                display_name: name,
                two_letter: one,
                three_letter: b,
                three_letters: if b == t { vec![*b] } else { vec![*b, *t] },
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_in_order_and_named_by_any_code() {
        assert!(LANGUAGES.windows(2).all(|w| w[0].0 < w[1].0), "by name");
        assert_eq!(name_of("fre"), Some("French"));
        assert_eq!(name_of("FRA"), Some("French"));
        assert_eq!(name_of("de"), Some("German"));
        assert_eq!(name_of("xx"), None);
        for (_, one, b, t) in LANGUAGES {
            assert!(one.len() == 2 && b.len() == 3 && t.len() == 3, "{one}");
        }
    }
}

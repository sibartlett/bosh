//! Languages as Jellyfin names them (`/Localization/Cultures`, and the
//! audio and subtitle languages to filter by): the languages with an
//! ISO 639-1 code that apps offer for audio and subtitles, each with its
//! English name and its ISO 639-2 codes, bibliographic first, as
//! Jellyfin's own list has them. Which codes are one language's is
//! [`catalog::language`]'s to say, of every language it knows.

use axum::Json;
use catalog::language::{BRAZILIAN, codes, hyphened};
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

/// The English names ISO 639-3 has for those of a group's languages files
/// name that have no ISO 639-1 code: to filter by, never to choose.
const OF_A_GROUP: &[(&str, &str)] = &[
    ("arz", "Egyptian Arabic"),
    ("ckb", "Central Kurdish"),
    ("cmn", "Mandarin Chinese"),
    ("hak", "Hakka Chinese"),
    ("kmr", "Northern Kurdish"),
    ("nan", "Min Nan Chinese"),
    ("pes", "Iranian Persian"),
    ("prs", "Dari"),
    ("wuu", "Wu Chinese"),
    ("yue", "Yue Chinese"),
];

/// The English name of a language, by any of its codes, in any case;
/// `None` for one in neither list.
pub(crate) fn name_of(code: &str) -> Option<&'static str> {
    let of_a_group = || OF_A_GROUP.iter().find(|(own, _)| own.eq_ignore_ascii_case(code)).map(|(_, name)| *name);
    listed(code).map(|(name, ..)| *name).or_else(of_a_group)
}

fn listed(code: &str) -> Option<&'static Language> {
    let codes = codes(code);
    LANGUAGES.iter().find(|(.., terminology)| codes.contains(terminology))
}

/// The one code a language is listed by, of those it has: ISO 639-2's
/// bibliographic, as files' own tracks mostly have it; one that isn't
/// known, as it is.
pub(crate) fn code_of(code: &str) -> String {
    let code = if BRAZILIAN.contains(&&*code.to_ascii_lowercase()) { "por" } else { code };
    (*codes(code).get(1).unwrap_or(&code)).to_owned()
}

/// The code apps are told a language set in Bosh (`pt-BR`, `zh-Hant`) by:
/// [`code_of`] its language, as [`cultures`] lists none with a region.
pub(crate) fn code_told(tag: &str) -> String {
    let tag = hyphened(tag);
    code_of(tag.split('-').next().unwrap_or_default())
}

/// The language an app chose, by any of its codes, as Bosh keeps one set:
/// by its two letters. `None` for one that isn't in the list.
pub(crate) fn tag_of(code: &str) -> Option<&'static str> {
    listed(code).map(|(_, two, ..)| *two)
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
        for (name, one, b, t) in LANGUAGES {
            assert!(one.len() == 2 && b.len() == 3 && t.len() == 3, "{one}");
            for code in [one, b, t] {
                assert_eq!((name_of(code), code_of(code)), (Some(*name), (*b).to_owned()), "{code}");
            }
        }
        assert_eq!((name_of("iw"), code_of("iw")), (Some("Hebrew"), "heb".to_owned()), "a withdrawn code");
        assert_eq!((name_of("ab"), code_of("ab")), (None, "abk".to_owned()), "one the list doesn't have");
        assert_eq!((name_of("yue"), code_of("yue")), (Some("Yue Chinese"), "yue".to_owned()), "one of a group's");
        assert_eq!(code_of("tlh"), "tlh", "one not known");
        assert_eq!(code_of("POB"), "por", "Brazil's, as downloaders have it");
        for (tag, told) in
            [("pt-BR", "por"), ("zh_Hant", "chi"), ("nb", "nob"), ("en", "eng"), ("yue", "yue"), ("", "")]
        {
            assert_eq!(code_told(tag), told, "{tag}");
        }
        for (code, tag) in [("fre", Some("fr")), ("FRA", Some("fr")), ("pt", Some("pt")), ("pt-BR", None), ("", None)] {
            assert_eq!(tag_of(code), tag, "{code}");
        }
    }
}

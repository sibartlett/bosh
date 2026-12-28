//! Languages as Jellyfin names them (`/Localization/Cultures`, and the
//! audio and subtitle languages to filter by): the languages with an
//! ISO 639-1 code that apps offer for audio and subtitles, each with its
//! English name and its ISO 639-2 codes, terminology first, as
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
    ("Abkhazian", "ab", "abk", "abk"),
    ("Afar", "aa", "aar", "aar"),
    ("Afrikaans", "af", "afr", "afr"),
    ("Akan", "ak", "aka", "aka"),
    ("Albanian", "sq", "alb", "sqi"),
    ("Amharic", "am", "amh", "amh"),
    ("Arabic", "ar", "ara", "ara"),
    ("Aragonese", "an", "arg", "arg"),
    ("Armenian", "hy", "arm", "hye"),
    ("Assamese", "as", "asm", "asm"),
    ("Avaric", "av", "ava", "ava"),
    ("Avestan", "ae", "ave", "ave"),
    ("Aymara", "ay", "aym", "aym"),
    ("Azerbaijani", "az", "aze", "aze"),
    ("Bambara", "bm", "bam", "bam"),
    ("Bashkir", "ba", "bak", "bak"),
    ("Basque", "eu", "baq", "eus"),
    ("Belarusian", "be", "bel", "bel"),
    ("Bengali", "bn", "ben", "ben"),
    ("Bislama", "bi", "bis", "bis"),
    ("Bosnian", "bs", "bos", "bos"),
    ("Breton", "br", "bre", "bre"),
    ("Bulgarian", "bg", "bul", "bul"),
    ("Burmese", "my", "bur", "mya"),
    ("Catalan", "ca", "cat", "cat"),
    ("Chamorro", "ch", "cha", "cha"),
    ("Chechen", "ce", "che", "che"),
    ("Chichewa", "ny", "nya", "nya"),
    ("Chinese", "zh", "chi", "zho"),
    ("Church Slavic", "cu", "chu", "chu"),
    ("Chuvash", "cv", "chv", "chv"),
    ("Cornish", "kw", "cor", "cor"),
    ("Corsican", "co", "cos", "cos"),
    ("Cree", "cr", "cre", "cre"),
    ("Croatian", "hr", "hrv", "hrv"),
    ("Czech", "cs", "cze", "ces"),
    ("Danish", "da", "dan", "dan"),
    ("Divehi", "dv", "div", "div"),
    ("Dutch", "nl", "dut", "nld"),
    ("Dzongkha", "dz", "dzo", "dzo"),
    ("English", "en", "eng", "eng"),
    ("Esperanto", "eo", "epo", "epo"),
    ("Estonian", "et", "est", "est"),
    ("Ewe", "ee", "ewe", "ewe"),
    ("Faroese", "fo", "fao", "fao"),
    ("Fijian", "fj", "fij", "fij"),
    ("Finnish", "fi", "fin", "fin"),
    ("French", "fr", "fre", "fra"),
    ("Fulah", "ff", "ful", "ful"),
    ("Galician", "gl", "glg", "glg"),
    ("Ganda", "lg", "lug", "lug"),
    ("Georgian", "ka", "geo", "kat"),
    ("German", "de", "ger", "deu"),
    ("Greek", "el", "gre", "ell"),
    ("Guarani", "gn", "grn", "grn"),
    ("Gujarati", "gu", "guj", "guj"),
    ("Haitian Creole", "ht", "hat", "hat"),
    ("Hausa", "ha", "hau", "hau"),
    ("Hebrew", "he", "heb", "heb"),
    ("Herero", "hz", "her", "her"),
    ("Hindi", "hi", "hin", "hin"),
    ("Hiri Motu", "ho", "hmo", "hmo"),
    ("Hungarian", "hu", "hun", "hun"),
    ("Icelandic", "is", "ice", "isl"),
    ("Ido", "io", "ido", "ido"),
    ("Igbo", "ig", "ibo", "ibo"),
    ("Indonesian", "id", "ind", "ind"),
    ("Interlingua", "ia", "ina", "ina"),
    ("Interlingue", "ie", "ile", "ile"),
    ("Inuktitut", "iu", "iku", "iku"),
    ("Inupiaq", "ik", "ipk", "ipk"),
    ("Irish", "ga", "gle", "gle"),
    ("Italian", "it", "ita", "ita"),
    ("Japanese", "ja", "jpn", "jpn"),
    ("Javanese", "jv", "jav", "jav"),
    ("Kalaallisut", "kl", "kal", "kal"),
    ("Kannada", "kn", "kan", "kan"),
    ("Kanuri", "kr", "kau", "kau"),
    ("Kashmiri", "ks", "kas", "kas"),
    ("Kazakh", "kk", "kaz", "kaz"),
    ("Khmer", "km", "khm", "khm"),
    ("Kikuyu", "ki", "kik", "kik"),
    ("Kinyarwanda", "rw", "kin", "kin"),
    ("Komi", "kv", "kom", "kom"),
    ("Kongo", "kg", "kon", "kon"),
    ("Korean", "ko", "kor", "kor"),
    ("Kuanyama", "kj", "kua", "kua"),
    ("Kurdish", "ku", "kur", "kur"),
    ("Kyrgyz", "ky", "kir", "kir"),
    ("Lao", "lo", "lao", "lao"),
    ("Latin", "la", "lat", "lat"),
    ("Latvian", "lv", "lav", "lav"),
    ("Limburgish", "li", "lim", "lim"),
    ("Lingala", "ln", "lin", "lin"),
    ("Lithuanian", "lt", "lit", "lit"),
    ("Luba-Katanga", "lu", "lub", "lub"),
    ("Luxembourgish", "lb", "ltz", "ltz"),
    ("Macedonian", "mk", "mac", "mkd"),
    ("Malagasy", "mg", "mlg", "mlg"),
    ("Malay", "ms", "may", "msa"),
    ("Malayalam", "ml", "mal", "mal"),
    ("Maltese", "mt", "mlt", "mlt"),
    ("Manx", "gv", "glv", "glv"),
    ("Maori", "mi", "mao", "mri"),
    ("Marathi", "mr", "mar", "mar"),
    ("Marshallese", "mh", "mah", "mah"),
    ("Mongolian", "mn", "mon", "mon"),
    ("Nauru", "na", "nau", "nau"),
    ("Navajo", "nv", "nav", "nav"),
    ("Ndonga", "ng", "ndo", "ndo"),
    ("Nepali", "ne", "nep", "nep"),
    ("North Ndebele", "nd", "nde", "nde"),
    ("Northern Sami", "se", "sme", "sme"),
    ("Norwegian", "no", "nor", "nor"),
    ("Norwegian Bokmål", "nb", "nob", "nob"),
    ("Norwegian Nynorsk", "nn", "nno", "nno"),
    ("Occitan", "oc", "oci", "oci"),
    ("Odia", "or", "ori", "ori"),
    ("Ojibwa", "oj", "oji", "oji"),
    ("Oromo", "om", "orm", "orm"),
    ("Ossetian", "os", "oss", "oss"),
    ("Pali", "pi", "pli", "pli"),
    ("Pashto", "ps", "pus", "pus"),
    ("Persian", "fa", "per", "fas"),
    ("Polish", "pl", "pol", "pol"),
    ("Portuguese", "pt", "por", "por"),
    ("Punjabi", "pa", "pan", "pan"),
    ("Quechua", "qu", "que", "que"),
    ("Romanian", "ro", "rum", "ron"),
    ("Romansh", "rm", "roh", "roh"),
    ("Rundi", "rn", "run", "run"),
    ("Russian", "ru", "rus", "rus"),
    ("Samoan", "sm", "smo", "smo"),
    ("Sango", "sg", "sag", "sag"),
    ("Sanskrit", "sa", "san", "san"),
    ("Sardinian", "sc", "srd", "srd"),
    ("Scottish Gaelic", "gd", "gla", "gla"),
    ("Serbian", "sr", "srp", "srp"),
    ("Shona", "sn", "sna", "sna"),
    ("Sichuan Yi", "ii", "iii", "iii"),
    ("Sindhi", "sd", "snd", "snd"),
    ("Sinhala", "si", "sin", "sin"),
    ("Slovak", "sk", "slo", "slk"),
    ("Slovenian", "sl", "slv", "slv"),
    ("Somali", "so", "som", "som"),
    ("South Ndebele", "nr", "nbl", "nbl"),
    ("Southern Sotho", "st", "sot", "sot"),
    ("Spanish", "es", "spa", "spa"),
    ("Sundanese", "su", "sun", "sun"),
    ("Swahili", "sw", "swa", "swa"),
    ("Swati", "ss", "ssw", "ssw"),
    ("Swedish", "sv", "swe", "swe"),
    ("Tagalog", "tl", "tgl", "tgl"),
    ("Tahitian", "ty", "tah", "tah"),
    ("Tajik", "tg", "tgk", "tgk"),
    ("Tamil", "ta", "tam", "tam"),
    ("Tatar", "tt", "tat", "tat"),
    ("Telugu", "te", "tel", "tel"),
    ("Thai", "th", "tha", "tha"),
    ("Tibetan", "bo", "tib", "bod"),
    ("Tigrinya", "ti", "tir", "tir"),
    ("Tongan", "to", "ton", "ton"),
    ("Tsonga", "ts", "tso", "tso"),
    ("Tswana", "tn", "tsn", "tsn"),
    ("Turkish", "tr", "tur", "tur"),
    ("Turkmen", "tk", "tuk", "tuk"),
    ("Twi", "tw", "twi", "twi"),
    ("Ukrainian", "uk", "ukr", "ukr"),
    ("Urdu", "ur", "urd", "urd"),
    ("Uyghur", "ug", "uig", "uig"),
    ("Uzbek", "uz", "uzb", "uzb"),
    ("Venda", "ve", "ven", "ven"),
    ("Vietnamese", "vi", "vie", "vie"),
    ("Volapük", "vo", "vol", "vol"),
    ("Walloon", "wa", "wln", "wln"),
    ("Welsh", "cy", "wel", "cym"),
    ("Western Frisian", "fy", "fry", "fry"),
    ("Wolof", "wo", "wol", "wol"),
    ("Xhosa", "xh", "xho", "xho"),
    ("Yiddish", "yi", "yid", "yid"),
    ("Yoruba", "yo", "yor", "yor"),
    ("Zhuang", "za", "zha", "zha"),
    ("Zulu", "zu", "zul", "zul"),
];

/// Names used only in filters. These tracks have no ISO 639-1 code to
/// choose as a language preference.
const FILTER_NAMES: &[(&str, &str)] = &[
    ("arz", "Egyptian Arabic"),
    ("ckb", "Central Kurdish"),
    ("cmn", "Mandarin Chinese"),
    ("hak", "Hakka Chinese"),
    ("kmr", "Northern Kurdish"),
    ("nan", "Min Nan Chinese"),
    ("pes", "Iranian Persian"),
    ("prs", "Dari"),
    ("und", "Undetermined (und)"),
    ("wuu", "Wu Chinese"),
    ("yue", "Yue Chinese"),
];

/// The English name of a language, by any of its codes, in any case;
/// `None` for one in neither list.
pub(crate) fn name_of(code: &str) -> Option<&'static str> {
    let filter_name = || FILTER_NAMES.iter().find(|(own, _)| own.eq_ignore_ascii_case(code)).map(|(_, name)| *name);
    listed(code).map(|(name, ..)| *name).or_else(filter_name)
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
                three_letter: t,
                three_letters: if b == t { vec![*b] } else { vec![*t, *b] },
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
        assert_eq!(name_of("und"), Some("Undetermined (und)"));
        assert_eq!(tag_of("und"), None);
        for (name, one, b, t) in LANGUAGES {
            assert!(one.len() == 2 && b.len() == 3 && t.len() == 3, "{one}");
            for code in [one, b, t] {
                assert_eq!((name_of(code), code_of(code)), (Some(*name), (*b).to_owned()), "{code}");
            }
        }
        assert_eq!((name_of("iw"), code_of("iw")), (Some("Hebrew"), "heb".to_owned()), "a withdrawn code");
        assert_eq!(tag_of("abk"), Some("ab"));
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

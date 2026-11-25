//! Every language's code (scanning.md#sidecars): ISO 639-1's two letters
//! and ISO 639-2's three, bibliographic and terminology alike, from the
//! Library of Congress's list
//! (<https://www.loc.gov/standards/iso639-2/ISO-639-2_utf-8.txt>, public
//! domain), less the range kept for local use (`qaa`–`qtz`); and those
//! tools still write that the list doesn't have: ISO 639-3's for languages
//! 639-2 groups (`yue` Cantonese, `cmn` Mandarin, `ckb` Sorani and the
//! like), the codes withdrawn since (`iw` Hebrew, as YouTube still writes
//! it, `ji`, `jw`, `mo`, `sh`, `scc`, `scr`, `mol`, but not `in`, a word
//! too often), and downloaders' Brazilian Portuguese (`pb`, `pob`). A
//! word in a subtitle file's name is its language only when it's one of
//! these.

/// The codes, in lower case and in order.
const CODES: &[&str] = &[
    "aa", "aar", "ab", "abk", "ace", "ach", "ada", "ady", "ae", "af", "afa", "afh", "afr", "ain", "ak", "aka", "akk",
    "alb", "ale", "alg", "alt", "am", "amh", "an", "ang", "anp", "apa", "ar", "ara", "arc", "arg", "arm", "arn", "arp",
    "art", "arw", "arz", "as", "asm", "ast", "ath", "aus", "av", "ava", "ave", "awa", "ay", "aym", "az", "aze", "ba",
    "bad", "bai", "bak", "bal", "bam", "ban", "baq", "bas", "bat", "be", "bej", "bel", "bem", "ben", "ber", "bg",
    "bho", "bi", "bih", "bik", "bin", "bis", "bla", "bm", "bn", "bnt", "bo", "bod", "bos", "br", "bra", "bre", "bs",
    "btk", "bua", "bug", "bul", "bur", "byn", "ca", "cad", "cai", "car", "cat", "cau", "ce", "ceb", "cel", "ces", "ch",
    "cha", "chb", "che", "chg", "chi", "chk", "chm", "chn", "cho", "chp", "chr", "chu", "chv", "chy", "ckb", "cmc",
    "cmn", "cnr", "co", "cop", "cor", "cos", "cpe", "cpf", "cpp", "cr", "cre", "crh", "crp", "cs", "csb", "cu", "cus",
    "cv", "cy", "cym", "cze", "da", "dak", "dan", "dar", "day", "de", "del", "den", "deu", "dgr", "din", "div", "doi",
    "dra", "dsb", "dua", "dum", "dut", "dv", "dyu", "dz", "dzo", "ee", "efi", "egy", "eka", "el", "ell", "elx", "en",
    "eng", "enm", "eo", "epo", "es", "est", "et", "eu", "eus", "ewe", "ewo", "fa", "fan", "fao", "fas", "fat", "ff",
    "fi", "fij", "fil", "fin", "fiu", "fj", "fo", "fon", "fr", "fra", "fre", "frm", "fro", "frr", "frs", "fry", "ful",
    "fur", "fy", "ga", "gaa", "gay", "gba", "gd", "gem", "geo", "ger", "gez", "gil", "gl", "gla", "gle", "glg", "glv",
    "gmh", "gn", "goh", "gon", "gor", "got", "grb", "grc", "gre", "grn", "gsw", "gu", "guj", "gv", "gwi", "ha", "hai",
    "hak", "hat", "hau", "haw", "he", "heb", "her", "hi", "hil", "him", "hin", "hit", "hmn", "hmo", "ho", "hr", "hrv",
    "hsb", "ht", "hu", "hun", "hup", "hy", "hye", "hz", "ia", "iba", "ibo", "ice", "id", "ido", "ie", "ig", "ii",
    "iii", "ijo", "ik", "iku", "ile", "ilo", "ina", "inc", "ind", "ine", "inh", "io", "ipk", "ira", "iro", "is", "isl",
    "it", "ita", "iu", "iw", "ja", "jav", "jbo", "ji", "jpn", "jpr", "jrb", "jv", "jw", "ka", "kaa", "kab", "kac",
    "kal", "kam", "kan", "kar", "kas", "kat", "kau", "kaw", "kaz", "kbd", "kg", "kha", "khi", "khm", "kho", "ki",
    "kik", "kin", "kir", "kj", "kk", "kl", "km", "kmb", "kmr", "kn", "ko", "kok", "kom", "kon", "kor", "kos", "kpe",
    "kr", "krc", "krl", "kro", "kru", "ks", "ku", "kua", "kum", "kur", "kut", "kv", "kw", "ky", "la", "lad", "lah",
    "lam", "lao", "lat", "lav", "lb", "lez", "lg", "li", "lim", "lin", "lit", "ln", "lo", "lol", "loz", "lt", "ltz",
    "lu", "lua", "lub", "lug", "lui", "lun", "luo", "lus", "lv", "mac", "mad", "mag", "mah", "mai", "mak", "mal",
    "man", "mao", "map", "mar", "mas", "may", "mdf", "mdr", "men", "mg", "mga", "mh", "mi", "mic", "min", "mis", "mk",
    "mkd", "mkh", "ml", "mlg", "mlt", "mn", "mnc", "mni", "mno", "mo", "moh", "mol", "mon", "mos", "mr", "mri", "ms",
    "msa", "mt", "mul", "mun", "mus", "mwl", "mwr", "my", "mya", "myn", "myv", "na", "nah", "nai", "nan", "nap", "nau",
    "nav", "nb", "nbl", "nd", "nde", "ndo", "nds", "ne", "nep", "new", "ng", "nia", "nic", "niu", "nl", "nld", "nn",
    "nno", "no", "nob", "nog", "non", "nor", "nqo", "nr", "nso", "nub", "nv", "nwc", "ny", "nya", "nym", "nyn", "nyo",
    "nzi", "oc", "oci", "oj", "oji", "om", "or", "ori", "orm", "os", "osa", "oss", "ota", "oto", "pa", "paa", "pag",
    "pal", "pam", "pan", "pap", "pau", "pb", "peo", "per", "pes", "phi", "phn", "pi", "pl", "pli", "pob", "pol", "pon",
    "por", "pra", "pro", "prs", "ps", "pt", "pus", "qu", "que", "raj", "rap", "rar", "rm", "rn", "ro", "roa", "roh",
    "rom", "ron", "ru", "rum", "run", "rup", "rus", "rw", "sa", "sad", "sag", "sah", "sai", "sal", "sam", "san", "sas",
    "sat", "sc", "scc", "scn", "sco", "scr", "sd", "se", "sel", "sem", "sg", "sga", "sgn", "sh", "shn", "si", "sid",
    "sin", "sio", "sit", "sk", "sl", "sla", "slk", "slo", "slv", "sm", "sma", "sme", "smi", "smj", "smn", "smo", "sms",
    "sn", "sna", "snd", "snk", "so", "sog", "som", "son", "sot", "spa", "sq", "sqi", "sr", "srd", "srn", "srp", "srr",
    "ss", "ssa", "ssw", "st", "su", "suk", "sun", "sus", "sux", "sv", "sw", "swa", "swe", "syc", "syr", "ta", "tah",
    "tai", "tam", "tat", "te", "tel", "tem", "ter", "tet", "tg", "tgk", "tgl", "th", "tha", "ti", "tib", "tig", "tir",
    "tiv", "tk", "tkl", "tl", "tlh", "tli", "tmh", "tn", "to", "tog", "ton", "tpi", "tr", "ts", "tsi", "tsn", "tso",
    "tt", "tuk", "tum", "tup", "tur", "tut", "tvl", "tw", "twi", "ty", "tyv", "udm", "ug", "uga", "uig", "uk", "ukr",
    "umb", "und", "ur", "urd", "uz", "uzb", "vai", "ve", "ven", "vi", "vie", "vo", "vol", "vot", "wa", "wak", "wal",
    "war", "was", "wel", "wen", "wln", "wo", "wol", "wuu", "xal", "xh", "xho", "yao", "yap", "yi", "yid", "yo", "yor",
    "ypk", "yue", "za", "zap", "zbl", "zen", "zgh", "zh", "zha", "zho", "znd", "zu", "zul", "zun", "zxx", "zza",
];

/// Whether `code`, in any case, is a language's code.
pub fn is_code(code: &str) -> bool {
    CODES.binary_search(&code.to_ascii_lowercase().as_str()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::{self, Rng};

    /// A code, a word or anything: codes in any case, with a region or a
    /// script, cut short or run on, and text.
    fn code(rng: &mut Rng) -> String {
        const PIECES: &[&str] = &["en", "EN", "eng", "pt", "-", "BR", "419", "Hant", "_", "x", "zh", "yue", "İ", "ß"];
        match rng.below(4) {
            0 => (*rng.pick(CODES)).to_owned(),
            1 => rng.pick(CODES).to_uppercase(),
            2 => rng.text(PIECES, 6),
            _ => rng.text(&[], 4096),
        }
    }

    /// Any word is told a code or not at once, in whatever case it is.
    #[test]
    fn any_word_is_told() {
        fuzz::check(
            "language codes",
            3000,
            code,
            |code| (1 << 10) + 2 * code.len(),
            |code| {
                let known = is_code(code);
                assert_eq!(known, CODES.contains(&code.to_ascii_lowercase().as_str()), "{code:?}");
                assert_eq!(known, is_code(&code.to_ascii_uppercase()), "{code:?}");
            },
        );
    }

    #[test]
    fn codes_are_in_order_and_known() {
        assert!(CODES.windows(2).all(|w| w[0] < w[1]), "binary search needs them in order");
        for code in ["en", "EN", "eng", "fre", "fra", "pt", "zh", "chi", "zho", "hi", "und", "yue", "iw", "pob"] {
            assert!(is_code(code), "{code}");
        }
        for code in ["the", "cut", "by", "me", "dir", "in", "qaa", "e", "engl"] {
            assert!(!is_code(code), "{code}");
        }
    }
}

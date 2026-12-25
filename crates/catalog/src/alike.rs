//! Names as compared whatever their capitals
//! ([catalog.md](../../../specs/catalog.md#names-alike)).

use crate::fold;

/// A name in small letters, Turkish's dotted and dotless i alike, so names
/// that differ only in their capitals are the same: "DİĞER" is "diğer",
/// where `to_lowercase` would make its İ an i with a dot above (two
/// characters), and "IŞIK" and "ışık" are both "işik". Names
/// compared lowered in Rust go through it, and so do the keys stored for
/// them (sort titles, Live TV's search names), so a stored key and one made
/// now agree. SQLite's `lower` is another matter: it lowers ASCII only.
pub fn alike(name: &str) -> String {
    // Replaced first, then lowered whole, so a Greek word still ends in ς.
    if name.contains(['İ', 'ı']) { name.replace(['İ', 'ı'], "i").to_lowercase() } else { name.to_lowercase() }
}

/// Whether `name` has `term` in it, whatever their capitals.
fn has_in_it(name: &str, term: &str) -> bool {
    alike(name).contains(&alike(term))
}

/// Whether a search for `term` finds what is called `name`, as it finds a
/// title ([`crate::WorksQuery::search`]): with `term` in it, or each word of
/// `term` starting a word of it, whatever their capitals, accents and
/// punctuation. "amelie" finds "Amélie". A list's name isn't in the index
/// titles are found by, so it's read here.
pub fn found_by(name: &str, term: &str) -> bool {
    has_in_it(name, term) || starts_words_of(&fold(term), &fold(name))
}

/// Whether there are any of `words`, and each starts one of `name`'s, both
/// as [`fold`] gives them.
pub(crate) fn starts_words_of(words: &[String], name: &[String]) -> bool {
    !words.is_empty() && words.iter().all(|word| name.iter().any(|n| n.starts_with(word.as_str())))
}

/// How near `name` is to a search for `term`, the nearest first: 0 for the
/// whole name, 1 for its start, 2 for a word of it onwards, and 3 for
/// anything else [`found_by`] finds. Every word but the last is a whole one:
/// as the catalog's queries rank titles, whose index has no way to match
/// each cut short in turn ([`crate::WorksSort::Nearest`]).
pub fn nearness(name: &str, term: &str) -> u8 {
    let (term, name) = (fold(term), fold(name));
    let Some((last, whole)) = term.split_last() else { return 3 };
    let at = name.windows(term.len()).position(|words| {
        words.split_last().is_some_and(|(end, before)| before == whole && end.starts_with(last.as_str()))
    });
    match at {
        Some(0) if name == term => 0,
        Some(0) => 1,
        Some(_) => 2,
        None => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::{alike, found_by, has_in_it, nearness};

    #[test]
    fn a_name_is_found_by_its_words_and_ranked_by_how_near_it_is() {
        let name = "Amélie & l’été";
        for term in ["Amélie", "amelie", "AMELIE LETE", "lete amelie", "l'ete", "ame", "élie", "& l’"] {
            assert!(found_by(name, term), "{term}");
        }
        for term in ["elie", "ete amelie", "amelie paris", "&&"] {
            assert!(!found_by(name, term), "{term}");
        }
        assert!(found_by("Straße", "strasse") && found_by("Spider-Man", "spider man") && found_by("北京", "北"));
        for (name, near) in
            [("Love", 0), ("LOVE!", 0), ("Love Story", 1), ("Lovely Bones", 1), ("Bad Love", 2), ("Glove", 3)]
        {
            assert_eq!(nearness(name, "love"), near, "{name}");
        }
        assert_eq!(nearness("The Love Story", "love st"), 2);
        assert_eq!(nearness("Story of Love", "love story"), 3, "its words apart");
        assert_eq!(nearness("Lovely Story", "love story"), 3, "a word cut short before the last");
        assert_eq!((nearness("Love", ""), nearness("", "love")), (3, 3));
    }

    #[test]
    fn the_dotted_and_dotless_i_are_an_i() {
        assert_eq!(alike("DİĞER"), alike("Diğer"));
        assert_eq!(alike("İSTANBUL"), "istanbul");
        assert_eq!(alike("IŞIK"), alike("Işık"));
        assert_eq!(alike("ışık"), "işik");
        // Other letters lower as `to_lowercase` lowers them.
        assert_eq!(alike("ÉCOLE Straße"), "école straße");
        assert_eq!(alike("ΟΔΥΣΣΕΑΣ"), alike("οδυσσεας"));
        assert_eq!(alike(&alike("TÜRKİYE")), alike("TÜRKİYE"));
        assert!(has_in_it("Yeni DİĞER", "diğ") && has_in_it("diğer", "DİĞ") && !has_in_it("Dig", "diğ"));
    }
}

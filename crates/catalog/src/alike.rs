//! Names as compared whatever their capitals
//! ([catalog.md](../../../specs/catalog.md#names-alike)).

use crate::SortKey;
use crate::search::{fold, tier};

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

/// Whether two names differ only in their capitals, in any language's way: I is
/// i's capital and Turkish's ı's too, and İ is i's. Unlike [`alike`], it tells
/// "Sınır" from "Sinir", two words in small letters, so it's what says two files'
/// titles are one.
pub fn same_but_case(one: &str, other: &str) -> bool {
    // Those two capitals stay. A Greek word ends in a σ of its own.
    let small = |c: char| match c {
        'I' | 'İ' => c,
        'ς' => 'σ',
        _ => c.to_lowercase().next().unwrap_or(c),
    };
    let (mut ones, mut others) = (one.chars().map(small), other.chars().map(small));
    loop {
        match (ones.next(), others.next()) {
            (None, None) => return true,
            (Some('I'), Some('i' | 'ı')) | (Some('i' | 'ı'), Some('I')) => {}
            (Some('İ'), Some('i')) | (Some('i'), Some('İ')) => {}
            (one, other) if one == other => {}
            _ => return false,
        }
    }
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

/// Where a search for `term` lists something of `kind` called any of `names`
/// ([`crate::WorksSort::Nearest`]), the nearest first: the whole of a name,
/// its start, a word of it onwards, then anything else [`found_by`] finds;
/// at each, movies, shows and lists before seasons and episodes
/// (catalog.md#search). For what a query doesn't sort, as it would.
pub fn nearest_key<'a>(kind: &str, names: impl IntoIterator<Item = &'a str>, term: &str) -> SortKey {
    let term = fold(term);
    // Every word but the last whole, as an FTS5 phrase matches them.
    let tier = |name: &str| if term.is_empty() { 3 } else { tier(&term, &fold(name), true) };
    let nearest = names.into_iter().map(tier).min().unwrap_or(3);
    SortKey::Int(i64::from(nearest) * 2 + i64::from(matches!(kind, "season" | "episode")))
}

#[cfg(test)]
mod tests {
    use super::{alike, found_by, has_in_it, nearest_key, same_but_case};
    use crate::SortKey;

    #[test]
    fn names_in_capitals_are_those_in_small_letters() {
        for (capitals, name) in [
            ("ΟΔΥΣΣΕΥΣ", "Οδυσσευς"),
            ("KADIN", "Kadın"),
            ("KADIN", "Kadin"),
            ("DİĞER", "Diğer"),
            ("KIRMIZI BISIKLET", "Kırmızı Bisiklet"),
            ("TITANIC", "Titanic"),
            ("БРАТ", "Брат"),
        ] {
            assert!(same_but_case(capitals, name) && same_but_case(name, capitals), "{name}");
        }
        for (one, other) in
            [("Sınır", "Sinir"), ("Kadın", "Kadin"), ("Amélie", "Amelie"), ("Diğer", "DİĞERİ"), ("İzmir", "Izmir")]
        {
            assert!(!same_but_case(one, other), "{one} and {other}");
        }
    }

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
        let near = |name: &str, term: &str| nearest_key("movie", [name], term);
        for (name, term, tier) in [
            ("Love", "love", 0),
            ("LOVE!", "love", 0),
            ("Love Story", "love", 1),
            ("Lovely Bones", "love", 1),
            ("Bad Love", "love", 2),
            ("Glove", "love", 3),
            ("The Love Story", "love st", 2),
            // Its words apart, and one cut short before the last.
            ("Story of Love", "love story", 3),
            ("Lovely Story", "love story", 3),
            ("Love", "", 3),
            ("", "love", 3),
        ] {
            assert_eq!(near(name, term), SortKey::Int(tier * 2), "{name}, {term}");
        }
        assert_eq!(nearest_key("episode", ["Glove", "Bad Love"], "love"), SortKey::Int(5), "by its nearest name");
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

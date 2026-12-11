//! Names as compared whatever their capitals
//! ([catalog.md](../../../specs/catalog.md#names-alike)).

/// A name in small letters, Turkish's dotted and dotless i alike, so names
/// that differ only in their capitals are the same: "DİĞER" is "diğer",
/// where `to_lowercase` would make its İ an i with a dot above (two
/// characters), and a keyboard without ı types "isik" for "ışık". Names
/// compared lowered in Rust go through it, and so do the keys stored for
/// them (sort titles, Live TV's search names), so a stored key and one made
/// now agree. SQLite's `lower` is another matter: it lowers ASCII only.
pub fn alike(name: &str) -> String {
    // Replaced first, then lowered whole, so a Greek word still ends in ς.
    if name.contains(['İ', 'ı']) { name.replace(['İ', 'ı'], "i").to_lowercase() } else { name.to_lowercase() }
}

#[cfg(test)]
mod tests {
    use super::alike;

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
    }
}

//! Related works (catalog.md#more-like-this): the titles a provider relates
//! a movie or show to come with the work when it's matched or refreshed
//! (TMDB's `recommendations` and `similar`, appended to the call already
//! made).

/// A provider's related lists, as the catalog writes them.
pub(crate) fn of(related: Option<&metadata_api::Related>) -> Option<catalog::Related> {
    related.map(|r| catalog::Related {
        recommended: r.recommended.clone(),
        similar: r.similar.clone(),
        titles: r.recommended_titles.iter().map(crate::not_here::new_title).collect(),
    })
}

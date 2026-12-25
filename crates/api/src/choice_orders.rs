//! Which of a page's choices of appearance came last
//! (api.md#state-and-preferences), for [`crate::settings`].

use std::collections::{BTreeMap, HashMap};

use uuid::Uuid;

/// Each page's latest choices of appearance taken, by profile, session and
/// page; and how many changes have been taken, to tell which page's came
/// last.
#[derive(Default)]
pub struct ChoiceOrders {
    pub pages: HashMap<(Uuid, Uuid, Uuid), ChoicesTaken>,
    /// The pages by their last change taken, oldest first.
    pub by_last: BTreeMap<u64, (Uuid, Uuid, Uuid)>,
    taken: u64,
}

/// A page's latest choices of appearance taken: the number of the last
/// that set the theme, the font set and the text size, and which change
/// taken (of all pages') was its last.
pub struct ChoicesTaken {
    parts: [u64; 3],
    last: u64,
}

impl ChoiceOrders {
    /// The number of the page's last choice taken that set the theme, the
    /// font set and the text size; 0 for none.
    pub fn standing(&self, page: &(Uuid, Uuid, Uuid)) -> [u64; 3] {
        self.pages.get(page).map(|t| t.parts).unwrap_or_default()
    }

    /// The page's choice `n` was taken, setting `parts` (the theme, the font
    /// set, the text size). At most `kept` pages are kept: the one whose
    /// last change is oldest goes first, as it's likely closed.
    pub fn take(&mut self, page: (Uuid, Uuid, Uuid), n: u64, parts: [bool; 3], kept: usize) {
        if self.pages.len() >= kept
            && !self.pages.contains_key(&page)
            && let Some((_, oldest)) = self.by_last.pop_first()
        {
            self.pages.remove(&oldest);
        }
        self.taken += 1;
        let last = self.taken;
        let set = self.pages.entry(page).or_insert(ChoicesTaken { parts: [0; 3], last });
        self.by_last.remove(&set.last);
        set.last = last;
        self.by_last.insert(last, page);
        for (part, changed) in set.parts.iter_mut().zip(parts) {
            if changed {
                *part = (*part).max(n);
            }
        }
    }
}

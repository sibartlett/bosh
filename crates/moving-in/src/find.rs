//! Looking through Plex (moving-in.md#the-steps, steps 3 to 5): its
//! libraries and where their folders are here, its Home's people and what
//! they'll get, and what each watched, in counts. A dry run: nothing is
//! written.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use integrations::Secret;
use uuid::Uuid;

use crate::folders::{self, SAMPLES_AT_MOST, Sample};
use crate::plex::{self, HomeUser, PlexServer, Section, UserFilters};
use crate::restrictions;
use crate::types::{
    Becomes, Counts, FolderHow, Found, LibraryStatus, PersonKind, Plan, PlanFolder, PlanLibrary, PlanLimits,
    PlanPerson, SplitInto,
};
use crate::{Looked, MoveError, MovingIn};

/// One of this server's libraries, with its folders on this computer.
#[derive(Debug, Clone)]
pub(crate) struct Here {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub roots: Vec<(Uuid, PathBuf)>,
}

/// A Plex library's kind as this server's.
pub(crate) fn kind_of(section: &Section) -> &'static str {
    match section.kind.as_str() {
        "movie" => "movies",
        "show" => "shows",
        "artist" => "music",
        _ => "photos",
    }
}

/// Plex's type numbers: what a library lists, and what holds files in it.
pub(crate) fn types_of(kind: &str) -> (u8, u8) {
    match kind {
        "movies" => (1, 1),
        "shows" => (2, 4),
        _ => (8, 10),
    }
}

/// Plex's presets for managed users, as ages (moving-in.md#people-and-limits).
pub(crate) fn preset_age(preset: &str) -> Option<u8> {
    match preset {
        "little_kid" => Some(5),
        "older_kid" => Some(11),
        "teen" => Some(14),
        _ => None,
    }
}

/// A person's limits, from Plex's preset, filters and shares: the lower of
/// the preset's age and the filters' (moving-in.md#people-and-limits).
/// `region` is the server's country, for ratings that don't say theirs.
pub(crate) fn limits_of(
    user: &HomeUser,
    filters: Option<&UserFilters>,
    shares: Option<&Vec<String>>,
    region: &str,
) -> PlanLimits {
    let mut limits =
        PlanLimits { age: user.restriction_profile.as_deref().and_then(preset_age), ..PlanLimits::default() };
    if let Some(filters) = filters {
        let read = restrictions::read(filters, region);
        let preset = limits.age;
        limits.age = match (preset, read.age) {
            (Some(preset), Some(age)) => Some(preset.min(age)),
            (preset, age) => preset.or(age),
        };
        // Unrated works show only where the filters' age is the one kept,
        // lower than any preset's.
        limits.unrated = read.unrated && read.age.is_some_and(|age| preset.is_none_or(|p| age < p));
        limits.shown = read.shown;
        limits.show = read.show;
        limits.hidden = read.hidden;
        limits.not_kept = read.not_kept.into_iter().map(str::to_owned).collect();
        if filters.by_type_differ() {
            // Plex filters movies and shows apart; here one rule holds
            // for every library, the stricter.
            limits.not_kept.push("filters_by_type".to_owned());
        }
        if !filters.all_libraries {
            limits.sections = Some(shares.cloned().unwrap_or_default());
        }
    }
    if limits.sections.is_none()
        && let Some(shares) = shares
    {
        limits.sections = Some(shares.clone());
    }
    limits
}

/// A Home user's limits when Plex's filters and shares couldn't be read:
/// none of the libraries, saying why, so nothing opens that Plex kept
/// closed. The administrator opens what they should see.
pub(crate) fn limits_unread(user: &HomeUser) -> PlanLimits {
    PlanLimits {
        age: user.restriction_profile.as_deref().and_then(preset_age),
        sections: Some(Vec::new()),
        not_kept: vec!["plex_limits_unread".to_owned()],
        ..PlanLimits::default()
    }
}

/// Which of this server's libraries `path` is in: the one with a folder
/// that is it or holds it.
fn library_holding<'a>(path: &Path, here: &'a [Here]) -> Option<&'a Here> {
    here.iter().find(|h| h.roots.iter().any(|(_, root)| folders::within(path, root)))
}

/// Decides what a library becomes from where its folders are.
pub(crate) fn classify(library: &mut PlanLibrary, here: &[Here], samples: &HashMap<(String, String), Vec<Sample>>) {
    if library.kind == "photos" {
        library.status = LibraryStatus::StaysBehind;
        return;
    }
    if library.folders.iter().any(|f| f.path.is_none()) {
        library.status = LibraryStatus::WhereIsIt;
        return;
    }
    let mut split: Vec<SplitInto> = Vec::new();
    let mut outside = 0u32;
    for folder in &library.folders {
        let path = PathBuf::from(folder.path.as_deref().unwrap_or_default());
        let files = samples.get(&(library.section.clone(), folder.plex_path.clone())).map_or(0, Vec::len) as u32;
        let files = files.max(1);
        match library_holding(&path, here).filter(|h| h.kind == library.kind) {
            Some(h) => match split.iter_mut().find(|s| s.library == h.id) {
                Some(s) => s.files += files,
                None => split.push(SplitInto { library: h.id, name: h.name.clone(), files }),
            },
            None => outside += files,
        }
    }
    split.sort_by_key(|a| std::cmp::Reverse(a.files));
    if split.is_empty() {
        library.status = LibraryStatus::New;
        library.into = None;
        library.into_name = None;
        library.split.clear();
    } else if split.len() == 1 && outside == 0 {
        library.status = LibraryStatus::AlreadyHere;
        library.into = Some(split[0].library);
        library.into_name = Some(split[0].name.clone());
        library.split.clear();
    } else {
        library.status = LibraryStatus::CheckThis;
        library.into = Some(split[0].library);
        library.into_name = Some(split[0].name.clone());
        library.split = split;
    }
}

/// Looks through the chosen server.
pub(crate) async fn find(mi: &MovingIn, generation: u64) -> Result<Looked, MoveError> {
    let (token, chosen, account) = {
        let session = mi.session();
        let token = session.token.clone().ok_or(MoveError::SignedOut)?;
        let chosen = session.chosen.clone().ok_or(MoveError::NoServer)?;
        (token, chosen, session.account.clone())
    };
    let server = &chosen.server;
    let read_with = &chosen.token;
    // Libraries, with a sample of the files in each folder.
    let sections = server.sections(read_with).await?;
    let mut libraries = Vec::new();
    let mut samples: HashMap<(String, String), Vec<Sample>> = HashMap::new();
    for section in &sections {
        let kind = kind_of(section);
        let (listed, with_files) = types_of(kind);
        let items = if kind == "photos" { 0 } else { server.count(read_with, &section.key, listed, None).await? };
        let mut example = None;
        if kind != "photos" {
            let (sampled, _) =
                server.items(read_with, &section.key, with_files, None, 0, (SAMPLES_AT_MOST * 2) as u32).await?;
            for item in &sampled {
                example.get_or_insert_with(|| match &item.grandparent_title {
                    Some(show) => plex::trimmed(show),
                    None => plex::trimmed(&item.title),
                });
                for (file, size) in item.files() {
                    let Some(location) = section.locations.iter().find(|l| folders::under(&l.path, &file).is_some())
                    else {
                        continue;
                    };
                    let list = samples.entry((section.key.clone(), location.path.clone())).or_default();
                    if list.len() < SAMPLES_AT_MOST
                        && let Some(under) = folders::under(&location.path, &file)
                    {
                        list.push(Sample { under, size });
                    }
                }
            }
        }
        libraries.push(PlanLibrary {
            section: section.key.clone(),
            title: plex::trimmed(&section.title),
            kind: kind.to_owned(),
            items,
            status: LibraryStatus::New,
            into: None,
            into_name: None,
            folders: section
                .locations
                .iter()
                .map(|l| PlanFolder {
                    plex_path: l.path.clone(),
                    path: None,
                    checked: 0,
                    sampled: 0,
                    how: FolderHow::NotFound,
                })
                .collect(),
            split: Vec::new(),
            example,
        });
    }
    mi.checked(generation, |c| c.libraries = true);
    // Where each folder is here: at the same path, by the end of its
    // path, or worked out from one found.
    let here = mi.libraries_here().await?;
    let roots: Vec<PathBuf> = here.iter().flat_map(|h| h.roots.iter().map(|(_, r)| r.clone())).collect();
    let bases = match &mi.inner.bases {
        Some(bases) => bases.clone(),
        None => folders::bases(&roots, home()).await,
    };
    let mut known: Vec<(String, String)> = Vec::new();
    let mut listed = folders::Listed::default();
    for library in &mut libraries {
        if library.kind == "photos" {
            continue;
        }
        for folder in &mut library.folders {
            let samples =
                samples.get(&(library.section.clone(), folder.plex_path.clone())).cloned().unwrap_or_default();
            let sampled = samples.len() as u32;
            folder.sampled = sampled;
            if samples.is_empty() {
                continue;
            }
            let same = PathBuf::from(&folder.plex_path);
            if same.is_absolute() {
                let n = folders::check(&same, &samples, &mut listed).await;
                if n > 0 {
                    // As the disk spells it, where it ignores case.
                    let spelled = folders::spelled(&same, &mut listed).await.to_string_lossy().into_owned();
                    known.push((folder.plex_path.clone(), spelled.clone()));
                    (folder.path, folder.checked, folder.how) = (Some(spelled), n as u32, FolderHow::Known);
                    continue;
                }
            }
            if let Some((found, n)) = folders::look_for(&folder.plex_path, &samples, &bases, &roots, &mut listed).await
            {
                let found = found.to_string_lossy().into_owned();
                let how = if library_holding(Path::new(&found), &here).is_some() {
                    FolderHow::Known
                } else {
                    FolderHow::LookedFor
                };
                known.push((folder.plex_path.clone(), found.clone()));
                (folder.path, folder.checked, folder.how) = (Some(found), n as u32, how);
            }
        }
    }
    for library in &mut libraries {
        for folder in library.folders.iter_mut().filter(|f| f.path.is_none()) {
            let samples =
                samples.get(&(library.section.clone(), folder.plex_path.clone())).cloned().unwrap_or_default();
            if samples.is_empty() {
                continue;
            }
            for (base, under) in folders::derived(&folder.plex_path, &known) {
                let Some(candidate) = folders::resolve(&base, &under, &mut listed).await else { continue };
                let n = folders::check(&candidate, &samples, &mut listed).await;
                if n > 0 {
                    let candidate = candidate.to_string_lossy().into_owned();
                    (folder.path, folder.checked, folder.how) = (Some(candidate), n as u32, FolderHow::Derived);
                    break;
                }
            }
        }
        classify(library, &here, &samples);
    }
    mi.checked(generation, |c| c.folders = true);
    // People: the Home's users, what they are, and their limits.
    let tv = mi.tv()?;
    let mut home_users = tv.home_users(&token).await?;
    let owner_id = account.as_ref().map(|a| a.id);
    if home_users.is_empty()
        && let Some(account) = &account
    {
        home_users.push(HomeUser {
            id: account.id,
            uuid: account.uuid.clone(),
            title: account.title.clone(),
            username: Some(account.username.clone()),
            thumb: account.thumb.clone(),
            admin: true,
            ..HomeUser::default()
        });
    }
    let (users, shares, limits_read) =
        match (tv.users(&token, &chosen.info.id).await, tv.shares(&token, &chosen.info.id).await) {
            (Ok(users), Ok(shares)) => (users, shares, true),
            (users, shares) => {
                for err in [users.err(), shares.err()].into_iter().flatten() {
                    tracing::warn!("Plex's limits for its users can't be read: {err}");
                }
                (Vec::new(), BTreeMap::new(), false)
            }
        };
    let region = mi.inner.catalog.defaults().await?.country;
    let friends = users.iter().filter(|u| !u.home && Some(u.id) != owner_id).count() as u32;
    let own_profiles = mi.session_account_profiles().await.unwrap_or_default();
    let mut people = Vec::new();
    let mut user_ids = HashMap::new();
    for user in &home_users {
        let id = user.id.to_string();
        let owner = user.admin || Some(user.id) == owner_id;
        let name = Some(plex::trimmed(&user.title))
            .filter(|t| !t.is_empty())
            .or_else(|| user.username.as_deref().map(plex::trimmed))
            .unwrap_or_else(|| format!("Plex {id}"));
        let kind = if owner {
            PersonKind::You
        } else if user.restricted || user.username.as_deref().is_none_or(str::is_empty) {
            PersonKind::Managed
        } else {
            PersonKind::Member
        };
        let earlier = mi.inner.store.person(&chosen.info.id, &id).await?;
        let earlier = match earlier {
            Some((_, profile)) => mi.inner.accounts.profile_by_id(profile).await?.map(|p| (p.id, p.name)),
            None => None,
        };
        let folded = catalog::alike(&name);
        let same_name = own_profiles.iter().find(|(_, n)| catalog::alike(n) == folded).cloned();
        let (becomes, profile) = match (&earlier, &same_name, owner) {
            (_, _, true) => (Becomes::Profile, None),
            (Some(p), _, _) => (Becomes::Profile, Some(p.clone())),
            (None, Some(p), _) => (Becomes::Join, Some(p.clone())),
            (None, None, _) => (Becomes::Profile, None),
        };
        let limits = if owner {
            PlanLimits::default()
        } else if !limits_read {
            limits_unread(user)
        } else {
            match (users.iter().find(|u| u.id == user.id), shares.get(&user.id)) {
                // Plex says nothing of what they may see: nothing opens.
                (None, None) => limits_unread(user),
                (filters, shares) => limits_of(user, filters, shares, &region),
            }
        };
        user_ids.insert(id.clone(), (user.uuid.clone(), user.username.clone().filter(|u| !u.is_empty())));
        people.push(PlanPerson {
            plex_user: id,
            name,
            kind,
            restriction: user.restriction_profile.clone().filter(|r| !r.is_empty()),
            protected: user.protected,
            can_be_account: kind == PersonKind::Member,
            becomes,
            profile: profile.as_ref().map(|p| p.0),
            profile_name: profile.map(|p| p.1),
            found_again: earlier.is_some(),
            limits,
            counts: None,
        });
    }
    mi.checked(generation, |c| c.people = true);
    // What each watched, in counts: as each sees it on Plex.
    let mut found = Found::default();
    for person in &mut people {
        let read_as = if person.kind == PersonKind::You {
            Some(read_with.clone())
        } else if person.protected {
            None
        } else {
            let (uuid, _) = user_ids.get(&person.plex_user).cloned().unwrap_or_default();
            match mi.switch_to(&token, generation, &chosen.info.id, &person.plex_user, &uuid, None).await {
                Ok(theirs) => Some(theirs),
                Err(err) => {
                    tracing::info!("a Home user's history couldn't be counted: {err}");
                    None
                }
            }
        };
        let Some(read_as) = read_as else { continue };
        // Only the libraries shared with them; one Plex won't open for them
        // is left out of their counts, never the plan's end.
        let theirs: Vec<PlanLibrary> = libraries
            .iter()
            .filter(|l| person.limits.sections.as_ref().is_none_or(|s| s.contains(&l.section)))
            .cloned()
            .collect();
        let counts = counts_of(server, &read_as, &theirs).await;
        found.watched += counts.watched;
        found.in_progress += counts.in_progress;
        found.ratings += counts.ratings;
        person.counts = Some(counts);
    }
    mi.checked(generation, |c| c.watched = true);
    let plan = Plan { server: chosen.info.clone(), libraries, people, friends, found };
    Ok(Looked { plan, samples, users: user_ids })
}

/// What `token`'s user watched, in counts, across the libraries.
async fn counts_of(server: &PlexServer, token: &Secret, libraries: &[PlanLibrary]) -> Counts {
    let mut counts = Counts::default();
    for library in libraries.iter().filter(|l| l.kind != "photos") {
        let (_, kind) = types_of(&library.kind);
        let count = async |filter| match server.count(token, &library.section, kind, Some(filter)).await {
            Ok(n) => n,
            Err(err) => {
                tracing::info!("a Plex library's history couldn't be counted for one of its people: {err}");
                0
            }
        };
        counts.watched += count("unwatched=0").await;
        counts.in_progress += count("inProgress=1").await;
        counts.ratings += count("userRating>>=0").await;
    }
    counts
}

/// The home folder, to look for Plex's folders in.
fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

impl MovingIn {
    /// The other profiles of the account of the administrator moving in,
    /// to offer joining.
    async fn session_account_profiles(&self) -> Option<Vec<(Uuid, String)>> {
        let account = self.session().admin?;
        let profiles = self.inner.accounts.account_profiles(account).await.ok()?;
        Some(profiles.into_iter().filter(|p| !p.main).map(|p| (p.id, p.name)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kid(preset: Option<&str>) -> HomeUser {
        HomeUser {
            id: 7,
            title: "Kid".into(),
            restricted: true,
            restriction_profile: preset.map(str::to_owned),
            ..HomeUser::default()
        }
    }

    #[test]
    fn plexs_presets_and_filters_become_limits() {
        let filters = UserFilters {
            id: 7,
            home: true,
            movies: "label=Kids&label!=Scary%2CGory&contentRating=G".into(),
            television: "label!=Scary".into(),
            ..UserFilters::default()
        };
        let limits = limits_of(&kid(Some("older_kid")), Some(&filters), Some(&vec!["1".into()]), "US");
        // The lower of the preset's 11 and G's 0.
        assert_eq!(limits.age, Some(0));
        assert_eq!(limits.shown, ["Kids"]);
        assert_eq!(limits.hidden, ["Gory", "Scary"]);
        assert_eq!(limits.sections, Some(vec!["1".into()]));
        assert_eq!(limits.not_kept, ["content_rating_filter", "filters_by_type"]);
        let none = limits_of(&kid(None), None, None, "US");
        assert_eq!(none, PlanLimits::default());
        // A member Plex shares one library with sees that one.
        let member = HomeUser { restricted: false, ..kid(None) };
        let shared = UserFilters { id: 7, home: true, ..UserFilters::default() };
        assert_eq!(limits_of(&member, Some(&shared), Some(&vec!["2".into()]), "US").sections, Some(vec!["2".into()]));
        // Plex's limits unread: nothing opens.
        let unread = limits_unread(&kid(Some("little_kid")));
        assert_eq!((unread.sections, unread.age), (Some(Vec::new()), Some(5)));
        assert_eq!(unread.not_kept, ["plex_limits_unread"]);
    }

    #[test]
    fn a_preset_and_filters_take_the_lower_age() {
        let filters = |rule: &str| UserFilters {
            id: 7,
            home: true,
            movies: rule.into(),
            television: rule.into(),
            all_libraries: true,
            ..UserFilters::default()
        };
        // A custom filter older than the preset: the preset's.
        let limits = limits_of(&kid(Some("little_kid")), Some(&filters("contentRating=G,PG,PG-13")), None, "US");
        assert_eq!(limits.age, Some(5));
        assert!(limits.not_kept.is_empty(), "{:?}", limits.not_kept);
        // Younger: the filter's, exactly, and nothing said.
        let limits = limits_of(&kid(Some("teen")), Some(&filters("contentRating=G,PG")), None, "US");
        assert_eq!(limits.age, Some(10));
        assert!(limits.not_kept.is_empty(), "{:?}", limits.not_kept);
        // No preset: the filter's.
        let limits = limits_of(&kid(None), Some(&filters("contentRating!=R,NC-17")), None, "US");
        assert_eq!((limits.age, limits.sections, limits.unrated), (Some(13), None, true));
        // The preset's age kept, or the same: its unrated works stay hidden.
        let limits = limits_of(&kid(Some("teen")), Some(&filters("contentRating!=TV-MA,R")), None, "US");
        assert_eq!((limits.age, limits.unrated), (Some(13), true));
        let limits = limits_of(&kid(Some("teen")), Some(&filters("contentRating!=15")), None, "US");
        assert_eq!((limits.age, limits.unrated), (Some(14), false), "a tie: the preset's");
        let limits = limits_of(&kid(Some("little_kid")), Some(&filters("contentRating!=R,NC-17")), None, "US");
        assert_eq!((limits.age, limits.unrated), (Some(5), false));
        // Movies and TV apart: the lower, and said.
        let apart = UserFilters { television: "contentRating=TV-Y,TV-G".into(), ..filters("contentRating=G,PG") };
        let limits = limits_of(&kid(None), Some(&apart), None, "US");
        assert_eq!((limits.age, limits.not_kept.as_slice()), (Some(0), ["filters_by_type".to_owned()].as_slice()));
    }
}

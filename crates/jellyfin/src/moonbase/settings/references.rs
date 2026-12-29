//! A saved id is a filter, never authority to see the referenced item.

use std::collections::HashSet;
use uuid::Uuid;

use super::{BAD, Device, Settings, StatusCode, Value, fields};
use crate::ids::hex;
use crate::{Caller, Jellyfin, JfResult};

const LIBRARIES: &[&str] = &["calendarLibraryIds", "mediaBarLibraryIds", "screensaverLibraryIds"];
const COLLECTIONS: &[&str] = &["mediaBarCollectionIds", "screensaverCollectionIds"];
const GENRES: &[&str] = &["mediaBarExcludedGenres", "screensaverExcludedGenres"];
const STUDIOS: &str = "studiosRowSelectedIds";

fn entries<'a>(name: &str, v: &'a Value) -> Result<Vec<&'a str>, StatusCode> {
    if name == STUDIOS {
        let s = v.as_str().ok_or(BAD)?;
        let parts: Vec<_> = if s.is_empty() { Vec::new() } else { s.split(',').take(129).collect() };
        return (parts.len() <= 128).then_some(parts).ok_or(BAD);
    }
    fields::array(v, if GENRES.contains(&name) { 64 } else { 128 })?.iter().map(|s| s.as_str().ok_or(BAD)).collect()
}

fn encode(name: &str, list: Vec<String>) -> Value {
    if name == STUDIOS { Value::String(list.join(",")) } else { Value::from(list) }
}

pub(super) fn parse(name: &str, v: &Value) -> Result<Value, StatusCode> {
    let mut list = Vec::new();
    for entry in entries(name, v)? {
        let item = if GENRES.contains(&name) {
            if entry.is_empty() || entry.len() > 128 || entry.contains(',') || entry.chars().any(char::is_control) {
                return Err(BAD);
            }
            entry.to_owned()
        } else {
            if !matches!(entry.len(), 32 | 36) {
                return Err(BAD);
            }
            hex(Uuid::try_parse(entry).map_err(|_| BAD)?)
        };
        if !list.contains(&item) {
            list.push(item);
        }
    }
    Ok(encode(name, list))
}

// Cache only for this request. A normal full upload has eight empty filters
// and needs no catalog queries.
#[derive(Default)]
struct Visible {
    libraries: HashSet<String>,
    collections: HashSet<String>,
    studios: HashSet<String>,
    genres: HashSet<String>,
}

impl Visible {
    fn set(&mut self, name: &str) -> Option<&mut HashSet<String>> {
        if LIBRARIES.contains(&name) {
            Some(&mut self.libraries)
        } else if COLLECTIONS.contains(&name) {
            Some(&mut self.collections)
        } else if name == STUDIOS {
            Some(&mut self.studios)
        } else if GENRES.contains(&name) {
            Some(&mut self.genres)
        } else {
            None
        }
    }

    async fn restrict(&mut self, jf: &Jellyfin, caller: &Caller) -> JfResult<()> {
        let catalog = &jf.inner.catalog;
        let profile = caller.token.profile;
        let access = &caller.limits.access;
        if !self.libraries.is_empty() || !self.collections.is_empty() {
            self.libraries = crate::items::libraries(jf, caller).await?.iter().map(|l| hex(l.id)).collect();
        }
        for id in std::mem::take(&mut self.collections) {
            let Some(c) = catalog.collection(Uuid::try_parse(&id).map_err(|_| crate::JfError::Internal)?).await? else {
                continue;
            };
            if c.builtin.is_none()
                && self.libraries.contains(&hex(c.library))
                && (caller.token.role.is_admin() || catalog.collection_shown_to(access, profile, &c).await?)
            {
                self.collections.insert(id);
            }
        }
        if !self.genres.is_empty() {
            self.genres = catalog.tag_names(access, "genre").await?.into_iter().collect();
        }
        if !self.studios.is_empty() {
            self.studios = catalog.tag_names(access, "studio").await?.iter().map(|s| jf.name_id("studio", s)).collect();
        }
        Ok(())
    }
}

pub(super) async fn filter(
    jf: &Jellyfin,
    caller: &Caller,
    settings: &mut Settings,
    writing: bool,
) -> Result<(), StatusCode> {
    let mut visible = Visible::default();
    for (_, device) in Device::ALL {
        for (name, value) in device.slot(settings) {
            if let Some(set) = visible.set(name) {
                set.extend(entries(name, value)?.into_iter().map(str::to_owned));
            }
        }
    }
    visible.restrict(jf, caller).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    for (_, device) in Device::ALL {
        for (name, value) in device.slot(settings) {
            let Some(set) = visible.set(name) else { continue };
            let items = entries(name, value)?;
            if items.iter().all(|s| set.contains(*s)) {
                continue;
            }
            if writing {
                return Err(BAD);
            }
            *value = encode(name, items.into_iter().filter(|s| set.contains(*s)).map(str::to_owned).collect());
        }
    }
    Ok(())
}

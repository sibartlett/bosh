//! A saved id is a filter, never authority to see the referenced item.

use std::collections::HashSet;
use uuid::Uuid;

use super::{BAD, Device, Settings, StatusCode, Value, fields};
use crate::ids::hex;
use crate::{Caller, Jellyfin, JfResult};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Library,
    Collection,
    Genre,
    Studio,
}

pub(super) fn kind(name: &str) -> Option<Kind> {
    match name {
        "calendarLibraryIds" | "mediaBarLibraryIds" | "screensaverLibraryIds" => Some(Kind::Library),
        "mediaBarCollectionIds" | "screensaverCollectionIds" => Some(Kind::Collection),
        "mediaBarExcludedGenres" | "screensaverExcludedGenres" => Some(Kind::Genre),
        "studiosRowSelectedIds" => Some(Kind::Studio),
        _ => None,
    }
}

fn entries(kind: Kind, v: &Value) -> Result<Vec<&str>, StatusCode> {
    if kind == Kind::Studio {
        let s = v.as_str().ok_or(BAD)?;
        let parts: Vec<_> = if s.is_empty() { Vec::new() } else { s.split(',').take(129).collect() };
        return (parts.len() <= 128).then_some(parts).ok_or(BAD);
    }
    fields::array(v, if kind == Kind::Genre { 64 } else { 128 })?.iter().map(|s| s.as_str().ok_or(BAD)).collect()
}

fn encode(kind: Kind, list: Vec<String>) -> Value {
    if kind == Kind::Studio { Value::String(list.join(",")) } else { Value::from(list) }
}

pub(super) fn parse(kind: Kind, v: &Value) -> Result<Value, StatusCode> {
    let mut list = Vec::new();
    for entry in entries(kind, v)? {
        let item = if kind == Kind::Genre {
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
    Ok(encode(kind, list))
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
    fn set(&mut self, kind: Kind) -> &mut HashSet<String> {
        match kind {
            Kind::Library => &mut self.libraries,
            Kind::Collection => &mut self.collections,
            Kind::Studio => &mut self.studios,
            Kind::Genre => &mut self.genres,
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
    caller: &mut Caller,
    settings: &mut Settings,
    writing: bool,
) -> Result<(), StatusCode> {
    if !writing {
        super::layout::saved_references(settings, &[])?;
    }
    let mut visible = Visible::default();
    for (_, device) in Device::ALL {
        for (name, value) in device.slot(settings) {
            if let Some(kind) = kind(name) {
                visible.set(kind).extend(entries(kind, value)?.into_iter().map(str::to_owned));
            }
        }
    }
    if visible.libraries.is_empty()
        && visible.collections.is_empty()
        && visible.genres.is_empty()
        && visible.studios.is_empty()
    {
        return Ok(());
    }
    if writing {
        // Refresh the limits after acquiring the writer, even for a slow upload.
        caller.limits = jf.limits_of(&caller.token).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    visible.restrict(jf, caller).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    for (_, device) in Device::ALL {
        for (name, value) in device.slot(settings) {
            let Some(kind) = kind(name) else { continue };
            let set = visible.set(kind);
            let items = entries(kind, value)?;
            if items.iter().all(|s| set.contains(*s)) {
                continue;
            }
            if writing {
                return Err(BAD);
            }
            *value = encode(kind, items.into_iter().filter(|s| set.contains(*s)).map(str::to_owned).collect());
        }
    }
    Ok(())
}

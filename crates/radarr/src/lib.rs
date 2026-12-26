//! The `radarr` integration
//! ([automation.md](../../../specs/automation.md#phase-7-requests-through-radarr-and-sonarr)):
//! Radarr, a `Fulfiller` for movies, through its v3 API. A movie is found
//! by its TMDB id, added from Radarr's own look-up into the connection's
//! root folder and quality profile, monitored and searched for by its id,
//! and taken out without its files. What both services share (opening,
//! health, the queue, history and searches) is [`servarr`]'s.

use std::sync::Arc;

use automation_api::{
    Add, CommandId, EpisodeState, Event, Fulfiller, FulfillerError, Kind, Part, QualityProfile, Queued, Result,
    RootFolder, Searching, TEXT_AT_MOST, TITLES_AT_MOST, Title, TitleId, TitleIds,
};
use integrations::{
    BoxFuture, Config, ConnectionContext, Integration, Limits, Method, OpenError, Opened, Role, Secrets,
};
use schemars::Schema;
use serde::Deserialize;
use serde_json::{Value, json};
use servarr::{ANSWER_AT_MOST, App, Chosen, Client, FulfillerConnection, TITLES_ANSWER_AT_MOST, bounded, millis};
use url::Url;

/// The `radarr` integration.
#[derive(Debug, Clone, Copy, Default)]
pub struct Radarr;

impl Integration for Radarr {
    fn id(&self) -> &'static str {
        App::Radarr.id()
    }

    fn roles(&self) -> &'static [Role] {
        &[Role::Fulfiller]
    }

    fn config_schema(&self) -> Schema {
        servarr::config_schema(App::Radarr)
    }

    fn limits(&self) -> Limits {
        servarr::limits()
    }

    /// Radarr's address, usually on the local network.
    fn address(&self, config: &Config, _secrets: &Secrets) -> Option<Url> {
        servarr::address(config)
    }

    fn open<'a>(
        &'a self,
        cx: ConnectionContext,
        config: Config,
        secrets: Secrets,
    ) -> BoxFuture<'a, Result<Opened, OpenError>> {
        Box::pin(async move {
            let opening = servarr::open(App::Radarr, &cx, &config, &secrets).await?;
            let movies = Arc::new(Movies { client: opening.client.clone(), chosen: opening.chosen.clone() });
            let connection = FulfillerConnection {
                fulfiller: movies,
                client: opening.client,
                chosen: opening.chosen,
                roles: cx.roles,
            };
            Ok(Opened { connection: Arc::new(connection), summary: opening.summary })
        })
    }
}

/// A movie as Radarr lists it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireMovie {
    id: i64,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    year: Option<i32>,
    #[serde(default)]
    tmdb_id: Option<u64>,
    #[serde(default)]
    imdb_id: Option<String>,
    #[serde(default)]
    monitored: bool,
    #[serde(default)]
    has_file: bool,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    added: Option<String>,
}

impl WireMovie {
    fn into_title(self) -> Title {
        Title {
            id: self.id,
            kind: Kind::Movies,
            ids: TitleIds {
                tmdb: self.tmdb_id.filter(|id| *id > 0),
                tvdb: None,
                imdb: self.imdb_id.map(|id| bounded(&id, 20)).filter(|id| !id.is_empty()),
            },
            name: self.title.map(|t| bounded(&t, TEXT_AT_MOST)).unwrap_or_default(),
            year: self.year.filter(|y| *y > 0),
            monitored: self.monitored,
            has_file: self.has_file,
            seasons: Vec::new(),
            path: self.path.map(|p| bounded(&p, TEXT_AT_MOST)),
            added: millis(self.added.as_deref()),
        }
    }
}

/// The connection's `Fulfiller` role.
struct Movies {
    client: Arc<Client>,
    chosen: Chosen,
}

impl Fulfiller for Movies {
    fn kind(&self) -> Kind {
        Kind::Movies
    }

    fn root_folders(&self) -> BoxFuture<'_, Result<Vec<RootFolder>>> {
        Box::pin(self.client.root_folders())
    }

    fn quality_profiles(&self) -> BoxFuture<'_, Result<Vec<QualityProfile>>> {
        Box::pin(self.client.quality_profiles())
    }

    /// By its TMDB id, the only one Radarr finds its movies by.
    fn title<'a>(&'a self, ids: &'a TitleIds) -> BoxFuture<'a, Result<Option<Title>>> {
        Box::pin(async move {
            let Some(tmdb) = ids.tmdb else { return Ok(None) };
            let query = tmdb.to_string();
            // A Radarr that doesn't filter answers every movie: what it
            // answers is checked against what was asked for.
            let found: Vec<WireMovie> =
                self.client.get(&["movie"], &[("tmdbId", &query)], TITLES_ANSWER_AT_MOST).await?;
            Ok(found.into_iter().find(|m| m.tmdb_id == Some(tmdb)).map(WireMovie::into_title))
        })
    }

    fn titles(&self) -> BoxFuture<'_, Result<Vec<Title>>> {
        Box::pin(async move {
            let found: Vec<WireMovie> = self.client.get(&["movie"], &[], TITLES_ANSWER_AT_MOST).await?;
            Ok(found.into_iter().take(TITLES_AT_MOST).map(WireMovie::into_title).collect())
        })
    }

    /// None, of a movie it has.
    fn episodes(&self, title: TitleId) -> BoxFuture<'_, Result<Vec<EpisodeState>>> {
        Box::pin(async move {
            let id = title.to_string();
            self.client.get::<Value>(&["movie", &id], &[], ANSWER_AT_MOST).await?;
            Ok(Vec::new())
        })
    }

    /// From Radarr's own look-up by TMDB id, monitored, searched for at
    /// once if asked.
    fn add<'a>(&'a self, add: &'a Add) -> BoxFuture<'a, Result<Title>> {
        Box::pin(async move {
            if let Some(there) = self.title(&add.ids).await? {
                return Err(FulfillerError::Exists(there.id));
            }
            let tmdb = add.ids.tmdb.ok_or(FulfillerError::NotFound)?.to_string();
            let found: Value =
                self.client.get(&["movie", "lookup", "tmdb"], &[("tmdbId", &tmdb)], ANSWER_AT_MOST).await?;
            let Value::Object(mut movie) = found else {
                return Err(FulfillerError::Malformed("movie/lookup/tmdb".into()));
            };
            if movie.get("tmdbId").and_then(Value::as_u64) != add.ids.tmdb {
                return Err(FulfillerError::NotFound);
            }
            movie.remove("id");
            movie.insert("qualityProfileId".into(), json!(self.chosen.quality_profile));
            let folder = add.root_folder.as_deref().unwrap_or(&self.chosen.root_folder);
            movie.insert("rootFolderPath".into(), json!(folder));
            movie.insert("monitored".into(), json!(true));
            if !movie.get("minimumAvailability").is_some_and(Value::is_string) {
                movie.insert("minimumAvailability".into(), json!("released"));
            }
            movie.insert("addOptions".into(), json!({ "monitor": "movieOnly", "searchForMovie": add.search }));
            let added: WireMovie = self.client.send(Method::POST, &["movie"], &Value::Object(movie)).await?;
            Ok(added.into_title())
        })
    }

    fn monitor<'a>(&'a self, title: TitleId, _part: &'a Part, monitored: bool) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let body = json!({ "movieIds": [title], "monitored": monitored });
            self.client.send_only(Method::PUT, &["movie", "editor"], &body).await
        })
    }

    fn search<'a>(&'a self, title: TitleId, _part: &'a Part) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move { self.client.command(&json!({ "name": "MoviesSearch", "movieIds": [title] })).await })
    }

    fn rescan(&self, title: TitleId) -> BoxFuture<'_, Result<CommandId>> {
        Box::pin(async move { self.client.command_id(&json!({ "name": "RescanMovie", "movieId": title })).await })
    }

    fn running(&self, command: CommandId) -> BoxFuture<'_, Result<bool>> {
        Box::pin(self.client.running(command))
    }

    fn remove(&self, title: TitleId) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let id = title.to_string();
            let query = [("deleteFiles", "false"), ("addImportExclusion", "false")];
            self.client.delete(&["movie", &id], &query).await
        })
    }

    fn queue(&self) -> BoxFuture<'_, Result<Vec<Queued>>> {
        Box::pin(self.client.queue())
    }

    fn history(&self, since: i64) -> BoxFuture<'_, Result<Vec<Event>>> {
        Box::pin(self.client.history(since))
    }

    fn searching(&self) -> BoxFuture<'_, Result<Vec<Searching>>> {
        Box::pin(self.client.searching())
    }
}

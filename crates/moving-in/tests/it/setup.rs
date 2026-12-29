//! What the move's tests start their server with: the integrations it
//! knows, its scanner, and TMDB's stand-in where matching is what's tested.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use catalog::Catalog;
use context::Context;
use integrations::{Connections, Registry};
use metadata_tmdb::Tmdb;
use metadata_tmdb::fake::FakeTmdb;
use moving_in::fake::FakeTitle;
use moving_in::{Change, MoveStateName};
use tokio::sync::broadcast;

use crate::plex::Server;

pub(crate) async fn owner(accounts: &accounts::Accounts) -> accounts::Me {
    let code = accounts.setup_code().await.unwrap().unwrap();
    let device = accounts::Device { user_agent: "test".into(), ..Default::default() };
    accounts.setup(&code, "Alex", "a strong password for alex", None, &device).await.unwrap().me
}

/// This computer's files, and TMDB as `tmdb` answers for it.
pub(crate) fn registry(tmdb: Option<&FakeTmdb>) -> Registry {
    let mut registry = Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    if let Some(tmdb) = tmdb {
        registry.register(Arc::new(Tmdb::at(tmdb.api()))).unwrap();
    }
    registry
}

/// The scanner, and with TMDB the matcher its scans queue, as the server
/// has them.
pub(crate) fn scanner(
    context: &Context,
    catalog: &Catalog,
    connections: &Connections,
    tmdb: Option<&FakeTmdb>,
) -> (Arc<scan::Scanner>, Option<Arc<metadata::Matcher>>) {
    let follow_ups = tmdb.map(|_| scan::FollowUp::Library(metadata::MATCH)).into_iter().collect();
    let (context, catalog, connections) = (context.clone(), catalog.clone(), connections.clone());
    let matcher = tmdb.map(|_| metadata::Matcher::new(context.clone(), catalog.clone(), connections.clone()));
    (scan::Scanner::with_follow_ups(context, catalog, connections, follow_ups, None), matcher)
}

pub(crate) fn title(
    section: &str,
    key: &str,
    kind: u8,
    name: &str,
    guid: &str,
    file: Option<(&str, i64)>,
) -> FakeTitle {
    FakeTitle {
        section: section.to_owned(),
        rating_key: key.to_owned(),
        kind,
        title: name.to_owned(),
        year: None,
        guids: vec![guid.to_owned()],
        show: None,
        season: None,
        episode: None,
        file: file.map(|(f, s)| (f.to_owned(), s)),
        ..FakeTitle::default()
    }
}

impl Server {
    /// A step can spend Plex's whole request budget between two polls.
    /// Give the next step a fresh window as soon as the move reports progress.
    pub(crate) async fn progress(&self, changes: &mut broadcast::Receiver<Change>, state: MoveStateName) {
        while let Ok(change) = changes.recv().await {
            if change.state == state {
                break;
            }
            self.clock.advance(moving_in::plex::limits().window);
        }
    }

    /// Runs `sql` in a write of its own.
    pub(crate) async fn execute(&self, sql: &'static str) {
        self.execute_made(sql.to_owned()).await;
    }

    /// [`Self::execute`], for SQL a test puts together.
    pub(crate) async fn execute_made(&self, sql: String) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }
}

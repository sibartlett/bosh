//! The api crate's integration tests, in one program so it links once:
//! each module is an area (specs/practices.md#testing).

mod access;
mod activity;
mod activity_now;
mod address;
mod artwork;
mod attention;
mod auth;
mod automation;
mod background;
mod backups;
mod bench;
mod cast;
mod collections;
mod connections;
mod downloads;
mod forget;
mod household;
mod libraries;
mod limits;
mod live;
mod live_recordings;
mod live_watch;
mod log_secrets;
mod logos;
mod logs;
mod moving_in;
mod my_list;
mod not_here;
mod paging;
mod parts;
mod passkeys;
mod people;
mod places;
mod play;
mod profile_named;
mod proxies_setting;
mod push;
mod queue;
mod related;
mod remote;
mod replaced_sign_in;
mod requests;
mod requests_rows;
mod routes;
mod schedules_direct;
mod search;
// The accounts' tests' passkey authenticator.
mod shows;
mod shows_playing;
#[path = "../../../accounts/tests/it/soft_passkey.rs"]
mod soft_passkey;
mod sso;
mod tailscale;
mod task_runs;
mod told;
mod trusted_proxies;
mod two_step;
mod watched;
mod works;

/// The empty database of a test's own server, in its folder.
async fn database(dir: &std::path::Path) -> db::Db {
    db::migrated(&dir.join("bosh.db")).await
}

/// A test's server: its API, whose routes are put together once, at the
/// first request, as a running server's are. Putting them together takes
/// longer than most requests do in a test build, so [`Served::router`]
/// stands in for [`api::Api::router`], which does it at each call.
struct Served {
    api: api::Api,
    router: std::sync::OnceLock<axum::Router>,
}

impl Served {
    fn router(&self) -> axum::Router {
        self.router.get_or_init(|| self.api.router()).clone()
    }

    /// The server with another part, its routes put together again.
    fn with(self, part: impl FnOnce(api::Api) -> api::Api) -> Self {
        part(self.api).into()
    }
}

impl From<api::Api> for Served {
    fn from(api: api::Api) -> Self {
        Self { api, router: std::sync::OnceLock::new() }
    }
}

impl std::ops::Deref for Served {
    type Target = api::Api;

    fn deref(&self) -> &api::Api {
        &self.api
    }
}

/// Signed in as whoever [`as_viewer`] wrote in the request.
struct As;

#[allow(clippy::unwrap_used)]
impl api::Auth for As {
    fn viewer<'a>(
        &'a self,
        headers: &'a axum::http::HeaderMap,
    ) -> std::pin::Pin<Box<dyn Future<Output = Option<api::Viewer>> + Send + 'a>> {
        let viewer = headers.get("x-as").map(|v| {
            let (account, profile, admin): (uuid::Uuid, uuid::Uuid, bool) =
                serde_json::from_slice(v.as_bytes()).unwrap();
            api::Viewer { account, profile, admin }
        });
        Box::pin(std::future::ready(viewer))
    }
}

/// `request` made by `viewer`, or by nobody signed in.
#[allow(clippy::unwrap_used)]
fn as_viewer(request: axum::http::request::Builder, viewer: Option<api::Viewer>) -> axum::http::request::Builder {
    match viewer {
        Some(v) => request.header("x-as", serde_json::to_string(&(v.account, v.profile, v.admin)).unwrap()),
        None => request,
    }
}

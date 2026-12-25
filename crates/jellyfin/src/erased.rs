//! axum's `get`, `post` and `delete` for this crate's routes, with each
//! handler's type erased as it's registered, so the crate compiles in less
//! time and memory: as the `api` crate's are, and why, in its own
//! [`erased.rs`](../../api/src/erased.rs).

use std::sync::Arc;

use axum::extract::Request;
use axum::handler::Handler;
use axum::response::Response;
use axum::routing::{self, MethodRouter};
use futures_util::future::BoxFuture;

use crate::Jellyfin;

/// Any handler, called through a pointer. It answers with the future axum's
/// own handlers do, so erasing one boxes nothing more.
#[derive(Clone)]
pub(crate) struct Erased(Arc<dyn Fn(Request, Jellyfin) -> BoxFuture<'static, Response> + Send + Sync>);

impl Handler<(), Jellyfin> for Erased {
    type Future = BoxFuture<'static, Response>;

    fn call(self, request: Request, state: Jellyfin) -> Self::Future {
        (self.0)(request, state)
    }
}

/// `handler` erased, for a route's second method and those after it:
/// `get(item).delete(erased(delete_item))`.
pub(crate) fn erased<T>(handler: impl Handler<T, Jellyfin, Future = BoxFuture<'static, Response>>) -> Erased {
    Erased(Arc::new(move |request, state| handler.clone().call(request, state)))
}

pub(crate) fn get<T>(
    handler: impl Handler<T, Jellyfin, Future = BoxFuture<'static, Response>>,
) -> MethodRouter<Jellyfin> {
    routing::get(erased(handler))
}

pub(crate) fn post<T>(
    handler: impl Handler<T, Jellyfin, Future = BoxFuture<'static, Response>>,
) -> MethodRouter<Jellyfin> {
    routing::post(erased(handler))
}

pub(crate) fn delete<T>(
    handler: impl Handler<T, Jellyfin, Future = BoxFuture<'static, Response>>,
) -> MethodRouter<Jellyfin> {
    routing::delete(erased(handler))
}

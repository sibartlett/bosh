//! Handlers with their types erased as they're registered, so the server
//! builds in a reasonable time.
//!
//! axum wraps each handler in several services that name its type. For every
//! one, rustc proves again that the handler's future, with all it awaits, is
//! `Send`. With hundreds of handlers that was more than half of the time this
//! crate took to compile, on one core, again after nearly any change. Erased
//! first, a handler is proven once and all of them share axum's services.

use axum::extract::Request;
use axum::handler::Handler;
use axum::response::Response;
use axum::routing::MethodRouter;
use futures_util::future::BoxFuture;
use utoipa::openapi::HttpMethod;
use utoipa::openapi::path::{Operation, Paths};
use utoipa_axum::PathItemExt;

use crate::AppState;

/// Any handler, called through a pointer. It answers with the future axum's
/// own handlers do, so erasing one boxes nothing more.
#[derive(Clone, Copy)]
pub(crate) struct Erased(pub(crate) fn(Request, AppState) -> BoxFuture<'static, Response>);

impl Handler<(), AppState> for Erased {
    type Future = BoxFuture<'static, Response>;

    fn call(self, request: Request, state: AppState) -> Self::Future {
        (self.0)(request, state)
    }
}

/// Adds a handler to a router and its documentation to `paths`. A function
/// rather than part of [`routes!`], so the functions that call that many
/// times keep their stack small.
pub(crate) fn add(
    router: MethodRouter<AppState>,
    paths: &mut Paths,
    (path, operation, methods): (String, Operation, Vec<HttpMethod>),
    handler: Erased,
) -> MethodRouter<AppState> {
    let router = methods.iter().fold(router, |router, method| router.on(method.to_method_filter(), handler));
    paths.add_path_operation(&path, methods, operation);
    router
}

/// [`utoipa_axum::routes!`], with the handlers [`Erased`]. It takes the paths
/// and schemas from an internal arm of that macro, and does the rest as it
/// does: compare the two when moving to a new version.
macro_rules! routes {
    ($($handler:path),+ $(,)?) => {{
        let mut paths = utoipa::openapi::path::Paths::new();
        let mut schemas = Vec::<(String, utoipa::openapi::RefOr<utoipa::openapi::schema::Schema>)>::new();
        let mut router = axum::routing::MethodRouter::new();
        $(
            let documented = utoipa_axum::routes!(@resolve_types $handler : schemas);
            let handler = $crate::erased::Erased(|request, state| axum::handler::Handler::call($handler, request, state));
            router = $crate::erased::add(router, &mut paths, documented, handler);
        )+
        (schemas, paths, router)
    }};
}
pub(crate) use routes;

//! The language a request is answered in
//! ([api.md](../../../specs/api.md#languages)): chosen once, as it comes
//! in, and put on it for handlers ([`Lang`]); errors are written in it on
//! the way out ([`localized`]).

use std::convert::Infallible;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderMap, header};
use axum::response::Response;

use crate::AppState;
use crate::error::ApiError;

/// The language of the request: a handler that writes words takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lang(pub &'static str);

impl Lang {
    pub(crate) fn t(self, key: &str) -> String {
        i18n::t(self.0, key)
    }

    pub(crate) fn t_with(self, key: &str, values: &[(&str, &str)]) -> String {
        i18n::t_with(self.0, key, values)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Lang {
    type Rejection = Infallible;

    /// The language [`choose`] put on the request; a request that didn't
    /// pass through it (a test's) goes by its `Accept-Language` alone.
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        Ok(parts
            .extensions
            .get::<Lang>()
            .copied()
            .unwrap_or_else(|| Lang(i18n::asked(None, None, accept_language(&parts.headers)).unwrap_or(i18n::ENGLISH))))
    }
}

fn accept_language(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::ACCEPT_LANGUAGE).and_then(|value| value.to_str().ok())
}

/// The request's language (web.md#languages): that of the profile its
/// session cookie opens ([`for_profile`]), else the first of its
/// `Accept-Language` the server has, else the server's language, else
/// English.
pub(crate) async fn choose(state: &AppState, headers: &HeaderMap) -> Lang {
    // With English alone there's nothing for a profile to choose, so its
    // languages aren't read on every request.
    let profile = match crate::auth::session_token(headers).filter(|_| i18n::LANGUAGES.len() > 1) {
        Some(token) => state.accounts.session_languages(token).await.unwrap_or_else(|err| {
            tracing::warn!("a session's languages can't be read, so the request's alone choose: {err}");
            None
        }),
        None => None,
    };
    Lang(for_profile(state, profile.as_ref(), accept_language(headers)).await)
}

/// The language words for a profile (`languages`; none for no one) are
/// written in, of those the server has: its own language, the server's
/// where it chose none; else the one it chose for when Bosh isn't in its
/// own; else the device's (`accept_language`); else the server's language,
/// else English.
pub(crate) async fn for_profile(
    state: &AppState,
    languages: Option<&accounts::household::Languages>,
    accept_language: Option<&str>,
) -> &'static str {
    // Read once, and only where it's wanted.
    let mut server = None;
    let (own, interface) = match languages {
        Some(languages) => {
            let own = match languages.own.as_deref() {
                Some(own) => Some(own),
                None => *server.insert(server_has(state).await),
            };
            (own, languages.interface.as_deref())
        }
        None => (None, None),
    };
    if let Some(language) = i18n::asked(own, interface, accept_language) {
        return language;
    }
    let server = match server {
        Some(read) => read,
        None => server_has(state).await,
    };
    server.unwrap_or(i18n::ENGLISH)
}

/// The server's language, as the catalogs have it, else English: read
/// once, and again after Settings → Server changes it
/// ([`forget_server_language`]).
pub(crate) async fn server_language(state: &AppState) -> &'static str {
    server_has(state).await.unwrap_or(i18n::ENGLISH)
}

/// The server's language, where the server has its words.
async fn server_has(state: &AppState) -> Option<&'static str> {
    let setting = async { state.catalog.defaults().await.map(|defaults| defaults.language) };
    state.server_language().get_or_read(setting).await.unwrap_or_else(|err| {
        tracing::warn!("the server's language can't be read: {err}");
        None
    })
}

/// Reads the server's language again at the next request that needs it.
pub(crate) fn forget_server_language(state: &AppState) {
    state.server_language().forget();
}

/// `response`, with an error's words written in `language`.
pub(crate) fn localized(response: Response, language: Lang) -> Response {
    localized_for(response, language, None)
}

/// [`localized`], with the request's id in the error's body
/// (`request_id`), so a client can point an administrator at its lines in
/// the log.
pub(crate) fn localized_for(response: Response, language: Lang, request: Option<context::RequestId>) -> Response {
    let Some(error) = response.extensions().get::<ApiError>() else { return response };
    let mut body = error.body(language.0);
    if let (Some(request), Some(map)) = (request, body.as_object_mut()) {
        map.insert("request_id".to_owned(), request.to_string().into());
    }
    let (mut parts, _) = response.into_parts();
    parts.headers.remove(header::CONTENT_LENGTH);
    let body = serde_json::to_vec(&body).unwrap_or_default();
    Response::from_parts(parts, axum::body::Body::from(body))
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use http_body_util::BodyExt;

    use super::*;
    use crate::error::ErrorCode;

    #[tokio::test]
    async fn an_errors_words_are_written_again_and_other_answers_left_alone() {
        let error = ApiError::new(ErrorCode::NotFound, "errors.notFound").into_response();
        let written = localized(error, Lang("en"));
        assert_eq!(written.status(), StatusCode::NOT_FOUND);
        assert!(written.headers().get(header::CONTENT_LENGTH).is_none(), "the length is the new body's");
        let body = written.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["message"], "There's nothing here.");

        let other = localized((StatusCode::OK, "as it is").into_response(), Lang("en"));
        assert_eq!(other.into_body().collect().await.unwrap().to_bytes(), "as it is");
    }

    #[tokio::test]
    async fn a_request_that_skipped_the_layer_goes_by_its_header() {
        let request = axum::http::Request::builder().header("accept-language", "de, en;q=0.1").body(()).unwrap();
        let (mut parts, ()) = request.into_parts();
        assert_eq!(Lang::from_request_parts(&mut parts, &()).await.unwrap(), Lang("en"));
        parts.extensions.insert(Lang("en"));
        assert_eq!(Lang::from_request_parts(&mut parts, &()).await.unwrap(), Lang("en"));
    }
}

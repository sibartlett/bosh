//! What sets a setting outside Settings, which then only shows it
//! ([ops.md](../../../specs/ops.md#settings-from-the-environment)).

use serde::Serialize;
use utoipa::ToSchema;

/// What sets something outside Settings, which then can't change it.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SetBy {
    /// `bosh.toml`.
    File,
    /// A variable in the server's environment.
    Environment,
    /// A flag where the server is started.
    Flag,
}

impl From<proxies::SetBy> for SetBy {
    fn from(set_by: proxies::SetBy) -> Self {
        match set_by {
            proxies::SetBy::File => Self::File,
            proxies::SetBy::Environment => Self::Environment,
            proxies::SetBy::Flag => Self::Flag,
        }
    }
}

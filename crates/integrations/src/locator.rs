//! How a role says where others (the server, the transcoder, a client) can
//! read a file or a live stream
//! ([integrations.md](../../../specs/integrations.md#locators-and-the-read-proxy)).

use std::path::PathBuf;

use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Locator {
    /// A path this computer can open.
    Path(PathBuf),
    /// An address the reader may fetch itself, until `expires`
    /// (milliseconds since 1970). It goes to a client only where the owner
    /// allowed direct links for the connection, and only when it holds
    /// nothing but a short-lived grant.
    Url { url: Url, expires: Option<i64> },
    /// Read through the server's read proxy: always so for the transcoder
    /// when the address holds a secret, so no credential is in a command
    /// line.
    Proxy,
}

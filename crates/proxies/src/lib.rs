//! Who a request came from: the client's own address, and the scheme and
//! host it asked for, as one helper reads them for every route
//! ([remote.md](../../../specs/remote.md#setting-it-up)).
//!
//! A connection's peer is the client, unless the peer is a proxy the owner
//! named (`trusted_proxies` in the config file, [ops.md](../../../specs/ops.md#configuration)).
//! Through a named proxy, the client is the first address from the right of
//! its forwarded chain (`X-Forwarded-For`, else `Forwarded`'s `for=`) that
//! isn't a named proxy's, so a client can't name itself by adding to the
//! chain; and `X-Forwarded-Proto` and `X-Forwarded-Host` (else
//! `Forwarded`'s `proto=` and `host=`) say what it asked for. From any
//! other peer those headers are never read.
//!
//! A named proxy that gives no address it can be told by (no header, or
//! `unknown`, or an obfuscated name) gives [`UNKNOWN_CLIENT`]: an outside
//! address, shared by all such clients for the sign-in limits.

use std::convert::Infallible;
use std::fmt;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::str::FromStr;
use std::sync::Arc;

use axum::Router;
use axum::extract::connect_info::ConnectInfo;
use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{Extensions, HeaderMap, HeaderName, header};
use axum::middleware::{self, Next};
use axum::response::Response;

/// The address of a named proxy's client it gave no address for: in
/// RFC 6666's discard-only prefix (`100::/64`), which is no network's, so it
/// counts as away from home everywhere and has no place.
pub const UNKNOWN_CLIENT: IpAddr = IpAddr::V6(Ipv6Addr::new(0x100, 0, 0, 0, 0, 0, 0, 0));

const X_FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");
const X_FORWARDED_HOST: HeaderName = HeaderName::from_static("x-forwarded-host");
const X_FORWARDED_PROTO: HeaderName = HeaderName::from_static("x-forwarded-proto");

/// An address, or a network of them (`10.0.0.0/8`, `fd00::/8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Network {
    /// Its first address: the bits past the prefix are zero.
    address: IpAddr,
    prefix: u8,
}

impl Network {
    /// Whether `ip` is in it. An IPv4-mapped IPv6 address is its IPv4
    /// address, as a dual-stack listener gives it.
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.address, ip.to_canonical()) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => u32::from(net) == mask_v4(u32::from(ip), self.prefix),
            (IpAddr::V6(net), IpAddr::V6(ip)) => u128::from(net) == mask_v6(u128::from(ip), self.prefix),
            _ => false,
        }
    }
}

/// `bits` with those past the first `prefix` cleared.
fn mask_v4(bits: u32, prefix: u8) -> u32 {
    u32::MAX.checked_shl(32 - u32::from(prefix)).map_or(0, |mask| bits & mask)
}

fn mask_v6(bits: u128, prefix: u8) -> u128 {
    u128::MAX.checked_shl(128 - u32::from(prefix)).map_or(0, |mask| bits & mask)
}

impl FromStr for Network {
    type Err = BadNetwork;

    /// An address (`192.0.2.10`, `::1`), or one with a prefix length
    /// (`10.0.0.0/8`, `fd00::/8`). Bits past the prefix are ignored.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = || BadNetwork(text.to_owned());
        let (address, prefix) = match text.trim().split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text.trim(), None),
        };
        let address: IpAddr = address.parse().map_err(|_| bad())?;
        let longest = if address.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(prefix) if prefix.bytes().all(|b| b.is_ascii_digit()) => {
                prefix.parse::<u8>().ok().filter(|p| *p <= longest).ok_or_else(bad)?
            }
            Some(_) => return Err(bad()),
            None => longest,
        };
        // An IPv4-mapped network is its IPv4 one, as addresses are matched.
        if let IpAddr::V6(v6) = address
            && let Some(v4) = v6.to_ipv4_mapped()
            && prefix >= 96
        {
            let prefix = prefix - 96;
            return Ok(Self { address: IpAddr::V4(mask_v4(u32::from(v4), prefix).into()), prefix });
        }
        let address = match address {
            IpAddr::V4(v4) => IpAddr::V4(mask_v4(u32::from(v4), prefix).into()),
            IpAddr::V6(v6) => IpAddr::V6(mask_v6(u128::from(v6), prefix).into()),
        };
        Ok(Self { address, prefix })
    }
}

impl fmt::Display for Network {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.address, self.prefix)
    }
}

/// What isn't an address or a network.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` isn't an address or a network (`192.0.2.10`, `10.0.0.0/8`, `fd00::/8`)")]
pub struct BadNetwork(pub String);

/// The proxies the owner named: none by default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trusted(Vec<Network>);

impl Trusted {
    pub fn new(networks: Vec<Network>) -> Self {
        Self(networks)
    }

    /// Addresses and networks, separated by commas or spaces.
    pub fn parse(list: &str) -> Result<Self, BadNetwork> {
        list.split([',', ' ', '\t', '\n']).filter(|s| !s.is_empty()).map(str::parse).collect::<Result<_, _>>().map(Self)
    }

    /// Whether `ip` is a named proxy's.
    pub fn contains(&self, ip: IpAddr) -> bool {
        self.0.iter().any(|network| network.contains(ip))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn networks(&self) -> &[Network] {
        &self.0
    }
}

/// Who a request came from, as every route reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Client {
    /// The client's own address, when it's known: the connection's peer,
    /// or through a named proxy the address it forwarded
    /// ([`UNKNOWN_CLIENT`] when it gave none). IPv4-mapped IPv6 addresses
    /// are given as IPv4.
    pub address: Option<IpAddr>,
    /// The named proxy it came through, if it did.
    pub proxy: Option<IpAddr>,
    /// The scheme it asked for, `http` or `https`, as a named proxy said.
    pub scheme: Option<&'static str>,
    /// The host (and port) it asked for, as a named proxy said.
    pub host: Option<String>,
}

impl Client {
    /// A client that reached the server itself, at `peer`.
    pub fn direct(peer: Option<IpAddr>) -> Self {
        Self { address: peer.map(|ip| ip.to_canonical()), ..Self::default() }
    }

    /// The client of a connection from `peer` with `headers`: the
    /// forwarded headers are read only when `peer` is a named proxy.
    pub fn of(peer: Option<IpAddr>, headers: &HeaderMap, trusted: &Trusted) -> Self {
        let Some(proxy) = peer.map(|ip| ip.to_canonical()).filter(|ip| trusted.contains(*ip)) else {
            return Self::direct(peer);
        };
        let hops = hops(headers);
        // From the right, past the named proxies: the first that isn't
        // one is the client. If all are, the first of the chain is.
        let chosen = hops.iter().enumerate().rev().find(|(at, hop)| match hop.client {
            Some(ip) => *at == 0 || !trusted.contains(ip),
            None => true,
        });
        let address = chosen.and_then(|(_, hop)| hop.client).unwrap_or(UNKNOWN_CLIENT);
        let hop = chosen.map(|(_, hop)| hop);
        let scheme = first(headers, &X_FORWARDED_PROTO).or_else(|| hop.and_then(|hop| hop.proto)).and_then(scheme);
        let host = first(headers, &X_FORWARDED_HOST)
            .or_else(|| hop.and_then(|hop| hop.host))
            .filter(|host| !host.is_empty())
            .map(str::to_owned);
        Self { address: Some(address), proxy: Some(proxy), scheme, host }
    }

    /// The client a request's extensions say: the one [`layer`] found,
    /// else the connection's peer.
    pub fn of_request(extensions: &Extensions) -> Self {
        match extensions.get::<Self>() {
            Some(client) => client.clone(),
            None => Self::direct(extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip())),
        }
    }

    /// Whether a named proxy said the client asked over HTTPS.
    pub fn https(&self) -> bool {
        self.scheme == Some("https")
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Client {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::of_request(&parts.extensions))
    }
}

/// Finds each request's [`Client`] from its connection and `trusted`, for
/// every route under `router` to read.
pub fn layer<S: Clone + Send + Sync + 'static>(router: Router<S>, trusted: Arc<Trusted>) -> Router<S> {
    router.layer(middleware::from_fn_with_state(trusted, find_client))
}

async fn find_client(State(trusted): State<Arc<Trusted>>, mut request: Request, next: Next) -> Response {
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
    let client = Client::of(peer, request.headers(), &trusted);
    request.extensions_mut().insert(client);
    next.run(request).await
}

/// One hop of a forwarded chain, as the proxy that added it saw it.
#[derive(Debug, Default)]
struct Hop<'a> {
    /// Its client's address; none when it's `unknown`, obfuscated or not
    /// an address.
    client: Option<IpAddr>,
    host: Option<&'a str>,
    proto: Option<&'a str>,
}

/// The forwarded chain, client first: `X-Forwarded-For`'s when it's there,
/// as the proxies the guides give all add it, else `Forwarded`'s.
fn hops(headers: &HeaderMap) -> Vec<Hop<'_>> {
    let x_forwarded = texts(headers, &X_FORWARDED_FOR);
    if !x_forwarded.is_empty() {
        return x_forwarded
            .iter()
            .flat_map(|value| value.split(','))
            .map(str::trim)
            .filter(|node| !node.is_empty())
            .map(|node| Hop { client: node_address(node), ..Hop::default() })
            .collect();
    }
    texts(headers, &header::FORWARDED)
        .into_iter()
        .flat_map(|value| unquoted_split(value, ','))
        .filter(|element| !element.trim().is_empty())
        .map(|element| {
            let mut hop = Hop::default();
            for pair in unquoted_split(element, ';') {
                let Some((name, value)) = pair.split_once('=') else { continue };
                let value = unquote(value.trim());
                match name.trim().to_ascii_lowercase().as_str() {
                    "for" => hop.client = node_address(value),
                    "host" => hop.host = Some(value),
                    "proto" => hop.proto = Some(value),
                    _ => {}
                }
            }
            hop
        })
        .collect()
}

/// A header's values that are text, in order.
fn texts<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Vec<&'a str> {
    headers.get_all(name).iter().filter_map(|v| v.to_str().ok()).collect()
}

/// The first of a list header's values.
fn first<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    texts(headers, name).first().and_then(|value| value.split(',').next()).map(str::trim)
}

fn scheme(text: &str) -> Option<&'static str> {
    match text.trim() {
        s if s.eq_ignore_ascii_case("https") => Some("https"),
        s if s.eq_ignore_ascii_case("http") => Some("http"),
        _ => None,
    }
}

/// `text` split at `separator`, but not inside a quoted string.
fn unquoted_split(text: &str, separator: char) -> Vec<&str> {
    let (mut parts, mut start, mut quoted, mut escaped) = (Vec::new(), 0, false, false);
    for (at, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            c if c == separator && !quoted => {
                parts.push(&text[start..at]);
                start = at + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

fn unquote(text: &str) -> &str {
    text.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or(text)
}

/// A node's address: `192.0.2.1`, `192.0.2.1:4711`, `2001:db8::1`,
/// `[2001:db8::1]` or `[2001:db8::1]:4711`; quoted or not. Anything else
/// (`unknown`, `_hidden`, a name) isn't one.
fn node_address(node: &str) -> Option<IpAddr> {
    let node = unquote(node.trim());
    let port = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let address = if let Some(rest) = node.strip_prefix('[') {
        let (inside, after) = rest.split_once(']')?;
        if !(after.is_empty() || after.strip_prefix(':').is_some_and(port)) {
            return None;
        }
        IpAddr::V6(inside.parse().ok()?)
    } else if let Ok(address) = node.parse() {
        address
    } else {
        let (address, after) = node.rsplit_once(':')?;
        if !port(after) {
            return None;
        }
        IpAddr::V4(address.parse().ok()?)
    };
    Some(address.to_canonical())
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.append(HeaderName::from_bytes(name.as_bytes()).unwrap(), HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    fn trusted(list: &str) -> Trusted {
        Trusted::parse(list).unwrap()
    }

    fn client(peer: &str, list: &str, pairs: &[(&str, &str)]) -> Client {
        Client::of(Some(ip(peer)), &headers(pairs), &trusted(list))
    }

    #[test]
    fn networks() {
        let net: Network = "10.0.0.0/8".parse().unwrap();
        assert!(net.contains(ip("10.1.2.3")) && !net.contains(ip("11.0.0.1")));
        assert!(net.contains(ip("::ffff:10.1.2.3")), "an IPv4-mapped address is its IPv4 one");
        let one: Network = "192.0.2.10".parse().unwrap();
        assert!(one.contains(ip("192.0.2.10")) && !one.contains(ip("192.0.2.11")));
        let v6: Network = "fd00::/8".parse().unwrap();
        assert!(v6.contains(ip("fd12::1")) && !v6.contains(ip("fe80::1")));
        assert!(!v6.contains(ip("10.0.0.1")));
        let all: Network = "0.0.0.0/0".parse().unwrap();
        assert!(all.contains(ip("203.0.113.1")) && !all.contains(ip("2001:db8::1")));
        let all6: Network = "::/0".parse().unwrap();
        assert!(all6.contains(ip("2001:db8::1")));
        let mapped: Network = "::ffff:192.0.2.0/120".parse().unwrap();
        assert_eq!(mapped.to_string(), "192.0.2.0/24");
        assert!(mapped.contains(ip("192.0.2.7")));
        assert_eq!("10.9.8.7/8".parse::<Network>().unwrap().to_string(), "10.0.0.0/8", "bits past the prefix go");
        let loopback: Network = "::1".parse().unwrap();
        assert!(loopback.contains(ip("::1")) && !loopback.contains(ip("127.0.0.1")));
        for bad in ["", "10.0.0.0/33", "fd00::/129", "10.0.0.0/", "10.0.0.0/+8", "example.org", "10.0.0.0/8/8", "[::1]"]
        {
            assert!(bad.parse::<Network>().is_err(), "{bad}");
        }
    }

    #[test]
    fn lists() {
        let list = trusted("127.0.0.1, ::1  10.0.0.0/8,fd00::/8");
        assert_eq!(list.networks().len(), 4);
        assert!(list.contains(ip("10.2.3.4")) && list.contains(ip("::ffff:127.0.0.1")));
        assert!(trusted("").is_empty());
        assert_eq!(Trusted::parse("10.0.0.1, nope").unwrap_err(), BadNetwork("nope".into()));
    }

    #[test]
    fn nodes() {
        for (node, address) in [
            ("192.0.2.43", "192.0.2.43"),
            ("192.0.2.43:4711", "192.0.2.43"),
            ("\"192.0.2.43:4711\"", "192.0.2.43"),
            ("2001:db8::17", "2001:db8::17"),
            ("[2001:db8::17]", "2001:db8::17"),
            ("\"[2001:db8::17]:4711\"", "2001:db8::17"),
            ("::ffff:198.51.100.2", "198.51.100.2"),
            ("[::ffff:198.51.100.2]:80", "198.51.100.2"),
        ] {
            assert_eq!(node_address(node), Some(ip(address)), "{node}");
        }
        for node in [
            "unknown",
            "_hidden",
            "example.org",
            "[2001:db8::17]x",
            "[2001:db8::17]:",
            "192.0.2.43:",
            "a:1",
            "fe80::1%eth0",
        ] {
            assert_eq!(node_address(node), None, "{node}");
        }
    }

    #[test]
    fn from_anyone_else_the_headers_are_never_read() {
        let spoofed = [
            ("x-forwarded-for", "192.168.1.5"),
            ("forwarded", "for=192.168.1.5;proto=https;host=example.org"),
            ("x-forwarded-proto", "https"),
            ("x-forwarded-host", "example.org"),
        ];
        let seen = client("203.0.113.9", "127.0.0.1", &spoofed);
        assert_eq!(seen, Client { address: Some(ip("203.0.113.9")), ..Client::default() });
        assert!(!seen.https());
        let none = client("203.0.113.9", "", &spoofed);
        assert_eq!(none.address, Some(ip("203.0.113.9")));
        assert_eq!(client("::ffff:203.0.113.9", "", &[]).address, Some(ip("203.0.113.9")), "given as IPv4");
    }

    #[test]
    fn through_a_named_proxy_the_client_is_the_first_untrusted_from_the_right() {
        let seen = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-for", "203.0.113.9")]);
        assert_eq!(seen.address, Some(ip("203.0.113.9")));
        assert_eq!(seen.proxy, Some(ip("127.0.0.1")));
        // The client put its own guess first: what the proxy added wins.
        let spoof = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-for", "192.168.1.5, 203.0.113.9")]);
        assert_eq!(spoof.address, Some(ip("203.0.113.9")));
        // Two named proxies, the outer on the LAN.
        let chain =
            client("127.0.0.1", "127.0.0.1, 10.0.0.0/8", &[("x-forwarded-for", "192.168.1.5, 203.0.113.9, 10.0.0.2")]);
        assert_eq!(chain.address, Some(ip("203.0.113.9")));
        // Split over two lines, as some proxies send it.
        let lines = client(
            "127.0.0.1",
            "127.0.0.1, 10.0.0.2",
            &[("x-forwarded-for", "203.0.113.9"), ("x-forwarded-for", "10.0.0.2")],
        );
        assert_eq!(lines.address, Some(ip("203.0.113.9")));
        // A client in a trusted range itself: the first of the chain.
        let home = client("127.0.0.1", "127.0.0.1, 192.168.0.0/16", &[("x-forwarded-for", "192.168.1.5")]);
        assert_eq!(home.address, Some(ip("192.168.1.5")));
        // IPv6 and IPv4-mapped proxies and clients.
        let v6 = client("::ffff:127.0.0.1", "127.0.0.1", &[("x-forwarded-for", "2001:db8::9, ::ffff:127.0.0.1")]);
        assert_eq!(v6.address, Some(ip("2001:db8::9")));
        assert_eq!(v6.proxy, Some(ip("127.0.0.1")));
    }

    #[test]
    fn a_named_proxy_that_gives_no_address_gives_an_outside_one() {
        let none = client("127.0.0.1", "127.0.0.1", &[]);
        assert_eq!(none.address, Some(UNKNOWN_CLIENT));
        let unknown = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-for", "unknown")]);
        assert_eq!(unknown.address, Some(UNKNOWN_CLIENT));
        // Past a garbled hop, nothing further left can be believed.
        let garbled = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-for", "192.168.1.5, nonsense")]);
        assert_eq!(garbled.address, Some(UNKNOWN_CLIENT));
        let empty = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-for", " , ")]);
        assert_eq!(empty.address, Some(UNKNOWN_CLIENT));
    }

    #[test]
    fn forwarded() {
        let seen = client(
            "10.0.0.2",
            "10.0.0.0/8",
            &[(
                "forwarded",
                "for=192.168.1.5;host=evil.example, for=\"[2001:db8::9]:4711\";proto=https;host=\"media.example.org\"",
            )],
        );
        assert_eq!(seen.address, Some(ip("2001:db8::9")));
        assert_eq!(seen.host.as_deref(), Some("media.example.org"), "the client's hop's");
        assert!(seen.https());
        let obfuscated = client("10.0.0.2", "10.0.0.0/8", &[("forwarded", "For=_hidden;Proto=HTTPS")]);
        assert_eq!(obfuscated.address, Some(UNKNOWN_CLIENT));
        assert_eq!(obfuscated.scheme, Some("https"));
        // X-Forwarded-For wins: a proxy that adds only it passes a
        // client's own Forwarded on untouched.
        let both =
            client("10.0.0.2", "10.0.0.0/8", &[("x-forwarded-for", "203.0.113.9"), ("forwarded", "for=192.168.1.5")]);
        assert_eq!(both.address, Some(ip("203.0.113.9")));
        // A comma inside a quoted value isn't a hop's end.
        let quoted = client("10.0.0.2", "10.0.0.0/8", &[("forwarded", "for=203.0.113.9;host=\"a,b\"")]);
        assert_eq!((quoted.address, quoted.host.as_deref()), (Some(ip("203.0.113.9")), Some("a,b")));
    }

    #[test]
    fn the_scheme_and_host_asked_for() {
        let seen = client(
            "127.0.0.1",
            "127.0.0.1",
            &[
                ("x-forwarded-for", "203.0.113.9"),
                ("x-forwarded-proto", "https"),
                ("x-forwarded-host", "media.example.org, inner"),
            ],
        );
        assert!(seen.https());
        assert_eq!(seen.host.as_deref(), Some("media.example.org"));
        let odd = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-proto", "gopher")]);
        assert_eq!(odd.scheme, None);
    }

    #[tokio::test]
    async fn the_layer_gives_every_route_the_client() {
        use axum::body::Body;
        use axum::routing::get;
        use tower::ServiceExt;

        let router: Router = layer(
            Router::new().route("/", get(|client: Client| async move { client.address.unwrap().to_string() })),
            Arc::new(trusted("127.0.0.1")),
        );
        let ask = |peer: &str, forwarded: &str| {
            let mut request =
                Request::builder().uri("/").header("x-forwarded-for", forwarded).body(Body::empty()).unwrap();
            request.extensions_mut().insert(ConnectInfo(SocketAddr::new(ip(peer), 50000)));
            router.clone().oneshot(request)
        };
        let text = |response: Response| async move {
            let bytes = axum::body::to_bytes(response.into_body(), 1024).await.unwrap();
            String::from_utf8(bytes.to_vec()).unwrap()
        };
        assert_eq!(text(ask("127.0.0.1", "203.0.113.9").await.unwrap()).await, "203.0.113.9");
        assert_eq!(text(ask("198.51.100.4", "192.168.1.5").await.unwrap()).await, "198.51.100.4");
    }
}

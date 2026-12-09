//! Who a request came from: the client's own address, and the scheme and
//! host it asked for, as one helper reads them for every route
//! ([remote.md](../../../specs/remote.md#setting-it-up)).
//!
//! A connection's peer is the client, unless the peer is a proxy the owner
//! named (`trusted_proxies` in the config file, [ops.md](../../../specs/ops.md#configuration)).
//! Through a named proxy, the client is the first address from the right of
//! its forwarded chain (`X-Forwarded-For`, else `Forwarded`'s `for=`) that
//! isn't a named proxy's, so a client can't name itself by adding to the
//! chain. What it asked for comes from the same headers: with
//! `X-Forwarded-For`, `X-Forwarded-Proto` and `X-Forwarded-Host`; with
//! `Forwarded` alone, its hop's `proto=` and `host=`. From any other peer
//! those headers are never read.
//!
//! A named proxy that gives no address it can be told by (no header, or
//! `unknown`, or an obfuscated name) gives [`UNKNOWN_CLIENT`]: an outside
//! address, shared by all such clients for the sign-in limits.

use std::convert::Infallible;
use std::fmt;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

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
const FORWARDED_HEADERS: [HeaderName; 4] = [X_FORWARDED_FOR, X_FORWARDED_HOST, X_FORWARDED_PROTO, header::FORWARDED];

/// Whether the log has said forwarded headers from an unnamed peer are
/// ignored: once a run.
static TOLD_UNNAMED: AtomicBool = AtomicBool::new(false);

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
        let (address, prefix) = match address {
            IpAddr::V6(v6) if prefix >= 96 => match v6.to_ipv4_mapped() {
                Some(v4) => (IpAddr::V4(v4), prefix - 96),
                None => (address, prefix),
            },
            _ => (address, prefix),
        };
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

impl FromIterator<Network> for Trusted {
    fn from_iter<I: IntoIterator<Item = Network>>(networks: I) -> Self {
        Self(networks.into_iter().collect())
    }
}

impl Trusted {
    /// Addresses and networks, separated by commas or spaces.
    pub fn parse(list: &str) -> Result<Self, BadNetwork> {
        list.split([',', ' ', '\t', '\n']).filter(|s| !s.is_empty()).map(str::parse).collect()
    }

    /// Whether `ip` is a named proxy's.
    pub fn contains(&self, ip: IpAddr) -> bool {
        self.0.iter().any(|network| network.contains(ip))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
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
    /// Whether a named proxy said the client asked over HTTPS.
    pub https: bool,
    /// The host (and port) it asked for, as a named proxy said.
    pub host: Option<String>,
}

impl Client {
    /// A client that reached the server itself, at `peer`.
    fn direct(peer: Option<IpAddr>) -> Self {
        Self { address: peer.map(|ip| ip.to_canonical()), ..Self::default() }
    }

    /// The client of a connection from `peer` with `headers`: the
    /// forwarded headers are read only when `peer` is a named proxy.
    pub fn of(peer: Option<IpAddr>, headers: &HeaderMap, trusted: &Trusted) -> Self {
        if !peer.is_some_and(|ip| trusted.contains(ip)) {
            return Self::direct(peer);
        }
        // `Forwarded` only when it's there and `X-Forwarded-For` isn't.
        let x_forwarded = headers.contains_key(X_FORWARDED_FOR) || !headers.contains_key(header::FORWARDED);
        let hops = if x_forwarded { x_forwarded_hops(headers) } else { forwarded_hops(headers) };
        // From the right, past the named proxies: the first that isn't
        // one is the client. If all are, the first of the chain is: a
        // named network holds proxies alone.
        let chosen = hops.iter().enumerate().rev().find(|(at, hop)| match hop.client {
            Some(ip) => *at == 0 || !trusted.contains(ip),
            None => true,
        });
        let address = chosen.and_then(|(_, hop)| hop.client).unwrap_or(UNKNOWN_CLIENT);
        // What it asked for, from the same family of headers as its address.
        let (proto, host) = match chosen {
            _ if x_forwarded => (first(headers, &X_FORWARDED_PROTO), first(headers, &X_FORWARDED_HOST)),
            Some((_, hop)) => (hop.proto, hop.host),
            None => (None, None),
        };
        let https = proto.is_some_and(|proto| proto.trim().eq_ignore_ascii_case("https"));
        let host = host.map(str::trim).filter(|host| !host.is_empty()).map(str::to_owned);
        Self { address: Some(address), https, host }
    }

    /// The client a request's extensions say: the one [`layer`] found,
    /// else the connection's peer.
    pub fn of_request(extensions: &Extensions) -> Self {
        match extensions.get::<Self>() {
            Some(client) => client.clone(),
            None => Self::direct(extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip())),
        }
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
    // Once a run: an owner who put a proxy on this computer or the home
    // network in front and didn't name it learns why it's seen as one
    // client. Only such a peer: anyone on the internet may send the
    // headers, and the line mustn't be spent on them.
    if let Some(peer) = peer
        && !trusted.contains(peer)
        && nearby(peer)
        && FORWARDED_HEADERS.iter().any(|name| request.headers().contains_key(name))
        && !TOLD_UNNAMED.swap(true, Ordering::Relaxed)
    {
        tracing::info!(
            %peer,
            "forwarded headers from a peer not in trusted_proxies are ignored; if this is your reverse proxy, name it there to see each client's own address"
        );
    }
    request.extensions_mut().insert(client);
    next.run(request).await
}

/// Whether `ip` is this computer's, a local network's or a shared space's
/// (Tailscale's and carrier NAT's 100.64.0.0/10): where a reverse proxy
/// the owner runs would be.
fn nearby(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_loopback() || v4.is_private() || v4.is_link_local() || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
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

/// `X-Forwarded-For`'s chain, client first: read whenever the header is
/// there, as the proxies the guides give all add it. A node that isn't
/// text is an unknown hop, never a reason to read another header: a
/// client's odd bytes mustn't hide what its proxy added beside them.
fn x_forwarded_hops(headers: &HeaderMap) -> Vec<Hop<'_>> {
    headers
        .get_all(X_FORWARDED_FOR)
        .iter()
        .flat_map(|value| value.as_bytes().split(|b| *b == b','))
        .map(|node| std::str::from_utf8(node).map(str::trim))
        .filter(|node| node.is_err() || node.is_ok_and(|node| !node.is_empty()))
        .map(|node| Hop { client: node.ok().and_then(node_address), ..Hop::default() })
        .collect()
}

/// `Forwarded`'s chain, client first, when there's no `X-Forwarded-For`. A
/// line that isn't text is an unknown hop.
fn forwarded_hops(headers: &HeaderMap) -> Vec<Hop<'_>> {
    headers
        .get_all(header::FORWARDED)
        .iter()
        .flat_map(|value| match std::str::from_utf8(value.as_bytes()) {
            // A line that ends inside a quote could hide the proxy's own
            // element in it: one unknown hop.
            Ok(text) => unquoted_split(text, ',').unwrap_or_else(|| vec![""]),
            Err(_) => vec![""],
        })
        .map(|element| {
            let mut hop = Hop::default();
            for pair in unquoted_split(element, ';').unwrap_or_default() {
                let Some((name, value)) = pair.split_once('=') else { continue };
                let value = unquote(value.trim());
                let name = name.trim();
                if name.eq_ignore_ascii_case("for") {
                    hop.client = node_address(value);
                } else if name.eq_ignore_ascii_case("host") {
                    hop.host = Some(value);
                } else if name.eq_ignore_ascii_case("proto") {
                    hop.proto = Some(value);
                }
            }
            hop
        })
        .collect()
}

/// The first of a list header's values, if it's text.
fn first<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    let value = headers.get(name)?.as_bytes();
    std::str::from_utf8(value.split(|b| *b == b',').next()?).ok().map(str::trim)
}

/// `text` split at `separator`, but not inside a quoted string; none when
/// a quote isn't closed.
fn unquoted_split(text: &str, separator: char) -> Option<Vec<&str>> {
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
    (!quoted).then_some(parts)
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
        assert!(!seen.https);
        let none = client("203.0.113.9", "", &spoofed);
        assert_eq!(none.address, Some(ip("203.0.113.9")));
        assert_eq!(client("::ffff:203.0.113.9", "", &[]).address, Some(ip("203.0.113.9")), "given as IPv4");
    }

    #[test]
    fn through_a_named_proxy_the_client_is_the_first_untrusted_from_the_right() {
        let seen = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-for", "203.0.113.9")]);
        assert_eq!(seen.address, Some(ip("203.0.113.9")));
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
    }

    #[test]
    fn behind_cloudflare_tunnel_the_real_client_and_never_cf_connecting_ip() {
        // cloudflared on this computer appends the client it saw to the
        // client's own claim, and names it again in CF-Connecting-IP.
        let tunnel = client(
            "127.0.0.1",
            "127.0.0.1",
            &[("x-forwarded-for", "192.168.1.5, 203.0.113.9"), ("cf-connecting-ip", "203.0.113.9")],
        );
        assert_eq!(tunnel.address, Some(ip("203.0.113.9")), "the fake on the left is ignored");
        // CF-Connecting-IP is never read: a different one changes nothing,
        // and alone it names no one.
        let other = client(
            "127.0.0.1",
            "127.0.0.1",
            &[("x-forwarded-for", "192.168.1.5, 203.0.113.9"), ("cf-connecting-ip", "192.168.1.7")],
        );
        assert_eq!(other.address, Some(ip("203.0.113.9")));
        let alone = client("127.0.0.1", "127.0.0.1", &[("cf-connecting-ip", "192.168.1.7")]);
        assert_eq!(alone.address, Some(UNKNOWN_CLIENT));
        // Caddy behind cloudflared, both named: Caddy appends cloudflared.
        let caddy = client(
            "127.0.0.1",
            "127.0.0.1, 10.0.0.3",
            &[("x-forwarded-for", "192.168.1.5, 203.0.113.9, 10.0.0.3"), ("cf-connecting-ip", "192.168.1.7")],
        );
        assert_eq!(caddy.address, Some(ip("203.0.113.9")));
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
        assert!(seen.https);
        let obfuscated = client("10.0.0.2", "10.0.0.0/8", &[("forwarded", "For=_hidden;Proto=HTTPS")]);
        assert_eq!(obfuscated.address, Some(UNKNOWN_CLIENT));
        assert!(obfuscated.https);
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
    fn odd_bytes_never_hide_what_the_proxy_added() {
        // nginx appends to the client's own line, bytes and all.
        let mut odd = HeaderMap::new();
        odd.insert(X_FORWARDED_FOR, HeaderValue::from_bytes("\u{e9}, 203.0.113.9".as_bytes()).unwrap());
        odd.insert(header::FORWARDED, HeaderValue::from_static("for=192.168.1.5;host=evil.example;proto=https"));
        let seen = Client::of(Some(ip("127.0.0.1")), &odd, &trusted("127.0.0.1"));
        assert_eq!(seen, Client { address: Some(ip("203.0.113.9")), https: false, host: None });
        // An odd node past the client is an unknown hop.
        odd.insert(X_FORWARDED_FOR, HeaderValue::from_bytes("203.0.113.9, \u{e9}".as_bytes()).unwrap());
        assert_eq!(Client::of(Some(ip("127.0.0.1")), &odd, &trusted("127.0.0.1")).address, Some(UNKNOWN_CLIENT));
        // nginx adds its element after a client's unclosed quote.
        let quote = client("127.0.0.1", "127.0.0.1", &[("forwarded", "for=192.168.1.5;host=\", for=203.0.113.9")]);
        assert_eq!(quote.address, Some(UNKNOWN_CLIENT));
        let mut forwarded = HeaderMap::new();
        forwarded.insert(header::FORWARDED, HeaderValue::from_bytes(b"for=\xff").unwrap());
        assert_eq!(Client::of(Some(ip("127.0.0.1")), &forwarded, &trusted("127.0.0.1")).address, Some(UNKNOWN_CLIENT));
    }

    #[test]
    fn what_it_asked_for_comes_from_the_same_headers_as_its_address() {
        // A proxy that sends only Forwarded: the client's own
        // X-Forwarded-Proto and -Host aren't its word.
        let seen = client(
            "10.0.0.2",
            "10.0.0.2",
            &[
                ("x-forwarded-proto", "https"),
                ("x-forwarded-host", "other.example"),
                ("forwarded", "for=203.0.113.9;proto=http;host=media.example.org"),
            ],
        );
        assert_eq!(
            seen,
            Client { address: Some(ip("203.0.113.9")), https: false, host: Some("media.example.org".into()) }
        );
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
        assert!(seen.https);
        assert_eq!(seen.host.as_deref(), Some("media.example.org"));
        let odd = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-proto", "gopher")]);
        assert!(!odd.https);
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

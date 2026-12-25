use std::net::SocketAddr;

use api::testing::tailscale::{Connection, Indirect, at_this_server, before_asking, host_of, tailnet_address};
use axum::http::{HeaderMap, HeaderValue};
use tailscale::Status;

use super::headers;

/// Whether the request is a browser's straight over the tailnet to this
/// server, with nothing in front of it: the peer to ask `tailscaled`
/// about, or why not. As signing in checks it, around asking.
fn straight_over_the_tailnet(
    connection: &Connection,
    headers: &HeaderMap,
    status: &Status,
) -> Result<SocketAddr, Indirect> {
    let (peer, host) = before_asking(connection, headers)?;
    at_this_server(connection, &host, status)?;
    Ok(peer)
}

fn status() -> Status {
    Status {
        running: true,
        tailnet: Some("example.com".into()),
        dns_name: Some("bosh.example.ts.net".into()),
        addresses: vec!["100.100.1.1".parse().unwrap(), "fd7a:115c:a1e0::1".parse().unwrap()],
        node: "nServer".into(),
    }
}

fn direct() -> Connection {
    Connection {
        peer: Some("100.100.1.2:51000".parse().unwrap()),
        local: Some("100.100.1.1:2674".parse().unwrap()),
        via: None,
    }
}

const BROWSER: [(&str, &str); 3] = [
    ("host", "bosh.example.ts.net:2674"),
    ("origin", "http://bosh.example.ts.net:2674"),
    ("sec-fetch-site", "same-origin"),
];

#[test]
fn only_a_browser_straight_over_the_tailnet_is_asked_about() {
    let s = status();
    assert_eq!(straight_over_the_tailnet(&direct(), &headers(&BROWSER), &s), Ok(direct().peer.unwrap()));
    let by_ip = headers(&[("host", "100.100.1.1:2674"), ("origin", "http://100.100.1.1:2674")]);
    assert!(straight_over_the_tailnet(&direct(), &by_ip, &s).is_ok(), "by its address, no Sec-Fetch-Site");

    let from = |peer: &str| Connection { peer: Some(peer.parse().unwrap()), ..direct() };
    let check = |c: &Connection, h: &HeaderMap| straight_over_the_tailnet(c, h, &s).unwrap_err();
    assert_eq!(check(&from("127.0.0.1:5000"), &headers(&BROWSER)), Indirect::NotFromTheTailnet, "Funnel, Serve");
    assert_eq!(check(&from("192.168.1.20:5000"), &headers(&BROWSER)), Indirect::NotFromTheTailnet);
    let lan = Connection { local: Some("192.168.1.5:2674".parse().unwrap()), ..direct() };
    assert_eq!(check(&lan, &headers(&BROWSER)), Indirect::NotAtTheTailnetAddress, "a tailnet address on the LAN");
    let unknown = Connection { local: None, ..direct() };
    assert_eq!(check(&unknown, &headers(&BROWSER)), Indirect::NotAtTheTailnetAddress);
    let named = Connection { via: Some("100.100.1.2".parse().unwrap()), ..direct() };
    assert_eq!(check(&named, &headers(&BROWSER)), Indirect::NamedProxy);
    for proxy in ["x-forwarded-for", "x-forwarded-host", "x-forwarded-proto", "forwarded", "x-real-ip", "via"] {
        let mut h = headers(&BROWSER);
        h.insert(proxy, HeaderValue::from_static("1.2.3.4"));
        assert_eq!(check(&direct(), &h), Indirect::ProxyHeaders, "{proxy}");
    }
    // MagicDNS's short name: a single label any resolver the device uses could rebind.
    let short = headers(&[("host", "bosh:2674"), ("origin", "http://bosh:2674")]);
    assert_eq!(check(&direct(), &short), Indirect::Host);
    let rebound = headers(&[("host", "evil.example:2674"), ("origin", "http://evil.example:2674")]);
    assert_eq!(check(&direct(), &rebound), Indirect::Host, "a page that rebinds its name");
    // A proxy on an untagged tailnet device that sets a tailnet `Host`:
    // the browser's `Origin` is the proxy's site.
    let proxied = headers(&[("host", "bosh.example.ts.net:2674"), ("origin", "https://bosh.example.com")]);
    assert_eq!(check(&direct(), &proxied), Indirect::Origin);
    let no_origin = headers(&[("host", "bosh.example.ts.net:2674")]);
    assert_eq!(check(&direct(), &no_origin), Indirect::Origin);
    let other_port = headers(&[("host", "bosh.example.ts.net:2674"), ("origin", "http://bosh.example.ts.net")]);
    assert_eq!(check(&direct(), &other_port), Indirect::Origin);
    let https = headers(&[("host", "bosh.example.ts.net:2674"), ("origin", "https://bosh.example.ts.net:2674")]);
    assert_eq!(check(&direct(), &https), Indirect::Origin);
    let mut cross = headers(&BROWSER);
    cross.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
    assert_eq!(check(&direct(), &cross), Indirect::CrossSite);
}

#[test]
fn the_host_is_read_without_its_port() {
    assert_eq!(host_of(&headers(&[("host", "Bosh.example.ts.net:2674")])).as_deref(), Some("bosh.example.ts.net"));
    assert_eq!(host_of(&headers(&[("host", "[fd7a:115c:a1e0::1]:2674")])).as_deref(), Some("[fd7a:115c:a1e0::1]"));
    assert_eq!(host_of(&headers(&[("host", "100.100.1.1")])).as_deref(), Some("100.100.1.1"));
    assert_eq!(host_of(&HeaderMap::new()), None);
}

#[test]
fn the_tailnet_address_is_its_name_and_port() {
    assert_eq!(tailnet_address(&status(), &direct()).as_deref(), Some("http://bosh.example.ts.net:2674"));
    let nameless = Status { dns_name: None, ..status() };
    assert_eq!(tailnet_address(&nameless, &direct()).as_deref(), Some("http://100.100.1.1:2674"));
}

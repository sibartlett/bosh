//! The LocalAPI asked over the network, of the stubbed `tailscaled`.

use tailscale::stub::{self, Device, Stub};
use tailscale::{Endpoint, LocalApi, TailscaleError, Who};

#[tokio::test]
async fn status_and_whois_are_read_from_tailscaled() {
    let stub = Stub::start().await;
    stub.knows("100.100.1.2", Device::person(4242, "sam@example.com"));
    stub.knows("fd7a:115c:a1e0::2", Device::Tagged);
    let api = stub.api();
    let status = api.status().await.unwrap();
    assert!(status.running);
    assert_eq!(status.dns_name.as_deref(), Some(stub::SERVER_NAME));
    assert_eq!(status.tailnet.as_deref(), Some(stub::TAILNET));
    assert!(status.is_own(stub::SERVER_V4.parse().unwrap()));

    let sam = api.whois("100.100.1.2:51000".parse().unwrap()).await.unwrap().unwrap();
    match Who::of(&sam, &status) {
        Who::Person(user) => assert_eq!((user.id.as_str(), user.login.as_str()), ("4242", "sam@example.com")),
        other => panic!("{other:?}"),
    }
    // A dual-stack listener's IPv4 peer is asked about as its IPv4 address.
    let mapped = api.whois("[::ffff:100.100.1.2]:51000".parse().unwrap()).await.unwrap();
    assert!(mapped.is_some(), "an IPv4-mapped peer");
    assert_eq!(stub.asked().last().map(String::as_str), Some("/localapi/v0/whois?addr=100.100.1.2:51000"));
    let tagged = api.whois("[fd7a:115c:a1e0::2]:443".parse().unwrap()).await.unwrap().unwrap();
    assert_eq!(Who::of(&tagged, &status), Who::Tagged);
    assert_eq!(api.whois("100.100.1.9:1".parse().unwrap()).await.unwrap(), None, "an unknown address");
    assert_eq!(stub.asked().last().map(String::as_str), Some("/localapi/v0/whois?addr=100.100.1.9:1"));

    stub.stopped(true);
    assert!(!api.status().await.unwrap().running);
}

#[tokio::test]
async fn a_wrong_token_or_no_tailscaled_is_said() {
    let stub = Stub::start().await;
    let Endpoint::Port { port, .. } = stub.api().endpoint() else { panic!() };
    let wrong = LocalApi::at(Endpoint::Port { port, token: "wrong".into() });
    assert!(matches!(wrong.status().await, Err(TailscaleError::Answered(_))));
    drop(stub);
    let missing = LocalApi::new(Some(std::env::temp_dir().join("bosh-no-tailscaled.sock")));
    assert!(matches!(missing.status().await, Err(TailscaleError::Unreachable { .. })));
}

#[tokio::test]
async fn each_peers_direct_path_is_read_however_many_there_are() {
    let stub = Stub::start().await;
    stub.path("100.100.1.2", "n1", "192.168.1.22:41641");
    stub.path("fd7a:115c:a1e0::2", "n2", "");
    // More than any other answer is let be.
    for n in 0..9000_u32 {
        stub.path(&format!("100.101.{}.{}", n / 256, n % 256), &format!("other{n}"), "");
    }
    let api = stub.api();
    let paths = api.paths().await.unwrap();
    assert_eq!(paths.len(), 9002);
    let direct = &paths[&"100.100.1.2".parse().unwrap()];
    assert_eq!((direct.node.as_str(), direct.endpoint), ("n1", "192.168.1.22".parse().ok()));
    assert_eq!(paths[&"fd7a:115c:a1e0::2".parse().unwrap()].endpoint, None, "through a relay");
    assert!(api.status().await.is_err(), "an answer cut off is said, never read as an empty one");

    stub.stopped(true);
    assert!(api.paths().await.unwrap().is_empty(), "not connected");
}

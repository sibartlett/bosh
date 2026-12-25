use api::testing::trusted_proxies::{ProxyPlace, home_networks, place_of_network};

fn subnet(address: &str, prefix: u8) -> places::Subnet {
    places::Subnet { address: address.parse().unwrap(), prefix }
}

fn place(typed: &str, home: &places::Home) -> ProxyPlace {
    place_of_network(&typed.parse().unwrap(), &home_networks(home))
}

#[test]
fn a_place_is_the_same_for_an_address_and_a_network_by_the_rule_add_checks_with() {
    let home = places::Home {
        subnets: vec![subnet("192.168.1.0", 24), subnet("172.17.0.0", 16), subnet("2001:db8:1::", 64)],
        bridges: vec![subnet("172.17.0.0", 16)],
        ..places::Home::default()
    };
    for (typed, want) in [
        ("127.0.0.1", ProxyPlace::ThisComputer),
        ("192.168.1.2", ProxyPlace::Home),
        ("192.168.1.0/28", ProxyPlace::Home),
        ("fe80::1", ProxyPlace::Home),
        // A container bridge holds no one's home.
        ("172.17.0.5", ProxyPlace::Private),
        ("172.17.0.0/16", ProxyPlace::Private),
        ("10.0.0.0/8", ProxyPlace::Private),
        ("100.101.102.103", ProxyPlace::Tailscale),
        // The home's global IPv6 prefix is home, not the internet.
        ("2001:db8:1::5", ProxyPlace::Home),
        ("2001:db8:1::/80", ProxyPlace::Home),
        ("2001:db8:2::5", ProxyPlace::Internet),
        ("203.0.113.0/24", ProxyPlace::Internet),
    ] {
        assert_eq!(place(typed, &home), want, "{typed}");
    }
    // Bridged in a container, the home can't be seen: private is private.
    let bridged = places::Home { bridged: true, ..home };
    assert_eq!(place("192.168.1.2", &bridged), ProxyPlace::Private);
    assert_eq!(place(&proxies::UNKNOWN_CLIENT.to_string(), &bridged), ProxyPlace::Unknown);
}

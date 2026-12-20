//! Bosh's address as typed: a name with a dot, and a port only where it
//! needs one (`bosh.example.com`, `media.example.org:8443`). Never an IP
//! address, which no certificate is given for.

/// The longest name DNS takes.
const LONGEST: usize = 253;

/// `typed` as Bosh's address keeps it, lowercase, without its scheme, a
/// slash or a final dot (`https://Bosh.Example.com/` is
/// `bosh.example.com`); none when it isn't a name.
pub fn parse(typed: &str) -> Option<String> {
    let mut name = typed.trim().to_ascii_lowercase();
    for scheme in ["https://", "http://"] {
        if let Some(rest) = name.strip_prefix(scheme) {
            name = rest.to_owned();
        }
    }
    let name = name.strip_suffix('/').unwrap_or(&name);
    let (host, port) = match name.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (name, None),
    };
    let host = host.strip_suffix('.').unwrap_or(host);
    if let Some(port) = port
        && !port.parse::<u16>().is_ok_and(|p| p > 0)
    {
        return None;
    }
    if host.len() > LONGEST {
        return None;
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || !labels.iter().all(|label| label_ok(label)) {
        return None;
    }
    // A last label of digits alone is an IPv4 address's, not a name's.
    if labels.last().is_some_and(|tld| tld.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    // HTTPS's own port is left out, as browsers leave it out of `Host`.
    Some(match port.and_then(|port| port.parse::<u16>().ok()).filter(|port| *port != 443) {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}

fn label_ok(label: &str) -> bool {
    (1..=63).contains(&label.len())
        && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !label.starts_with('-')
        && !label.ends_with('-')
}

/// The name without its port: what DNS is asked for.
pub fn host(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(host, _)| host)
}

/// The port `name` is reached at: its own, else HTTPS's.
pub fn port(name: &str) -> u16 {
    name.rsplit_once(':').and_then(|(_, port)| port.parse().ok()).unwrap_or(443)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_kept_plain() {
        for (typed, kept) in [
            ("bosh.example.com", "bosh.example.com"),
            (" HTTPS://Bosh.Example.com/ ", "bosh.example.com"),
            ("http://bosh.example.com.", "bosh.example.com"),
            ("media.example.org:8443", "media.example.org:8443"),
            ("bosh.tail4f2a9.ts.net", "bosh.tail4f2a9.ts.net"),
            ("my-nas.example.co.uk:0443", "my-nas.example.co.uk"),
            ("media.example.org:08443", "media.example.org:8443"),
        ] {
            assert_eq!(parse(typed).as_deref(), Some(kept), "{typed}");
        }
    }

    #[test]
    fn what_isnt_a_name_is_refused() {
        for typed in [
            "",
            "bosh",
            "192.168.1.10",
            "192.168.1.10:2674",
            "[::1]:443",
            "bosh.example.com:0",
            "bosh.example.com:99999",
            "-bosh.example.com",
            "bosh_nas.example.com",
            "bosh..example.com",
            "bosh.example.com/path",
            "user@bosh.example.com",
        ] {
            assert_eq!(parse(typed), None, "{typed}");
        }
    }

    #[test]
    fn the_host_and_port_are_read_back() {
        assert_eq!((host("a.example.com:8443"), port("a.example.com:8443")), ("a.example.com", 8443));
        assert_eq!((host("a.example.com"), port("a.example.com")), ("a.example.com", 443));
    }
}

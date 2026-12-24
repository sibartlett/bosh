//! What kind of link each of this computer's network interfaces is, from
//! Linux's own list of them, which any program may ask for, in a container
//! too. It tells a container's end of a bridge (a `veth` pair) from one
//! that's on the home network itself, where the address can't
//! ([ops.md](../../../specs/ops.md#places-for-addresses)).

use std::collections::HashMap;

/// An interface's link, as far as it's known: all unset where the list or
/// `/sys` can't be read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Link {
    /// The kernel's name for its kind (`veth`, `macvlan`): none for a
    /// network card, which has none.
    pub kind: Option<String>,
    /// An `ipvlan`'s mode.
    pub ipvlan_mode: Option<u16>,
    /// Whether a device is behind one of no kind: a network card, a virtual
    /// machine's too.
    pub device: bool,
}

/// An `ipvlan` whose addresses are the network's own that its parent is on.
/// In the others (L3, L3S) they're a network behind this computer, which
/// takes no broadcasts nor multicasts.
const IPVLAN_L2: u16 = 0;

impl Link {
    /// Whether the interface is surely on the network its address says, as a
    /// computer's own is: a network card, a switch chip's port, a LAN's
    /// bridge, a bond or a VLAN of them, or one that shares its parent's network (macvlan, ipvlan).
    /// Not a `veth`, nearly always a container's end of a bridge, nor a
    /// `tun`, which rootless Podman's networks are; nor what isn't known.
    pub fn on_its_network(&self) -> bool {
        match self.kind.as_deref() {
            None => self.device,
            Some("bridge" | "bond" | "team" | "vlan" | "openvswitch" | "dsa" | "macvlan") => true,
            Some("ipvlan") => self.ipvlan_mode == Some(IPVLAN_L2),
            Some(_) => false,
        }
    }
}

/// This computer's links, by their interfaces' names: none elsewhere than
/// on Linux, and only those read when the list can't be read to its end.
pub(crate) fn of_this_computer() -> HashMap<String, Link> {
    let mut links = HashMap::new();
    match listed(|datagram| read(datagram, &mut links)) {
        Err(err) => tracing::debug!("this computer's network links can't all be read: {err}"),
        Ok(()) if links.is_empty() => tracing::debug!("this computer's kernel doesn't list its network links"),
        Ok(()) => {}
    }
    for (name, link) in links.iter_mut().filter(|(_, link)| link.kind.is_none()) {
        link.device = std::path::Path::new("/sys/class/net").join(name).join("device").exists();
    }
    links
}

/// Netlink's message types (`linux/rtnetlink.h`).
const NEW_LINK: u16 = 16;
#[cfg(target_os = "linux")]
const GET_LINK: u16 = 18;

/// The lengths of a message's own header, and of a link's after it.
const MESSAGE_HEADER: usize = 16;
const LINK_HEADER: usize = 16;

/// A link's attributes (`linux/if_link.h`), and those within its `LINK_INFO`.
const NAME: u16 = 3;
const LINK_INFO: u16 = 18;
const INFO_KIND: u16 = 1;
const INFO_DATA: u16 = 2;
const IPVLAN_MODE: u16 = 1;

/// Asks the kernel for every link, and gives `each` datagram of its answer
/// until it says there are no more. Nothing here waits: the kernel has each
/// part ready when the one before is taken.
#[cfg(target_os = "linux")]
fn listed(mut each: impl FnMut(&[u8]) -> bool) -> std::io::Result<()> {
    use rustix::net::{AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType, recv, send, socket_with};

    const REQUEST_ALL: u16 = 0x1 | 0x300;
    let mut request = Vec::with_capacity(MESSAGE_HEADER + LINK_HEADER);
    request.extend(u32::try_from(MESSAGE_HEADER + LINK_HEADER).unwrap_or_default().to_ne_bytes());
    request.extend(GET_LINK.to_ne_bytes());
    request.extend(REQUEST_ALL.to_ne_bytes());
    request.resize(MESSAGE_HEADER + LINK_HEADER, 0);

    // No protocol is netlink's first, the network's own (NETLINK_ROUTE).
    let socket = socket_with(AddressFamily::NETLINK, SocketType::RAW, SocketFlags::CLOEXEC, None)?;
    send(&socket, &request, SendFlags::empty())?;
    let mut datagram = vec![0; 64 * 1024];
    loop {
        let (length, _) = recv(&socket, datagram.as_mut_slice(), RecvFlags::DONTWAIT)?;
        if !each(&datagram[..length]) {
            return Ok(());
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn listed(_: impl FnMut(&[u8]) -> bool) -> std::io::Result<()> {
    Ok(())
}

/// Reads the links in one datagram of the list into `links`, and says
/// whether more follow. The end may come with the last links or by itself,
/// by the kernel's version; anything else, an error say, ends it too.
fn read(datagram: &[u8], links: &mut HashMap<String, Link>) -> bool {
    let mut more = false;
    for (kind, link) in messages(datagram) {
        more = kind == NEW_LINK;
        if !more {
            break;
        }
        let attributes = link.get(LINK_HEADER..).unwrap_or_default();
        let Some(name) = attribute(attributes, NAME).map(text) else { continue };
        let info = attribute(attributes, LINK_INFO).unwrap_or_default();
        let kind = attribute(info, INFO_KIND).map(text);
        let ipvlan_mode = attribute(info, INFO_DATA)
            .filter(|_| kind.as_deref() == Some("ipvlan"))
            .and_then(|data| attribute(data, IPVLAN_MODE))
            .and_then(|mode| Some(u16::from_ne_bytes(mode.get(..2)?.try_into().ok()?)));
        links.insert(name, Link { kind, ipvlan_mode, device: false });
    }
    more
}

/// The messages in a datagram: each one's type, and what follows its header.
fn messages(datagram: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    parts(datagram, |header| {
        let length = u32::from_ne_bytes(header.get(..4)?.try_into().ok()?);
        Some((usize::try_from(length).ok()?, u16::from_ne_bytes(header.get(4..6)?.try_into().ok()?), MESSAGE_HEADER))
    })
}

/// The value of the attribute of type `wanted` among `attributes`.
fn attribute(attributes: &[u8], wanted: u16) -> Option<&[u8]> {
    /// All but the two flags in an attribute's type.
    const TYPE: u16 = 0x3fff;
    parts(attributes, |header| {
        let length = u16::from_ne_bytes(header.get(..2)?.try_into().ok()?);
        Some((usize::from(length), u16::from_ne_bytes(header.get(2..4)?.try_into().ok()?) & TYPE, 4))
    })
    .find_map(|(kind, value)| (kind == wanted).then_some(value))
}

/// The parts `bytes` hold one after another, each starting on a multiple of
/// four, up to the first that isn't whole. `header` gives a part's length,
/// its type and its header's length.
fn parts(
    mut bytes: &[u8],
    header: impl Fn(&[u8]) -> Option<(usize, u16, usize)>,
) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        let (length, kind, start) = header(bytes)?;
        let value = bytes.get(start..length)?;
        bytes = bytes.get(length.next_multiple_of(4)..).unwrap_or_default();
        Some((kind, value))
    })
}

/// An attribute's text, up to the zero that ends it.
fn text(value: &[u8]) -> String {
    String::from_utf8_lossy(value.split(|b| *b == 0).next().unwrap_or_default()).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn padded(mut bytes: Vec<u8>) -> Vec<u8> {
        bytes.resize(bytes.len().next_multiple_of(4), 0);
        bytes
    }

    fn attr(kind: u16, value: &[u8]) -> Vec<u8> {
        let length = u16::try_from(value.len() + 4).unwrap();
        padded([&length.to_ne_bytes()[..], &kind.to_ne_bytes(), value].concat())
    }

    fn message(kind: u16, body: &[u8]) -> Vec<u8> {
        let length = u32::try_from(body.len() + MESSAGE_HEADER).unwrap();
        padded([&length.to_ne_bytes()[..], &kind.to_ne_bytes(), &[0; 10], body].concat())
    }

    fn link(name: &str, info: &[u8]) -> Vec<u8> {
        let name = attr(NAME, format!("{name}\0").as_bytes());
        // A flag in the type, as nested attributes may have.
        let info = if info.is_empty() { Vec::new() } else { attr(LINK_INFO | 0x8000, info) };
        // One before them that's no whole number of fours long.
        message(NEW_LINK, &[&[0; LINK_HEADER][..], &attr(1, &[9; 6]), &name, &info].concat())
    }

    fn read_all(datagram: &[u8]) -> HashMap<String, Link> {
        let mut links = HashMap::new();
        read(datagram, &mut links);
        links
    }

    #[test]
    fn links_are_read_from_the_kernels_list() {
        let ipvlan =
            |mode: u16| [attr(INFO_KIND, b"ipvlan\0"), attr(INFO_DATA, &attr(IPVLAN_MODE, &mode.to_ne_bytes()))];
        // A macvlan's data has a mode of its own under the same number.
        let macvlan = [attr(INFO_KIND, b"macvlan\0"), attr(INFO_DATA, &attr(1, &4u32.to_ne_bytes()))].concat();
        let datagram = [
            link("eth0", &[]),
            link("eth1", &attr(INFO_KIND, b"veth\0")),
            link("eth2", &macvlan),
            link("eth3", &ipvlan(0).concat()),
            link("eth4", &ipvlan(1).concat()),
            message(3, &[0; 4]),
            link("after", &[]),
        ]
        .concat();
        let of = |kind: &str, ipvlan_mode| Link { kind: Some(kind.to_owned()), ipvlan_mode, device: false };
        let links = read_all(&datagram);
        assert_eq!(links["eth0"], Link::default());
        assert_eq!(links["eth1"], of("veth", None));
        assert_eq!(links["eth2"], of("macvlan", None));
        assert_eq!(links["eth3"], of("ipvlan", Some(0)));
        assert_eq!(links["eth4"], of("ipvlan", Some(1)));
        assert_eq!(links.len(), 5, "nothing after the end");
    }

    #[test]
    fn the_list_ends_with_its_last_links_or_after_them() {
        let more = |datagram: &[u8]| read(datagram, &mut HashMap::new());
        let (links, done) = ([link("lo", &[]), link("eth0", &[])].concat(), message(3, &[0; 4]));
        assert!(more(&links));
        assert!(!more(&done), "by itself");
        assert!(!more(&[links, done].concat()), "with them");
        assert!(!more(&message(2, &[0; 20])), "refused");
        assert!(!more(&[]));
    }

    #[test]
    fn a_list_cut_short_or_garbled_is_read_as_far_as_it_goes() {
        let whole = [link("eth0", &attr(INFO_KIND, b"veth\0")), link("eth1", &attr(INFO_KIND, b"veth\0"))].concat();
        for end in 0..whole.len() {
            assert!(read_all(&whole[..end]).len() < 2, "{end}");
        }
        // Lengths of nothing, less than a header and more than there is.
        for length in [0u32, 3, 15, u32::MAX] {
            let mut garbled = whole.clone();
            garbled[..4].copy_from_slice(&length.to_ne_bytes());
            assert!(read_all(&garbled).is_empty(), "{length}");
        }
        assert!(read_all(&[0xff; 64]).is_empty());
    }
}

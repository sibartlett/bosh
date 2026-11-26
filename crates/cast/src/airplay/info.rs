//! What an AirPlay device says of itself at `GET /info`, before any
//! pairing: its id, name, model and features, as its mDNS announcement
//! gives them. Asked of a device an administrator adds by address, where
//! no announcement reaches the server. The answer is a property list read
//! within bounds ([`super::plists`]).

use std::net::SocketAddr;

use plist::Value;

use super::connection::Channel;
use super::discovery;
use crate::devices::Found;

/// The device at `address`, as it describes itself; `None` when it doesn't
/// answer as an AirPlay device that shows video does.
pub async fn ask(address: SocketAddr) -> Option<Found> {
    let mut channel = Channel::connect(address).await.ok()?;
    let answer = channel.request("GET", "/info", true, &[], &[]).await.ok()?;
    if answer.status() != 200 {
        return None;
    }
    read(&super::plists::read(&answer.body)?, address)
}

/// The device an answer describes, read as its announcement would be.
fn read(info: &Value, address: SocketAddr) -> Option<Found> {
    let info = info.as_dictionary()?;
    let text = |key: &str| info.get(key).and_then(Value::as_string).map(str::to_owned);
    let features = match info.get("features") {
        Some(Value::Integer(n)) => n.as_unsigned().map(|n| format!("{:#x},{:#x}", n & 0xFFFF_FFFF, n >> 32)),
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    };
    let mut txt = std::collections::HashMap::new();
    txt.extend(text("deviceID").map(|id| ("deviceid".to_owned(), id)));
    txt.extend(text("model").map(|m| ("model".to_owned(), m)));
    txt.extend(features.map(|f| ("features".to_owned(), f)));
    let announced = crate::discovery::Announced {
        instance: text("name").map(|n| crate::discovery::clean(&n)).unwrap_or_default(),
        address,
        txt,
    };
    (discovery::SERVICE.read)(&announced)
}

#[cfg(test)]
mod tests {
    use plist::Dictionary;

    use super::*;

    #[test]
    fn an_apple_tv_s_info_reads_as_its_announcement_would() {
        let mut info = Dictionary::new();
        info.insert("deviceID".into(), "A1:B2:C3:D4:E5:F6".into());
        info.insert("model".into(), "AppleTV14,1".into());
        info.insert("name".into(), "Den".into());
        info.insert("features".into(), Value::Integer((0xBC17_7FDE_u64 << 32 | 0x4A7F_DFD5).into()));
        let address: SocketAddr = "10.0.5.20:7000".parse().unwrap();
        let found = read(&Value::Dictionary(info.clone()), address).unwrap();
        assert_eq!((found.id.as_str(), found.name.as_str(), found.video), ("a1b2c3d4e5f6", "Den", true));
        info.insert("features".into(), "0x4A7FCA00,0xBC354BD0".into());
        assert!(!read(&Value::Dictionary(info.clone()), address).unwrap().video, "a speaker");
        info.remove("deviceID");
        assert_eq!(read(&Value::Dictionary(info), address), None);
        assert_eq!(read(&Value::Boolean(true), address), None);
    }
}

//! AirPlay: pairing with an AirPlay device (Apple TV, and TVs that speak
//! AirPlay 2), the encrypted connection pairing gives, what a device says
//! of itself, and playing a cast through the device's play queue.

pub mod connection;
pub mod crypto;
pub mod discovery;
pub mod info;
pub mod pairing;
pub mod player;
pub mod plists;
pub mod tlv;

//! Casting to Google Cast devices (Chromecasts, Google TVs, TVs with Cast
//! built in): the protocol spoken to them on the local network, Google's
//! own player started on them to play a session's stream, and what their
//! setup API says of them. The casts themselves, whatever the protocol, are
//! [`crate::casts`]'.

pub mod connection;
pub mod discovery;
pub mod frame;
pub mod player;
pub mod setup;

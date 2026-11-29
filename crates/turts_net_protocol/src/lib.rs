//! Wire messages and NET_PROTOCOL_VERSION. Transport-free.
//!
//! This crate holds only serde types. It has no `bevy*` dependency and no Bevy entity id.

pub mod advertisement;
pub mod economy;
pub mod messages;
pub mod notices;
pub mod records;
pub mod survey;
pub use survey::*;
pub mod terrain;
pub use terrain::*;
pub mod utilities;
pub use utilities::*;
pub mod visibility;
pub mod visibility_transaction;
pub use visibility::*;

pub use advertisement::Advertisement;
pub use messages::*;
pub use notices::*;

/// The version of the wire protocol. The client sends it in `Hello` and the server checks it.
pub const NET_PROTOCOL_VERSION: u32 = 14;

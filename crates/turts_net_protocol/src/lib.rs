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
/// Protocol 15 is the merged wire shape of lane E (release/v1). It holds the lobby options and the
/// neutral owner (API 0.2.27), `RecordState::SupplyBlocked` (API 0.2.25, G3), and the status and
/// owner-change records of API 0.2.26, and the facing of a construction order and the survey view (API 0.2.28, G7, G9). The merge took one number so that no two wire shapes share 14.
/// Protocol 16: `HealthRecord` has the current maximum health of the unit (`max`), so the health bar of
/// an enemy unit follows the research of its owner.
/// Protocol 17: the bytes are those of protocol 16; the meaning of `BeltPieceRecord` changed. A
/// slot gets the record of each belt piece whose unit it gets, also of a piece of another slot
/// (belt decision 7, API 0.2.39). A client of protocol 16 refuses such a record in a delta and in a
/// snapshot, so the number changed: the `Hello` check refuses that client at the join.
pub const NET_PROTOCOL_VERSION: u32 = 17;

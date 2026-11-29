//! The mod script runtime (design 2026-11-29-script-runtime-design.md).
//!
//! Scripts run on the server only (S1). This crate compiles the script files of a package with
//! Rune, runs `init` and `on_events` under budgets, and turns the script calls into plain
//! operations. It has no `bevy*` and no `turts_sim` dependency: the server converts between the
//! plain types of this crate and the simulation types. Rune is native only; no client crate may
//! depend on this crate (`scripts/boundary.sh`).

mod data;
mod error;
mod game;
mod host;
mod limits;
mod plain;
mod rng;
mod runtime;

pub use data::{
    AreaRef, AreaShape, Controller, Event, NodeInfo, ObjectiveState, Operation, OrderTarget,
    Outcome, SlotInfo, UnitFilter, UnitInfo,
};
pub use error::{ScriptError, ScriptErrorKind};
pub use game::{CallOutput, Refusal};
pub use host::{CountAnswer, GameHost, QueryError, UnitPage};
pub use limits::*;
pub use plain::{PlainValue, StateError};
pub use rng::Rng;
pub use runtime::{ScriptRuntime, SourceFile, check_sources};

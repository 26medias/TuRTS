//! API 0.2.28 (G9): what a ground survey found, for the viewer slot only.
//!
//! A viewer receives the cells that its own units surveyed and the layers of the materials that
//! declare a `survey_marker` in those cells. A layer is anchored to the datum (`bottom` and `top`
//! are elevation steps), never to the surface. No record names another slot, and no record carries
//! a cell that the viewer did not survey: a client of another slot holds nothing of it.
use serde::{Deserialize, Serialize};

use crate::{ContentRef, UnitId};

/// A terrain cell of the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SurveyCell {
    pub x: u32,
    pub y: u32,
}

/// One layer of a deposit: the elevation steps `[bottom, top)` of one material.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurveyLayerRecord {
    pub material: ContentRef,
    pub bottom: i32,
    pub top: i32,
}

/// A surveyed cell with at least one deposit layer below its natural top.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurveyDepositRecord {
    pub cell: SurveyCell,
    pub layers: Vec<SurveyLayerRecord>,
}

/// The whole survey view of the viewer slot. A delta that holds one replaces the whole view.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurveyView {
    pub surveyed: Vec<SurveyCell>,
    pub deposits: Vec<SurveyDepositRecord>,
    /// Own units that are scanning now: the client shows their work prop.
    pub working: Vec<UnitId>,
}

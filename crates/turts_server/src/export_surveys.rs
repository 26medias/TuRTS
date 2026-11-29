//! Protocol 14 owner-only ground survey view (G9).
//!
//! A viewer gets only what its own slot surveyed. A snapshot holds `None` until the slot has
//! surveyed or is scanning. A delta holds `Some` only on a tick where the view of the viewer's own
//! slot changed, so a survey of another slot changes neither the bytes nor the size of a delta.

use turts_net_protocol::{self as proto, messages as wire};
use turts_sim::{SlotId, WorldView, survey::owner_survey};

/// The whole survey view of the slot, or `None` when it has none.
pub(crate) fn snapshot(view: &WorldView, slot: SlotId) -> Option<proto::SurveyView> {
    owner_survey(view, slot.0).map(|row| convert(&row.view))
}

/// The whole view when it changed at `tick`, else `None` (no change).
pub(crate) fn delta(view: &WorldView, slot: SlotId, tick: u32) -> Option<proto::SurveyView> {
    owner_survey(view, slot.0)
        .filter(|row| row.changed_tick == tick)
        .map(|row| convert(&row.view))
}

/// A baseline diff: the new view when the two permitted baselines differ.
pub(crate) fn changed(
    old: &Option<proto::SurveyView>,
    new: &Option<proto::SurveyView>,
) -> Option<proto::SurveyView> {
    (old != new).then(|| new.clone().unwrap_or_default())
}

fn cell(cell: (u32, u32)) -> proto::SurveyCell {
    proto::SurveyCell {
        x: cell.0,
        y: cell.1,
    }
}

fn convert(view: &turts_sim::survey::SurveyOwnerView) -> proto::SurveyView {
    proto::SurveyView {
        surveyed: view.surveyed.iter().copied().map(cell).collect(),
        deposits: view
            .deposits
            .iter()
            .map(|deposit| proto::SurveyDepositRecord {
                cell: cell(deposit.cell),
                layers: deposit
                    .layers
                    .iter()
                    .map(|layer| proto::SurveyLayerRecord {
                        material: layer.material.to_string(),
                        bottom: layer.bottom,
                        top: layer.top,
                    })
                    .collect(),
            })
            .collect(),
        working: view.working.iter().copied().map(wire::UnitId).collect(),
    }
}

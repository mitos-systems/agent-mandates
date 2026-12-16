//! Read-only, interval-based capacity analysis. A quantity is an occupancy held
//! for its entire half-open window; there is no guessed scheduling or prorating.
//! Hosts normalize units and project only authorized resource records beforehand.

use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub(crate) fn valid_window(window: &TimeWindow) -> Result<(), Error> {
    if window.start.domain != window.end.domain || window.start.value >= window.end.value {
        return Err(Error::Clock);
    }
    Ok(())
}

pub(crate) fn valid_quantity(quantity: &Quantity) -> Result<(), Error> {
    if quantity.minimum < 0 || quantity.minimum > quantity.maximum || quantity.unit.is_empty() {
        return Err(Error::Invalid);
    }
    Ok(())
}

/// Hypothetical demand and assumptions against one capacity snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapacityScenario {
    pub base_version: Version,
    pub selected: Vec<OptionDemand>,
    pub assumptions: Vec<CommitmentAssumption>,
    #[serde(default)]
    pub capacity_assumptions: Vec<CapacityAssumption>,
}

/// Feasibility findings paired with the assumptions used to calculate them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioCapacityReport {
    pub scenario: CapacityScenario,
    pub conditional_report: CapacityReport,
}

impl CapacityScenario {
    /// Reads an authorized snapshot and changes a private copy. There is no
    /// mutation, persistence, reservation or dispatch port on this surface.
    pub fn evaluate(&self, snapshot: &CapacitySnapshot) -> Result<ScenarioCapacityReport, Error> {
        if self.base_version != snapshot.version {
            return Err(Error::Stale);
        }
        let mut hypothetical = snapshot.clone();
        let mut changed_bands = BTreeSet::new();
        for assumption in &self.capacity_assumptions {
            valid_quantity(&assumption.amount)?;
            let index = hypothetical
                .bands
                .iter()
                .position(|b| {
                    b.resource == assumption.resource
                        && b.window == assumption.window
                        && b.evidence == assumption.evidence
                })
                .ok_or(Error::Stale)?;
            if assumption.explanation.trim().is_empty()
                || !changed_bands.insert(index)
                || assumption.amount.unit != hypothetical.bands[index].amount.unit
            {
                return Err(Error::Invalid);
            }
            hypothetical.bands[index].amount = assumption.amount.clone();
        }
        let mut changed = BTreeSet::new();
        for assumption in &self.assumptions {
            if assumption.explanation.trim().is_empty()
                || !changed.insert(&assumption.commitment.id)
            {
                return Err(Error::Invalid);
            }
            let index = hypothetical
                .commitments
                .iter()
                .position(|c| c.pin == assumption.commitment)
                .ok_or(Error::Stale)?;
            if let Some(window) = &assumption.moved_to {
                valid_window(window)?;
                hypothetical.commitments[index].window = window.clone();
            } else {
                hypothetical.commitments.remove(index);
            }
        }
        let mut report = analyze_capacity(&hypothetical, &self.selected)?;
        // Feasibility contingent on changed capacity or commitments is never an
        // unconditional fit, even when all hypothetical quantities are exact.
        if !self.assumptions.is_empty() || !self.capacity_assumptions.is_empty() {
            for slice in &mut report.slices {
                if slice.finding == CapacityFinding::Fits {
                    slice.finding = CapacityFinding::Conditional;
                }
            }
        }
        Ok(ScenarioCapacityReport {
            scenario: self.clone(),
            conditional_report: report,
        })
    }
}

fn covers(window: &TimeWindow, at: u64) -> bool {
    window.start.value <= at && at < window.end.value
}

/// Compare explicitly selected options and existing commitments. Alternatives
/// not selected in this scenario are not silently added together.
pub fn analyze_capacity(
    snapshot: &CapacitySnapshot,
    selected: &[OptionDemand],
) -> Result<CapacityReport, Error> {
    let mut resources = BTreeSet::new();
    let mut domain = None;
    let mut windows = Vec::new();
    for option in selected {
        for demand in &option.resources {
            resources.insert(demand.resource.clone());
            windows.push(&demand.window);
            if let Some(amount) = &demand.amount {
                valid_quantity(amount)?;
            }
        }
    }
    for band in &snapshot.bands {
        valid_quantity(&band.amount)?;
        windows.push(&band.window);
    }
    for commitment in &snapshot.commitments {
        valid_quantity(&commitment.amount)?;
        windows.push(&commitment.window);
    }
    for window in windows {
        valid_window(window)?;
        if domain.as_ref().is_some_and(|d| d != &window.start.domain) {
            return Err(Error::Clock);
        }
        domain = Some(window.start.domain.clone());
    }
    if selected
        .iter()
        .map(|o| (&o.option.case.id, &o.option.option.id))
        .collect::<BTreeSet<_>>()
        .len()
        != selected.len()
        || snapshot
            .commitments
            .iter()
            .map(|c| &c.pin.id)
            .collect::<BTreeSet<_>>()
            .len()
            != snapshot.commitments.len()
    {
        return Err(Error::Invalid);
    }
    let mut slices = Vec::new();
    for resource in resources {
        let demands: Vec<_> = selected
            .iter()
            .flat_map(|o| {
                o.resources
                    .iter()
                    .filter(|d| d.resource == resource)
                    .map(move |d| (o, d))
            })
            .collect();
        let bands: Vec<_> = snapshot
            .bands
            .iter()
            .filter(|b| b.resource == resource)
            .collect();
        let commitments: Vec<_> = snapshot
            .commitments
            .iter()
            .filter(|c| c.resource == resource)
            .collect();
        let mut boundaries = BTreeSet::new();
        for window in demands
            .iter()
            .map(|(_, d)| &d.window)
            .chain(bands.iter().map(|b| &b.window))
            .chain(commitments.iter().map(|c| &c.window))
        {
            boundaries.extend([window.start.value, window.end.value]);
        }
        let boundaries: Vec<_> = boundaries.into_iter().collect();
        for pair in boundaries.windows(2) {
            let active: Vec<_> = demands
                .iter()
                .filter(|(_, d)| covers(&d.window, pair[0]))
                .collect();
            if active.is_empty() {
                continue;
            }
            let capacity: Vec<_> = bands
                .iter()
                .filter(|b| covers(&b.window, pair[0]))
                .collect();
            // Overlapping capacity bands could double-count the same pool.
            if capacity.len() > 1 {
                return Err(Error::Invalid);
            }
            let committed: Vec<_> = commitments
                .iter()
                .filter(|c| covers(&c.window, pair[0]))
                .collect();
            let mut unknown = !snapshot.fresh || capacity.is_empty();
            let mut min = 0i64;
            let mut max = 0i64;
            let unit = capacity
                .first()
                .map(|b| b.amount.unit.as_str())
                .or_else(|| committed.first().map(|c| c.amount.unit.as_str()))
                .or_else(|| {
                    active
                        .iter()
                        .find_map(|(_, d)| d.amount.as_ref().map(|q| q.unit.as_str()))
                });
            let mut add = |q: &Quantity| -> Result<(), Error> {
                if unit.is_some_and(|u| u != q.unit) {
                    return Err(Error::Invalid);
                }
                min = min.checked_add(q.minimum).ok_or(Error::Limit)?;
                max = max.checked_add(q.maximum).ok_or(Error::Limit)?;
                Ok(())
            };
            for commitment in &committed {
                add(&commitment.amount)?;
            }
            let mut claimed_reservations = BTreeSet::new();
            for (option, demand) in &active {
                if let Some(reservation) = &demand.reservation {
                    let reserved = committed
                        .iter()
                        .find(|c| &c.pin == reservation)
                        .ok_or(Error::Denied)?;
                    if !claimed_reservations.insert(reservation.clone())
                        || demand.amount.as_ref() != Some(&reserved.amount)
                        || demand.window != reserved.window
                        || option.principal != reserved.principal
                    {
                        return Err(Error::Denied);
                    }
                    // Already in committed: do not count it a second time.
                } else if let Some(quantity) = &demand.amount {
                    add(quantity)?;
                } else {
                    unknown = true;
                }
            }
            let finding = if unknown {
                CapacityFinding::Unknown
            } else if let Some(band) = capacity.first() {
                if min > band.amount.maximum {
                    CapacityFinding::OverCapacity {
                        minimum_shortfall: min
                            .checked_sub(band.amount.maximum)
                            .ok_or(Error::Limit)?,
                    }
                } else if max <= band.amount.minimum
                    && band.certainty == CapacityCertainty::Confirmed
                {
                    CapacityFinding::Fits
                } else {
                    CapacityFinding::Conditional
                }
            } else {
                CapacityFinding::Unknown
            };
            slices.push(CapacitySlice {
                resource: resource.clone(),
                window: TimeWindow {
                    start: TimePoint {
                        domain: domain.clone().ok_or(Error::Clock)?,
                        value: pair[0],
                    },
                    end: TimePoint {
                        domain: domain.clone().ok_or(Error::Clock)?,
                        value: pair[1],
                    },
                },
                finding,
                options: active.iter().map(|(o, _)| o.option.clone()).collect(),
                commitments: committed.iter().map(|c| c.pin.clone()).collect(),
                evidence: capacity.iter().map(|b| b.evidence.clone()).collect(),
            });
        }
    }
    Ok(CapacityReport {
        snapshot_version: snapshot.version,
        slices,
    })
}

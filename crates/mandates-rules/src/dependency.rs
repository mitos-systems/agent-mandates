//! Versioned dependency DAG. Versions are never rewritten, and downstream
//! invalidation follows indexed edges rather than an all-actor scan.

use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Versioned dependencies used to propagate invalidation and review requirements.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DependencyGraph {
    limit: usize,
    revisions: BTreeMap<ObjectId, Vec<DependencyNode>>,
    dependents: BTreeMap<ObjectId, BTreeSet<ObjectId>>,
}

impl DependencyGraph {
    pub(crate) fn capacity(&self) -> usize {
        self.limit
    }
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            revisions: BTreeMap::new(),
            dependents: BTreeMap::new(),
        }
    }
    pub fn head(&self, id: &ObjectId) -> Option<&DependencyNode> {
        self.revisions.get(id).and_then(|v| v.last())
    }
    pub fn revision(&self, pin: &Pin) -> Option<&DependencyNode> {
        self.revisions.get(&pin.id)?.iter().find(|n| &n.pin == pin)
    }

    pub fn current(&self, pin: &Pin) -> bool {
        self.head(&pin.id)
            .is_some_and(|n| &n.pin == pin && n.invalidated_by.is_empty())
    }

    /// All stored dependencies, including derived copies, retain their lineage.
    pub fn closure(&self, pins: &BTreeSet<Pin>) -> Result<BTreeSet<Pin>, Error> {
        let mut pending: Vec<_> = pins.iter().cloned().collect();
        let mut result = BTreeSet::new();
        while let Some(pin) = pending.pop() {
            if !result.insert(pin.clone()) {
                continue;
            }
            if result.len() > self.limit {
                return Err(Error::Limit);
            }
            let node = self.revision(&pin).ok_or(Error::Denied)?;
            pending.extend(node.dependencies.iter().cloned());
        }
        Ok(result)
    }

    pub fn unresolved(&self, pin: &Pin) -> Result<BTreeSet<String>, Error> {
        let mut result = BTreeSet::new();
        for reference in self.closure(&BTreeSet::from([pin.clone()]))? {
            let node = self.revision(&reference).ok_or(Error::Denied)?;
            result.extend(node.unresolved.iter().cloned());
        }
        Ok(result)
    }

    pub fn put(
        &mut self,
        pin: Pin,
        dependencies: BTreeSet<Pin>,
        mode: InvalidationMode,
        unresolved: BTreeSet<String>,
    ) -> Result<DependencyChange, Error> {
        self.put_replacing(pin, dependencies, mode, unresolved, None)
    }

    /// Validate both edges and any historical correction before mutating
    /// either index. Only fresh review-only contributions can supersede.
    pub(crate) fn put_replacing(
        &mut self,
        pin: Pin,
        dependencies: BTreeSet<Pin>,
        mode: InvalidationMode,
        unresolved: BTreeSet<String>,
        original: Option<&Pin>,
    ) -> Result<DependencyChange, Error> {
        let old = self.head(&pin.id);
        if old.is_some_and(|n| n.mode == InvalidationMode::ReviewOnly) {
            return Err(Error::Denied);
        }
        let expected = old
            .map(|n| n.pin.version.next())
            .transpose()?
            .unwrap_or(Version(1));
        if pin.version != expected {
            return Err(Error::Stale);
        }
        if checked_count(self.revisions.values().map(Vec::len))? >= self.limit {
            return Err(Error::Limit);
        }
        let closure = self.closure(&dependencies)?;
        if closure.iter().any(|p| p.id == pin.id) {
            return Err(Error::Invalid);
        }
        if dependencies.iter().any(|p| !self.current(p)) {
            return Err(Error::Stale);
        }
        if let Some(original) = original {
            if !self.current(original) {
                return Err(Error::Stale);
            }
            if old.is_some()
                || mode != InvalidationMode::ReviewOnly
                || self
                    .head(&original.id)
                    .is_none_or(|n| n.mode != InvalidationMode::ReviewOnly)
                || closure.iter().any(|p| p.id == original.id)
            {
                return Err(Error::Invalid);
            }
        }
        if let Some(old) = self.revisions.get(&pin.id).and_then(|v| v.last()) {
            for dep in &old.dependencies {
                if let Some(children) = self.dependents.get_mut(&dep.id) {
                    children.remove(&pin.id);
                }
            }
        }
        for dep in &dependencies {
            self.dependents
                .entry(dep.id.clone())
                .or_default()
                .insert(pin.id.clone());
        }
        self.revisions
            .entry(pin.id.clone())
            .or_default()
            .push(DependencyNode {
                pin: pin.clone(),
                dependencies,
                mode,
                unresolved,
                invalidated_by: BTreeSet::new(),
            });
        if let Some(original) = original {
            self.revisions
                .get_mut(&original.id)
                .and_then(|v| v.last_mut())
                .expect("validated current original")
                .invalidated_by
                .insert(pin.clone());
            self.invalidate_dependents(original);
        }
        Ok(self.invalidate_dependents(&pin))
    }

    fn invalidate_dependents(&mut self, source: &Pin) -> DependencyChange {
        let mut change = DependencyChange {
            source: source.clone(),
            stale: BTreeSet::new(),
            review: BTreeSet::new(),
        };
        let mut pending: Vec<_> = self
            .dependents
            .get(&source.id)
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        let mut seen = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(children) = self.dependents.get(&id) {
                pending.extend(children.iter().cloned());
            }
            if let Some(node) = self.revisions.get_mut(&id).and_then(|v| v.last_mut()) {
                node.invalidated_by.insert(source.clone());
                match node.mode {
                    InvalidationMode::Recompute => {
                        change.stale.insert(id);
                    }
                    InvalidationMode::ReviewOnly => {
                        change.review.insert(id);
                    }
                }
            }
        }
        change
    }
}

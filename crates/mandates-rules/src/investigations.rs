//! Persistent work state for governed case investigation plans. The host owns
//! research execution and durable transactions; this library performs no I/O.
use crate::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Trusted host authentication, metering and current snapshots. Cost is not an
/// agent-controlled field in InvestigationRequest.
pub struct InvestigationHost<'a> {
    pub caller: &'a CallerId,
    pub human: Option<&'a AuthenticatedHuman>,
    pub authority: &'a AuthoritySnapshot,
    pub now: &'a TimePoint,
    pub information: &'a InformationSpace,
    pub exchanges: &'a ExchangeBook,
    pub verification: Option<&'a VerificationAuthority>,
    pub cost: u64,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Work {
    case: Pin,
    plan: Pin,
    representative: RepresentativeId,
    task: InvestigationTask,
    spent: u64,
    wake_at: Option<TimePoint>,
    wakes: Vec<InvestigationWake>,
    seen: BTreeSet<Pin>,
}

fn task_id(case: &ObjectId, plan: &Pin) -> Result<ObjectId, Error> {
    let identity = serde_json::to_vec(&(case, plan)).map_err(|_| Error::Invalid)?;
    Ok(ObjectId(format!(
        "investigation.work.{:x}",
        Sha256::digest(identity)
    )))
}

impl Work {
    // Older books used a book-local sequence. Keep their public task pins
    // stable, but always namespace the shared ledger by case and exact plan.
    fn funding(&self) -> Result<InvestigationFunding, Error> {
        Ok(InvestigationFunding {
            task: Pin {
                id: task_id(&self.case.id, &self.plan)?,
                version: self.task.pin.version,
            },
            budget: self.task.budget,
            release: terminal(&self.task.state),
        })
    }

    fn clear_wait(&mut self) {
        if let Some(last) = self.wakes.last() {
            self.task.cursor = last.sequence;
        }
        self.wakes.clear();
        self.seen.clear();
        self.task.wait_subscriptions.clear();
        self.wake_at = None;
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct WorkRetry {
    key: [u8; 32],
    digest: [u8; 32],
    receipt: Pin,
}

/// Investigation tasks, work receipts and pending source or timer notifications.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvestigationBook {
    clock: TimePoint,
    limits: InvestigationLimits,
    tasks: BTreeMap<ObjectId, Work>,
    subscriptions: BTreeMap<ObjectId, BTreeSet<ObjectId>>,
    timers: BTreeMap<u64, BTreeSet<ObjectId>>,
    retries: Vec<WorkRetry>,
}
impl std::fmt::Debug for InvestigationBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InvestigationBook")
            .field("tasks", &self.tasks.len())
            .finish_non_exhaustive()
    }
}

impl InvestigationBook {
    pub fn new(clock: TimePoint, limits: InvestigationLimits) -> Self {
        Self {
            clock,
            limits,
            tasks: BTreeMap::new(),
            subscriptions: BTreeMap::new(),
            timers: BTreeMap::new(),
            retries: vec![],
        }
    }
    fn time(&self, now: &TimePoint) -> Result<(), Error> {
        if now.domain != self.clock.domain || now.value < self.clock.value {
            Err(Error::Clock)
        } else {
            Ok(())
        }
    }

    /// All book and registry changes publish together in memory after checks.
    /// Hosts must persist both plus their own I/O intent in one transaction.
    pub fn apply(
        &mut self,
        registry: &mut Registry,
        host: &InvestigationHost<'_>,
        cases: &CaseWorkspace,
        request: InvestigationRequest,
    ) -> Result<Pin, Error> {
        Ok(self.apply_with_event(registry, host, cases, request)?.0)
    }

    /// Expose registry events for pledge opening, metered spend and release.
    /// Persist both stores and the optional event in the same transaction.
    pub fn apply_with_event(
        &mut self,
        registry: &mut Registry,
        host: &InvestigationHost<'_>,
        cases: &CaseWorkspace,
        request: InvestigationRequest,
    ) -> Result<(Pin, Option<RegistryEvent>), Error> {
        self.time(host.now)?;
        if request.key.is_empty() || request.key.len() > 4096 {
            return Err(Error::Invalid);
        }
        let rep = registry
            .representative(&request.representative)
            .ok_or(Error::Denied)?
            .clone();
        let gate = InformationGate {
            registry,
            authority: host.authority,
            now: host.now,
        };
        let access = CaseAccess {
            exchanges: host.exchanges,
            information: host.information,
            gate: &gate,
            caller: &rep.actor,
            reader: &rep.id,
            verification: host.verification,
        };
        let header = &cases.authorize_case(&access)?.header;
        let (plan, cancellation) = match &request.command {
            InvestigationCommand::Open { plan } => (plan.clone(), None),
            InvestigationCommand::Advance { task, action } => {
                let work = self.tasks.get(&task.id).ok_or(Error::Denied)?;
                let cancel = matches!(action, InvestigationAction::Cancel);
                (work.plan.clone(), cancel.then_some(&work.task))
            }
        };
        // Cancellation only needs the original task binding. Its publication
        // may have been erased while the unused budget is still pledged.
        let (definition, current) = if let Some(task) = cancellation {
            (task.clone(), false)
        } else {
            let view = cases.work_reference(&access, &plan)?;
            let CaseArtifact::Investigation(definition) = view.document.artifact else {
                return Err(Error::Invalid);
            };
            (definition, view.current)
        };
        let human_method = matches!(
            definition.method,
            InvestigationMethod::HumanInterview | InvestigationMethod::HumanJudgment
        );
        if human_method {
            let human = host.human.ok_or(Error::Denied)?;
            if human.caller != *host.caller
                || human.caller != definition.owner
                || human.principal != rep.principal
                || !host.authority.can_issue(&human.principal, &human.caller)
            {
                return Err(Error::Denied);
            }
        } else if host.human.is_some() || host.caller != &rep.actor || definition.owner != rep.actor
        {
            return Err(Error::Denied);
        }
        let mut scope = cases.work_scope(&access)?;
        // The owner's own principal is not an outbound recipient.
        scope.recipients.remove(&rep.principal);
        registry.authorize(&rep.actor, host.authority, host.now, &rep.id, &scope)?;
        scope.operation = Operation::Disclose;
        registry.authorize(&rep.actor, host.authority, host.now, &rep.id, &scope)?;
        let key: [u8; 32] = Sha256::digest(
            serde_json::to_vec(&(host.caller, &header.pin.id, &request.key))
                .map_err(|_| Error::Invalid)?,
        )
        .into();
        let digest: [u8; 32] =
            Sha256::digest(serde_json::to_vec(&(&request, host.cost)).map_err(|_| Error::Invalid)?)
                .into();
        if let Some(old) = self.retries.iter().find(|r| r.key == key) {
            return if old.digest == digest {
                Ok((old.receipt.clone(), None))
            } else {
                Err(Error::Conflict)
            };
        }
        if self.retries.len() >= self.limits.receipts {
            return Err(Error::Limit);
        }
        if cancellation.is_none() && host.now.value >= header.deadline.value {
            return Err(Error::Stale);
        }
        let mut work = match &request.command {
            InvestigationCommand::Open { .. } => {
                if !current
                    || host.now.value >= definition.deadline.value
                    || definition.deadline.value > header.deadline.value
                {
                    return Err(Error::Stale);
                }
                if self.tasks.len() >= self.limits.tasks {
                    return Err(Error::Limit);
                }
                if self
                    .tasks
                    .values()
                    .any(|w| w.case.id == header.pin.id && w.plan == plan)
                {
                    return Err(Error::Conflict);
                }
                let mut task = definition;
                task.pin = Pin {
                    id: task_id(&header.pin.id, &plan)?,
                    version: Version(1),
                };
                Work {
                    case: header.pin.clone(),
                    plan,
                    representative: rep.id.clone(),
                    task,
                    spent: 0,
                    wake_at: None,
                    wakes: vec![],
                    seen: BTreeSet::new(),
                }
            }
            InvestigationCommand::Advance { task, action } => {
                let mut work = self.tasks.get(&task.id).ok_or(Error::Denied)?.clone();
                if work.case.id != header.pin.id || work.representative != rep.id {
                    return Err(Error::Denied);
                }
                if work.task.pin != *task {
                    return Err(Error::Stale);
                }
                if terminal(&work.task.state) {
                    return Err(Error::Invalid);
                }
                if !matches!(action, InvestigationAction::Cancel)
                    && (!current
                        || work.case != header.pin
                        || host.now.value >= work.task.deadline.value)
                {
                    return Err(Error::Stale);
                }
                match action {
                    InvestigationAction::Start
                        if work.task.state == InvestigationState::Planned =>
                    {
                        work.task.state = InvestigationState::Working
                    }
                    InvestigationAction::Wait {
                        subscriptions,
                        wake_at,
                    } if work.task.state == InvestigationState::Working => {
                        if subscriptions.len() > self.limits.subscriptions
                            || subscriptions.iter().collect::<BTreeSet<_>>().len()
                                != subscriptions.len()
                            || (subscriptions.is_empty() && wake_at.is_none())
                        {
                            return Err(Error::Invalid);
                        }
                        for pin in subscriptions {
                            if !cases.work_reference(&access, pin)?.current {
                                return Err(Error::Stale);
                            }
                        }
                        if let Some(at) = wake_at {
                            if at.domain != host.now.domain {
                                return Err(Error::Clock);
                            }
                            if at.value <= host.now.value || at.value >= work.task.deadline.value {
                                return Err(Error::Invalid);
                            }
                        }
                        work.task.state = InvestigationState::Waiting;
                        work.task.wait_subscriptions = subscriptions.clone();
                        work.wake_at = wake_at.clone();
                    }
                    InvestigationAction::Resume { through }
                        if work.task.state == InvestigationState::Waiting =>
                    {
                        if work.wakes.last().map(|w| w.sequence) != Some(*through) {
                            return Err(Error::Stale);
                        }
                        work.task.cursor = *through;
                        work.wakes.clear();
                        work.task.wait_subscriptions.clear();
                        work.wake_at = None;
                        work.task.state = InvestigationState::Working;
                    }
                    InvestigationAction::Finish { evidence }
                        if work.task.state == InvestigationState::Working =>
                    {
                        if evidence.is_empty()
                            || evidence.len() > self.limits.subscriptions
                            || evidence.iter().collect::<BTreeSet<_>>().len() != evidence.len()
                        {
                            return Err(Error::Invalid);
                        }
                        let mut uncertainty = BTreeSet::new();
                        for pin in evidence {
                            let view = cases.work_reference(&access, pin)?;
                            if !view.current {
                                return Err(Error::Stale);
                            }
                            if !matches!(view.document.artifact, CaseArtifact::Evidence(_)) {
                                return Err(Error::Invalid);
                            }
                            uncertainty.extend(view.unresolved);
                        }
                        work.task.state = if uncertainty.is_empty() {
                            InvestigationState::Completed
                        } else {
                            InvestigationState::Inconclusive
                        };
                        work.task.completion = Some(InvestigationReceipt {
                            question: work.task.question.clone(),
                            evidence: evidence.clone(),
                            at: host.now.clone(),
                            uncertainty: uncertainty.into_iter().collect(),
                        });
                    }
                    InvestigationAction::Fail => work.task.state = InvestigationState::Failed,
                    InvestigationAction::Cancel => work.task.state = InvestigationState::Cancelled,
                    _ => return Err(Error::Invalid),
                }
                work.task.pin.version = work.task.pin.version.next()?;
                work
            }
        };
        work.spent = work.spent.checked_add(host.cost).ok_or(Error::Limit)?;
        if work.spent > work.task.budget {
            return Err(Error::Limit);
        }
        if terminal(&work.task.state) {
            work.clear_wait();
        }
        let receipt = work.task.pin.clone();
        let opening = matches!(request.command, InvestigationCommand::Open { .. });
        let release = terminal(&work.task.state);
        let live = self
            .tasks
            .values()
            .filter(|w| !terminal(&w.task.state))
            .count();
        // Keep one receipt for cancellation per live task, including this one.
        if !release
            && checked_count([self.retries.len(), 1, live, usize::from(opening)])?
                > self.limits.receipts
        {
            return Err(Error::Limit);
        }

        // The registry write is the final fallible step. Zero-cost opening
        // and closing still change the shared pledge ledger.
        let event = if opening || host.cost > 0 || release {
            let identity =
                serde_json::to_vec(&(&work.case.id, &receipt)).map_err(|_| Error::Invalid)?;
            // Keep the key within the space used by legacy task keys, even
            // when the case and plan IDs are long.
            let digest = format!("{:x}", Sha256::digest(identity));
            let charge = registry.record_event(
                &rep.actor,
                host.authority,
                host.now,
                &format!("inv:{}", &digest[..32]),
                Command::Spend {
                    id: rep.id,
                    expected: rep.version,
                    amount: host.cost,
                },
                Some(work.funding()?),
            )?;
            Some(charge.1.ok_or(Error::Conflict)?)
        } else {
            None
        };
        self.index(&work);
        self.tasks.insert(receipt.id.clone(), work);
        self.retries.push(WorkRetry {
            key,
            digest,
            receipt: receipt.clone(),
        });
        self.clock = host.now.clone();
        Ok((receipt, event))
    }

    /// At upgrade, register outstanding work from a pre-pledge backup.
    /// Run once for each legacy book in a single host checkpoint before use.
    /// This preserves task pins, prior spend and the registry journal.
    pub fn migrate_pledges(&self, registry: &mut Registry) -> Result<(), Error> {
        let mut staged = registry.clone();
        for work in self.tasks.values().filter(|w| !terminal(&w.task.state)) {
            staged.restore_pledge(&work.representative, work.funding()?, work.spent)?;
        }
        *registry = staged;
        Ok(())
    }

    /// Retire all but the newest retry records at a durable host checkpoint.
    pub fn checkpoint_receipts(&mut self, retain: usize) -> usize {
        let count = self.retries.len().saturating_sub(retain);
        self.retries.drain(..count);
        count
    }

    fn index(&mut self, work: &Work) {
        // Remove this task's old index entries only; no representative scan.
        if let Some(old) = self.tasks.get(&work.task.pin.id) {
            for source in &old.task.wait_subscriptions {
                if let Some(ids) = self.subscriptions.get_mut(&source.id) {
                    ids.remove(&old.task.pin.id);
                    if ids.is_empty() {
                        self.subscriptions.remove(&source.id);
                    }
                }
            }
            if let Some(at) = &old.wake_at {
                let empty = self.timers.get_mut(&at.value).is_some_and(|ids| {
                    ids.remove(&old.task.pin.id);
                    ids.is_empty()
                });
                if empty {
                    self.timers.remove(&at.value);
                }
            }
        }
        if work.task.state == InvestigationState::Waiting {
            for source in &work.task.wait_subscriptions {
                self.subscriptions
                    .entry(source.id.clone())
                    .or_default()
                    .insert(work.task.pin.id.clone());
            }
            if let Some(at) = &work.wake_at {
                self.timers
                    .entry(at.value)
                    .or_default()
                    .insert(work.task.pin.id.clone());
            }
        }
    }

    pub fn project(
        &self,
        access: &CaseAccess<'_, '_>,
        cases: &CaseWorkspace,
        task: &ObjectId,
    ) -> Result<InvestigationProgress, Error> {
        self.time(access.gate.now)?;
        let work = self.tasks.get(task).ok_or(Error::Denied)?;
        let header = &cases.authorize_case(access)?.header;
        if header.pin.id != work.case.id {
            return Err(Error::Denied);
        }
        let mut current = cases.work_reference(access, &work.plan)?.current
            && header.pin == work.case
            && access.gate.now.value < header.deadline.value
            && access.gate.now.value < work.task.deadline.value;
        let owner = access
            .gate
            .registry
            .representative(&work.representative)
            .ok_or(Error::Denied)?;
        let mut scope = cases.work_scope(access)?;
        scope.recipients.remove(&owner.principal);
        current &= access
            .gate
            .registry
            .authorize(
                &owner.actor,
                access.gate.authority,
                access.gate.now,
                &owner.id,
                &scope,
            )
            .is_ok();
        scope.operation = Operation::Disclose;
        current &= access
            .gate
            .registry
            .authorize(
                &owner.actor,
                access.gate.authority,
                access.gate.now,
                &owner.id,
                &scope,
            )
            .is_ok();
        if matches!(
            work.task.method,
            InvestigationMethod::HumanInterview | InvestigationMethod::HumanJudgment
        ) {
            current &= access
                .gate
                .authority
                .can_issue(&owner.principal, &work.task.owner);
        }
        if let Some(receipt) = &work.task.completion {
            for evidence in &receipt.evidence {
                current &= cases.work_reference(access, evidence)?.current;
            }
        }
        for wake in &work.wakes {
            if let Some(source) = &wake.source {
                cases.work_reference(access, source)?;
            }
        }
        for source in &work.task.wait_subscriptions {
            cases.work_reference(access, source)?;
        }
        let mut task = work.task.clone();
        if !current
            && !matches!(
                task.state,
                InvestigationState::Cancelled | InvestigationState::Failed
            )
        {
            task.state = InvestigationState::Stale;
        }
        Ok(InvestigationProgress {
            plan: work.plan.clone(),
            task,
            spent: work.spent,
            inputs_current: current,
            wakes: work.wakes.clone(),
        })
    }

    /// Host forwards committed case changes. Only indexed, waiting tasks wake.
    pub fn notify(
        &mut self,
        access: &CaseAccess<'_, '_>,
        cases: &CaseWorkspace,
        changed: Pin,
    ) -> Result<(), Error> {
        self.time(access.gate.now)?;
        if !cases.work_reference(access, &changed)?.current {
            return Err(Error::Stale);
        }
        let header = &cases.authorize_case(access)?.header;
        let ids = self
            .subscriptions
            .get(&changed.id)
            .cloned()
            .unwrap_or_default();
        self.wake_batch(header, access.gate.now, ids, Some(changed))
    }

    pub fn notify_due(
        &mut self,
        access: &CaseAccess<'_, '_>,
        cases: &CaseWorkspace,
    ) -> Result<(), Error> {
        self.time(access.gate.now)?;
        let header = &cases.authorize_case(access)?.header;
        let ids = self
            .timers
            .range(..=access.gate.now.value)
            .flat_map(|(_, ids)| ids.iter().cloned())
            .collect();
        self.wake_batch(header, access.gate.now, ids, None)
    }

    /// Stage only changed tasks. Reclaim expired wakes before testing capacity,
    /// even when a delayed poll includes both expired and live timers.
    fn wake_batch(
        &mut self,
        header: &DecisionCase,
        now: &TimePoint,
        ids: BTreeSet<ObjectId>,
        source: Option<Pin>,
    ) -> Result<(), Error> {
        let mut staged = Vec::new();
        let mut retained = 0usize;
        for work in self.tasks.values() {
            if work.task.deadline.value <= now.value
                || (work.case.id == header.pin.id && work.case != header.pin)
            {
                if work.wake_at.is_some()
                    || !work.task.wait_subscriptions.is_empty()
                    || !work.wakes.is_empty()
                    || !work.seen.is_empty()
                {
                    let mut updated = work.clone();
                    updated.clear_wait();
                    staged.push(updated);
                }
            } else {
                retained = checked_count([retained, work.wakes.len(), work.seen.len()])?;
            }
        }
        for id in ids {
            let work = self.tasks.get(&id).ok_or(Error::Invalid)?;
            if work.case != header.pin || work.task.deadline.value <= now.value {
                continue;
            }
            let mut updated = work.clone();
            if let Some(changed) = &source {
                if !work
                    .task
                    .wait_subscriptions
                    .iter()
                    .any(|p| p.id == changed.id && changed.version > p.version)
                    || !updated.seen.insert(changed.clone())
                {
                    continue;
                }
            } else {
                updated.wake_at = None;
            }
            retained = checked_count([retained, 1, usize::from(source.is_some())])?;
            if retained > self.limits.events {
                return Err(Error::Limit);
            }
            let sequence = work
                .task
                .cursor
                .checked_add(work.wakes.len() as u64)
                .and_then(|v| v.checked_add(1))
                .ok_or(Error::Limit)?;
            updated.wakes.push(InvestigationWake {
                sequence,
                source: source.clone(),
                at: now.clone(),
            });
            staged.push(updated);
        }
        for updated in staged {
            self.index(&updated);
            self.tasks.insert(updated.task.pin.id.clone(), updated);
        }
        self.clock = now.clone();
        Ok(())
    }
}

fn terminal(state: &InvestigationState) -> bool {
    matches!(
        state,
        InvestigationState::Completed
            | InvestigationState::Inconclusive
            | InvestigationState::Failed
            | InvestigationState::Cancelled
    )
}

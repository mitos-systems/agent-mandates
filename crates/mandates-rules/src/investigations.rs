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

    /// Return any new registry spend event alongside the task receipt. Free
    /// actions and retries produce no event. Persist the book and registry together.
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
        let header = cases.header(&access)?;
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
        let mut next = self.clone();
        let mut work = match &request.command {
            InvestigationCommand::Open { .. } => {
                if !current
                    || host.now.value >= definition.deadline.value
                    || definition.deadline.value > header.deadline.value
                {
                    return Err(Error::Stale);
                }
                if next.tasks.len() >= self.limits.tasks {
                    return Err(Error::Limit);
                }
                if next
                    .tasks
                    .values()
                    .any(|w| w.case.id == header.pin.id && w.plan == plan)
                {
                    return Err(Error::Conflict);
                }
                let pledged = next
                    .tasks
                    .values()
                    .filter(|w| w.representative == rep.id && !terminal(&w.task.state))
                    .try_fold(0u64, |sum, w| {
                        sum.checked_add(w.task.budget.checked_sub(w.spent).ok_or(Error::Invalid)?)
                            .ok_or(Error::Limit)
                    })?;
                if pledged.checked_add(definition.budget).ok_or(Error::Limit)?
                    > rep.available_budget
                {
                    return Err(Error::Limit);
                }
                let mut task = definition;
                task.pin = Pin {
                    id: ObjectId(format!(
                        "investigation.work.{}",
                        next.tasks.len().checked_add(1).ok_or(Error::Limit)?
                    )),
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
                let mut work = next.tasks.get(&task.id).ok_or(Error::Denied)?.clone();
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
                        if subscriptions.len() > next.limits.subscriptions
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
                            || evidence.len() > next.limits.subscriptions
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
            if let Some(last) = work.wakes.last() {
                work.task.cursor = last.sequence;
            }
            work.wakes.clear();
            work.seen.clear();
            work.task.wait_subscriptions.clear();
            work.wake_at = None;
        }
        let receipt = work.task.pin.clone();
        next.index(&work);
        next.tasks.insert(receipt.id.clone(), work);
        next.retries.push(WorkRetry {
            key,
            digest,
            receipt: receipt.clone(),
        });
        next.clock = host.now.clone();
        // Registry::apply is atomic and is the final fallible step.
        let event = if host.cost > 0 {
            registry
                .apply_with_event(
                    &rep.actor,
                    host.authority,
                    host.now,
                    &format!("investigation:{}:{}", receipt.id.0, receipt.version.0),
                    Command::Spend {
                        id: rep.id,
                        expected: rep.version,
                        amount: host.cost,
                    },
                )?
                .1
        } else {
            None
        };
        *self = next;
        Ok((receipt, event))
    }

    fn index(&mut self, work: &Work) {
        // Remove this task's old index entries only; no representative scan.
        if let Some(old) = self.tasks.get(&work.task.pin.id) {
            for source in &old.task.wait_subscriptions {
                if let Some(ids) = self.subscriptions.get_mut(&source.id) {
                    ids.remove(&old.task.pin.id);
                }
            }
            if let Some(ids) = old
                .wake_at
                .as_ref()
                .and_then(|at| self.timers.get_mut(&at.value))
            {
                ids.remove(&old.task.pin.id);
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
        let header = cases.header(access)?;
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
        let case = cases.header(access)?.pin.id;
        let ids = self
            .subscriptions
            .get(&changed.id)
            .cloned()
            .unwrap_or_default();
        let mut next = self.clone();
        for id in ids {
            let work = next.tasks.get(&id).ok_or(Error::Invalid)?;
            if work.case.id != case
                || work.seen.contains(&changed)
                || !work
                    .task
                    .wait_subscriptions
                    .iter()
                    .any(|p| p.id == changed.id && changed.version > p.version)
            {
                continue;
            }
            next.enqueue(&id, Some(changed.clone()), access.gate.now)?;
            next.tasks
                .get_mut(&id)
                .ok_or(Error::Invalid)?
                .seen
                .insert(changed.clone());
        }
        next.clock = access.gate.now.clone();
        *self = next;
        Ok(())
    }

    pub fn notify_due(
        &mut self,
        access: &CaseAccess<'_, '_>,
        cases: &CaseWorkspace,
    ) -> Result<(), Error> {
        self.time(access.gate.now)?;
        let case = cases.header(access)?.pin.id;
        let ids: Vec<_> = self
            .timers
            .range(..=access.gate.now.value)
            .flat_map(|(_, ids)| ids.iter().cloned())
            .collect();
        let mut next = self.clone();
        for id in ids {
            let work = next.tasks.get(&id).ok_or(Error::Invalid)?;
            if work.case.id != case {
                continue;
            }
            let mut updated = work.clone();
            updated.wake_at = None;
            next.index(&updated);
            next.tasks.insert(id.clone(), updated);
            next.enqueue(&id, None, access.gate.now)?;
        }
        next.clock = access.gate.now.clone();
        *self = next;
        Ok(())
    }

    fn enqueue(&mut self, id: &ObjectId, source: Option<Pin>, at: &TimePoint) -> Result<(), Error> {
        let retained = checked_count(
            self.tasks
                .values()
                .flat_map(|w| [w.wakes.len(), w.seen.len()]),
        )?;
        if retained
            .checked_add(if source.is_some() { 2 } else { 1 })
            .ok_or(Error::Limit)?
            > self.limits.events
        {
            return Err(Error::Limit);
        }
        let work = self.tasks.get_mut(id).ok_or(Error::Denied)?;
        let sequence = work
            .task
            .cursor
            .checked_add(work.wakes.len() as u64)
            .and_then(|v| v.checked_add(1))
            .ok_or(Error::Limit)?;
        work.wakes.push(InvestigationWake {
            sequence,
            source,
            at: at.clone(),
        });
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

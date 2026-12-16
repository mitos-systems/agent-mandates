use super::*;

fn book() -> InvestigationBook {
    InvestigationBook::new(
        time(0),
        InvestigationLimits {
            tasks: 16,
            receipts: 64,
            events: 64,
            subscriptions: 16,
        },
    )
}
fn shared_evidence(id: &str, version: u64) -> CaseDocument {
    let mut doc = evidence(id, version);
    if let CaseArtifact::Evidence(e) = &mut doc.artifact {
        e.uncertainty = None;
        e.provenance.audience.principals =
            ["a", "b", "c", "d"].into_iter().map(Into::into).collect();
    }
    doc
}
fn plan(id: &str, owner: CallerId, method: InvestigationMethod, budget: u64) -> CaseDocument {
    CaseDocument {
        artifact: CaseArtifact::Investigation(InvestigationTask {
            pin: pin(id, 1),
            question: pin("question", 1),
            owner,
            method,
            expected_information: "Determine whether the proposed scope works".into(),
            expected_impact: "Could change the selected option".into(),
            priority: "Resolve before committing capacity".into(),
            affected: vec![pin("option", 1)],
            dependencies: vec![],
            deadline: time(40),
            budget,
            state: InvestigationState::Planned,
            wait_subscriptions: vec![],
            cursor: 0,
            completion: None,
        }),
        relationships: vec![],
    }
}
fn setup_work() -> (Fixture, CaseWorkspace, InvestigationBook) {
    let (mut f, mut cases) = setup();
    for id in ["question", "answer", "other-answer"] {
        f.publish_governed(&mut cases, "a", id, &shared_evidence(id, 1))
            .unwrap();
    }
    (f, cases, book())
}
impl Fixture {
    fn work(
        &mut self,
        work: &mut InvestigationBook,
        cases: &CaseWorkspace,
        who: &str,
        key: &str,
        command: InvestigationCommand,
        cost: u64,
    ) -> Result<Pin, Error> {
        let caller = actor(who);
        work.apply(
            &mut self.registry,
            &InvestigationHost {
                caller: &caller,
                human: None,
                authority: &self.auth,
                now: &self.now,
                information: &self.info,
                exchanges: &self.book,
                verification: None,
                cost,
            },
            cases,
            InvestigationRequest {
                representative: who.into(),
                key: key.into(),
                command,
            },
        )
    }
    fn human_work(
        &mut self,
        work: &mut InvestigationBook,
        cases: &CaseWorkspace,
        who: &str,
        key: &str,
        command: InvestigationCommand,
    ) -> Result<Pin, Error> {
        let person = AuthenticatedHuman {
            caller: human(who),
            principal: who.into(),
        };
        work.apply(
            &mut self.registry,
            &InvestigationHost {
                caller: &person.caller,
                human: Some(&person),
                authority: &self.auth,
                now: &self.now,
                information: &self.info,
                exchanges: &self.book,
                verification: None,
                cost: 0,
            },
            cases,
            InvestigationRequest {
                representative: who.into(),
                key: key.into(),
                command,
            },
        )
    }
    fn progress(
        &self,
        work: &InvestigationBook,
        cases: &CaseWorkspace,
        task: &Pin,
    ) -> InvestigationProgress {
        self.case_access("a", |a| work.project(&a, cases, &task.id))
            .unwrap()
    }
    fn notify_work(
        &self,
        work: &mut InvestigationBook,
        cases: &CaseWorkspace,
        pin: Pin,
    ) -> Result<(), Error> {
        self.case_access("a", |a| work.notify(&a, cases, pin))
    }
}
fn advance(task: Pin, action: InvestigationAction) -> InvestigationCommand {
    InvestigationCommand::Advance { task, action }
}

#[test]
fn owner_checked_work_costs_and_retries_are_atomic_with_registry_budget() {
    let (mut f, mut cases, mut work) = setup_work();
    f.publish_governed(
        &mut cases,
        "a",
        "plan",
        &plan("plan", actor("b"), InvestigationMethod::TechnicalTest, 8),
    )
    .unwrap();
    let before = (work.clone(), f.registry.clone());
    assert_eq!(
        f.work(
            &mut work,
            &cases,
            "c",
            "wrong-owner",
            InvestigationCommand::Open {
                plan: pin("plan", 1)
            },
            0
        ),
        Err(Error::Denied)
    );
    assert_eq!((work.clone(), f.registry.clone()), before);
    let opened = f
        .work(
            &mut work,
            &cases,
            "b",
            "open",
            InvestigationCommand::Open {
                plan: pin("plan", 1),
            },
            0,
        )
        .unwrap();
    let command = advance(opened, InvestigationAction::Start);
    let working = f
        .work(&mut work, &cases, "b", "start", command.clone(), 3)
        .unwrap();
    let once = (work.clone(), f.registry.clone());
    assert_eq!(
        f.work(&mut work, &cases, "b", "start", command.clone(), 3)
            .unwrap(),
        working
    );
    assert_eq!((work.clone(), f.registry.clone()), once);
    assert_eq!(
        f.work(&mut work, &cases, "b", "start", command, 4),
        Err(Error::Conflict)
    );
    let finish = advance(
        working,
        InvestigationAction::Finish {
            evidence: vec![pin("answer", 1)],
        },
    );
    assert_eq!(
        f.work(&mut work, &cases, "b", "too-expensive", finish.clone(), 6),
        Err(Error::Limit)
    );
    assert_eq!((work.clone(), f.registry.clone()), once);
    let done = f.work(&mut work, &cases, "b", "finish", finish, 2).unwrap();
    let progress = f.progress(&work, &cases, &done);
    assert_eq!(progress.task.state, InvestigationState::Completed);
    assert_eq!(progress.spent, 5);
    assert_eq!(
        f.registry
            .representative(&"b".into())
            .unwrap()
            .available_budget,
        45
    );
    assert_eq!(
        progress.task.completion.as_ref().unwrap().question,
        pin("question", 1)
    );
    f.publish_governed(
        &mut cases,
        "a",
        "answer-corrected",
        &shared_evidence("answer", 2),
    )
    .unwrap();
    let after = f.progress(&work, &cases, &done);
    assert_eq!(after.task.state, InvestigationState::Stale);
    assert_eq!(after.task.completion, progress.task.completion);
}

#[test]
fn private_keys_and_wait_cursors_survive_restart_with_selective_duplicate_safe_wakes() {
    let (mut f, mut cases, mut work) = setup_work();
    let mut waiting = Vec::new();
    for (who, answer) in [("b", "answer"), ("c", "other-answer")] {
        let id = format!("plan-{who}");
        f.publish_governed(
            &mut cases,
            "a",
            &id,
            &plan(&id, actor(who), InvestigationMethod::PublicResearch, 8),
        )
        .unwrap();
        let opened = f
            .work(
                &mut work,
                &cases,
                who,
                "PRIVATE WORK KEY",
                InvestigationCommand::Open { plan: pin(&id, 1) },
                0,
            )
            .unwrap();
        let started = f
            .work(
                &mut work,
                &cases,
                who,
                "start",
                advance(opened, InvestigationAction::Start),
                1,
            )
            .unwrap();
        waiting.push(
            f.work(
                &mut work,
                &cases,
                who,
                "wait",
                advance(
                    started,
                    InvestigationAction::Wait {
                        subscriptions: vec![pin(answer, 1)],
                        wake_at: None,
                    },
                ),
                0,
            )
            .unwrap(),
        );
    }
    f.notify_work(&mut work, &cases, pin("answer", 1)).unwrap();
    assert!(f.progress(&work, &cases, &waiting[0]).wakes.is_empty());
    f.now = time(14);
    f.publish_governed(&mut cases, "a", "answer-v2", &shared_evidence("answer", 2))
        .unwrap();
    f.notify_work(&mut work, &cases, pin("answer", 2)).unwrap();
    let saved = serde_json::to_string(&work).unwrap();
    assert!(!saved.contains("PRIVATE WORK KEY"));
    let mut restored: InvestigationBook = serde_json::from_str(&saved).unwrap();
    f.notify_work(&mut restored, &cases, pin("answer", 2))
        .unwrap();
    assert_eq!(restored, work);
    assert_eq!(f.progress(&restored, &cases, &waiting[0]).wakes.len(), 1);
    assert!(f.progress(&restored, &cases, &waiting[1]).wakes.is_empty());
    assert_eq!(
        f.work(
            &mut restored,
            &cases,
            "b",
            "out-of-order",
            advance(
                waiting[0].clone(),
                InvestigationAction::Resume { through: 2 }
            ),
            0
        ),
        Err(Error::Stale)
    );
    let resumed = f
        .work(
            &mut restored,
            &cases,
            "b",
            "resume",
            advance(
                waiting[0].clone(),
                InvestigationAction::Resume { through: 1 },
            ),
            0,
        )
        .unwrap();
    let progress = f.progress(&restored, &cases, &resumed);
    assert_eq!(progress.task.cursor, 1);
    assert_eq!(progress.task.state, InvestigationState::Working);
    assert!(progress.wakes.is_empty());
    assert_eq!(
        f.progress(&restored, &cases, &waiting[1]).task.state,
        InvestigationState::Waiting
    );
}

#[test]
fn material_question_change_wakes_but_cannot_resume_the_old_method() {
    let (mut f, mut cases, mut work) = setup_work();
    f.publish_governed(
        &mut cases,
        "a",
        "plan",
        &plan("plan", actor("b"), InvestigationMethod::TechnicalTest, 8),
    )
    .unwrap();
    let opened = f
        .work(
            &mut work,
            &cases,
            "b",
            "open",
            InvestigationCommand::Open {
                plan: pin("plan", 1),
            },
            0,
        )
        .unwrap();
    let started = f
        .work(
            &mut work,
            &cases,
            "b",
            "start",
            advance(opened, InvestigationAction::Start),
            0,
        )
        .unwrap();
    let waiting = f
        .work(
            &mut work,
            &cases,
            "b",
            "wait",
            advance(
                started,
                InvestigationAction::Wait {
                    subscriptions: vec![pin("question", 1)],
                    wake_at: None,
                },
            ),
            0,
        )
        .unwrap();
    f.publish_governed(
        &mut cases,
        "a",
        "changed-question",
        &shared_evidence("question", 2),
    )
    .unwrap();
    f.notify_work(&mut work, &cases, pin("question", 2))
        .unwrap();
    let progress = f.progress(&work, &cases, &waiting);
    assert_eq!(progress.task.state, InvestigationState::Stale);
    assert_eq!(progress.wakes.len(), 1);
    assert_eq!(
        f.work(
            &mut work,
            &cases,
            "b",
            "stale-resume",
            advance(waiting.clone(), InvestigationAction::Resume { through: 1 }),
            0
        ),
        Err(Error::Stale)
    );
    let cancelled = f
        .work(
            &mut work,
            &cases,
            "b",
            "cancel",
            advance(waiting, InvestigationAction::Cancel),
            0,
        )
        .unwrap();
    assert_eq!(
        f.progress(&work, &cases, &cancelled).task.state,
        InvestigationState::Cancelled
    );
}

#[test]
fn human_tasks_need_actual_human_authentication_and_hypotheses_stay_inconclusive() {
    let (mut f, mut cases, mut work) = setup_work();
    let doc = plan(
        "interview",
        human("b"),
        InvestigationMethod::HumanInterview,
        8,
    );
    f.publish_governed(&mut cases, "a", "interview", &doc)
        .unwrap();
    let open = InvestigationCommand::Open {
        plan: pin("interview", 1),
    };
    assert_eq!(
        f.work(
            &mut work,
            &cases,
            "b",
            "agent-impersonation",
            open.clone(),
            0
        ),
        Err(Error::Denied)
    );
    let opened = f.human_work(&mut work, &cases, "b", "open", open).unwrap();
    let started = f
        .human_work(
            &mut work,
            &cases,
            "b",
            "start",
            advance(opened, InvestigationAction::Start),
        )
        .unwrap();
    let mut analogy = shared_evidence("analogy", 1);
    if let CaseArtifact::Evidence(e) = &mut analogy.artifact {
        e.kind = EvidenceKind::Hypothesis;
        e.claim = "A public analogy is not this customer's requirement".into();
    }
    f.publish_governed(&mut cases, "a", "analogy", &analogy)
        .unwrap();
    let finished = f
        .human_work(
            &mut work,
            &cases,
            "b",
            "finish",
            advance(
                started,
                InvestigationAction::Finish {
                    evidence: vec![pin("analogy", 1)],
                },
            ),
        )
        .unwrap();
    let progress = f.progress(&work, &cases, &finished);
    assert_eq!(progress.task.state, InvestigationState::Inconclusive);
    assert!(!progress.task.completion.unwrap().uncertainty.is_empty());
    let mut forged = doc;
    if let CaseArtifact::Investigation(t) = &mut forged.artifact {
        t.pin = pin("forged", 1);
        t.state = InvestigationState::Completed;
    }
    assert_eq!(
        f.publish_governed(&mut cases, "a", "forged-completion", &forged),
        Err(Error::Invalid)
    );
}

#[test]
fn planned_task_budgets_do_not_clone_funds_and_external_spend_cannot_be_overdrawn() {
    let (mut f, mut cases, mut work) = setup_work();
    for id in ["first", "second"] {
        f.publish_governed(
            &mut cases,
            "a",
            id,
            &plan(id, actor("b"), InvestigationMethod::TechnicalTest, 30),
        )
        .unwrap();
    }
    let first = f
        .work(
            &mut work,
            &cases,
            "b",
            "first",
            InvestigationCommand::Open {
                plan: pin("first", 1),
            },
            0,
        )
        .unwrap();
    assert_eq!(
        f.work(
            &mut work,
            &cases,
            "b",
            "second",
            InvestigationCommand::Open {
                plan: pin("second", 1)
            },
            0
        ),
        Err(Error::Limit)
    );
    let expected = f.registry.representative(&"b".into()).unwrap().version;
    f.registry
        .apply(
            &actor("b"),
            &f.auth,
            &f.now,
            "outside-task-work",
            Command::Spend {
                id: "b".into(),
                expected,
                amount: 45,
            },
        )
        .unwrap();
    let before = (work.clone(), f.registry.clone());
    assert_eq!(
        f.work(
            &mut work,
            &cases,
            "b",
            "overdraw",
            advance(first, InvestigationAction::Start),
            6
        ),
        Err(Error::Limit)
    );
    assert_eq!((work, f.registry), before);
}

#[test]
fn due_timers_queue_once_without_implicitly_executing_the_task() {
    let (mut f, mut cases, mut work) = setup_work();
    f.publish_governed(
        &mut cases,
        "a",
        "plan",
        &plan("plan", actor("b"), InvestigationMethod::PublicResearch, 8),
    )
    .unwrap();
    let opened = f
        .work(
            &mut work,
            &cases,
            "b",
            "open",
            InvestigationCommand::Open {
                plan: pin("plan", 1),
            },
            0,
        )
        .unwrap();
    let started = f
        .work(
            &mut work,
            &cases,
            "b",
            "start",
            advance(opened, InvestigationAction::Start),
            0,
        )
        .unwrap();
    let waiting = f
        .work(
            &mut work,
            &cases,
            "b",
            "wait",
            advance(
                started,
                InvestigationAction::Wait {
                    subscriptions: vec![],
                    wake_at: Some(time(14)),
                },
            ),
            0,
        )
        .unwrap();
    f.now = time(13);
    f.case_access("a", |a| work.notify_due(&a, &cases)).unwrap();
    assert!(f.progress(&work, &cases, &waiting).wakes.is_empty());
    f.now = time(14);
    f.case_access("a", |a| work.notify_due(&a, &cases)).unwrap();
    let once = work.clone();
    f.case_access("a", |a| work.notify_due(&a, &cases)).unwrap();
    assert_eq!(work, once);
    let progress = f.progress(&work, &cases, &waiting);
    assert_eq!(progress.task.state, InvestigationState::Waiting);
    assert_eq!(progress.spent, 0);
    assert_eq!(progress.wakes.len(), 1);
    f.now = time(13);
    assert_eq!(
        f.case_access("a", |a| work.notify_due(&a, &cases)),
        Err(Error::Clock)
    );
}

#[test]
fn revoked_investigation_scope_blocks_continuation_and_marks_progress_stale() {
    let (mut f, mut cases, mut work) = setup_work();
    f.publish_governed(
        &mut cases,
        "a",
        "plan",
        &plan("plan", actor("b"), InvestigationMethod::TechnicalTest, 8),
    )
    .unwrap();
    let opened = f
        .work(
            &mut work,
            &cases,
            "b",
            "open",
            InvestigationCommand::Open {
                plan: pin("plan", 1),
            },
            0,
        )
        .unwrap();
    f.revise("b", |m| {
        m.scope.operations.remove(&Operation::Investigate);
    });
    assert_eq!(
        f.progress(&work, &cases, &opened).task.state,
        InvestigationState::Stale
    );
    let before = (work.clone(), f.registry.clone());
    assert_eq!(
        f.work(
            &mut work,
            &cases,
            "b",
            "start",
            advance(opened, InvestigationAction::Start),
            1
        ),
        Err(Error::Denied)
    );
    assert_eq!((work, f.registry), before);
}

#[test]
fn wake_queue_limits_reject_the_whole_notification_without_partial_changes() {
    let (mut f, mut cases, _) = setup_work();
    let mut work = InvestigationBook::new(
        time(0),
        InvestigationLimits {
            tasks: 4,
            receipts: 16,
            events: 2,
            subscriptions: 4,
        },
    );
    f.publish_governed(
        &mut cases,
        "a",
        "plan",
        &plan("plan", actor("b"), InvestigationMethod::PublicResearch, 8),
    )
    .unwrap();
    let opened = f
        .work(
            &mut work,
            &cases,
            "b",
            "open",
            InvestigationCommand::Open {
                plan: pin("plan", 1),
            },
            0,
        )
        .unwrap();
    let started = f
        .work(
            &mut work,
            &cases,
            "b",
            "start",
            advance(opened, InvestigationAction::Start),
            0,
        )
        .unwrap();
    f.work(
        &mut work,
        &cases,
        "b",
        "wait",
        advance(
            started,
            InvestigationAction::Wait {
                subscriptions: vec![pin("answer", 1)],
                wake_at: None,
            },
        ),
        0,
    )
    .unwrap();
    f.publish_governed(&mut cases, "a", "answer-v2", &shared_evidence("answer", 2))
        .unwrap();
    f.notify_work(&mut work, &cases, pin("answer", 2)).unwrap();
    f.publish_governed(&mut cases, "a", "answer-v3", &shared_evidence("answer", 3))
        .unwrap();
    let before = work.clone();
    assert_eq!(
        f.notify_work(&mut work, &cases, pin("answer", 3)),
        Err(Error::Limit)
    );
    assert_eq!(work, before);
}

#[test]
fn shortening_the_case_deadline_requires_a_revised_investigation_plan() {
    let (mut f, mut cases, mut work) = setup_work();
    let mut task_plan = plan("plan", actor("b"), InvestigationMethod::TechnicalTest, 8);
    f.publish_governed(&mut cases, "a", "plan", &task_plan)
        .unwrap();
    let mut revised = definition();
    revised.header.pin.version = Version(2);
    revised.header.deadline = time(20);
    f.configure_case(&mut cases, "a", revised).unwrap();
    assert_eq!(
        f.work(
            &mut work,
            &cases,
            "b",
            "old-deadline",
            InvestigationCommand::Open {
                plan: pin("plan", 1)
            },
            0
        ),
        Err(Error::Stale)
    );
    if let CaseArtifact::Investigation(t) = &mut task_plan.artifact {
        t.pin.version = Version(2);
        t.deadline = time(20);
    }
    f.publish_governed(&mut cases, "a", "revised-plan", &task_plan)
        .unwrap();
    let opened = f
        .work(
            &mut work,
            &cases,
            "b",
            "open",
            InvestigationCommand::Open {
                plan: pin("plan", 2),
            },
            0,
        )
        .unwrap();
    f.now = time(20);
    assert_eq!(
        f.work(
            &mut work,
            &cases,
            "b",
            "expired",
            advance(opened, InvestigationAction::Start),
            0
        ),
        Err(Error::Stale)
    );
}

#[test]
fn cancellation_releases_pledged_budget_after_plan_erasure() {
    let (mut f, mut cases, mut work) = setup_work();
    for id in ["first", "next"] {
        f.publish_governed(
            &mut cases,
            "a",
            id,
            &plan(id, actor("b"), InvestigationMethod::TechnicalTest, 50),
        )
        .unwrap();
    }
    let opened = f
        .work(
            &mut work,
            &cases,
            "b",
            "open",
            InvestigationCommand::Open {
                plan: pin("first", 1),
            },
            0,
        )
        .unwrap();
    f.with(|_, i, g| i.erase_source(g, &human("a"), "forget", pin("first", 1)))
        .unwrap();
    let command = advance(opened.clone(), InvestigationAction::Cancel);
    assert_eq!(
        f.work(&mut work, &cases, "c", "wrong-owner", command.clone(), 0),
        Err(Error::Denied)
    );
    assert_eq!(
        f.work(
            &mut work,
            &cases,
            "b",
            "start",
            advance(opened, InvestigationAction::Start),
            0
        ),
        Err(Error::Denied)
    );
    let cancel = f.work(&mut work, &cases, "b", "cancel", command.clone(), 0);
    assert_eq!(cancel.as_ref().unwrap().version, Version(2));
    assert_eq!(f.work(&mut work, &cases, "b", "cancel", command, 0), cancel);
    f.work(
        &mut work,
        &cases,
        "b",
        "next",
        InvestigationCommand::Open {
            plan: pin("next", 1),
        },
        0,
    )
    .unwrap();
}

#[test]
fn timer_must_fire_before_the_exclusive_task_deadline() {
    let (mut f, mut cases, mut work) = setup_work();
    f.publish_governed(
        &mut cases,
        "a",
        "plan",
        &plan("plan", actor("b"), InvestigationMethod::TechnicalTest, 8),
    )
    .unwrap();
    let opened = f
        .work(
            &mut work,
            &cases,
            "b",
            "open",
            InvestigationCommand::Open {
                plan: pin("plan", 1),
            },
            0,
        )
        .unwrap();
    let started = f
        .work(
            &mut work,
            &cases,
            "b",
            "start",
            advance(opened, InvestigationAction::Start),
            0,
        )
        .unwrap();
    // No subscription can wake this task before the exclusive deadline.
    let result = f.work(
        &mut work,
        &cases,
        "b",
        "wait",
        advance(
            started,
            InvestigationAction::Wait {
                subscriptions: vec![],
                wake_at: Some(time(40)),
            },
        ),
        0,
    );
    assert_eq!(result, Err(Error::Invalid));
}

#[test]
fn investigation_spend_is_journaled_once() {
    let (mut f, mut cases, mut work) = setup_work();
    f.publish_governed(
        &mut cases,
        "a",
        "plan",
        &plan("plan", actor("b"), InvestigationMethod::TechnicalTest, 8),
    )
    .unwrap();
    let before = f.registry.clone();
    let host = InvestigationHost {
        caller: &actor("b"),
        human: None,
        authority: &f.auth,
        now: &f.now,
        information: &f.info,
        exchanges: &f.book,
        verification: None,
        cost: 2,
    };
    let request = InvestigationRequest {
        representative: "b".into(),
        key: "start".into(),
        command: InvestigationCommand::Open {
            plan: pin("plan", 1),
        },
    };
    let (task, event) = work
        .apply_with_event(&mut f.registry, &host, &cases, request.clone())
        .unwrap();
    assert_eq!(
        before.replay([(&event.unwrap(), &f.auth)]).unwrap(),
        f.registry
    );
    assert_eq!(
        work.apply_with_event(&mut f.registry, &host, &cases, request),
        Ok((task, None))
    );
}

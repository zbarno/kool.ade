from koolade_workflow import WorkflowBuilder

w = WorkflowBuilder(
    name="feature_implementation",
    schema_version=1,
    template="feature-implementation-v1",
)

workspace = w.activity(
    id="prepare_workspace",
    capability="workspace.prepare",
    inputs={"plan": w.input("approved_plan")},
)

task_graph = w.activity(
    id="decompose",
    capability="implementation.decompose",
    inputs={"plan": w.input("approved_plan")},
    depends_on=[workspace],
)

implementation = w.task_group(
    id="implement_children",
    task_source=task_graph.output("task_graph_ref"),
    agent_role="implementation",
    max_parallel=3,
    depends_on=[task_graph],
)

validation = w.repair_loop(
    id="validate_and_repair",
    validation_recipe="project_quality_gates",
    repair_role="implementation",
    subject=implementation.output("merged_work_ref"),
    max_attempts=3,
    depends_on=[implementation],
)

review = w.review_loop(
    id="independent_code_review",
    reviewer_role="code_reviewer",
    remediation_role="implementation",
    subject=validation.output("validated_work_ref"),
    max_attempts=3,
    depends_on=[validation],
)

qa = w.activity(
    id="runtime_qa",
    capability="qa.execute_required",
    inputs={"review": review.output("evidence_ref")},
    depends_on=[review],
)

reconciliation = w.activity(
    id="spec_reconciliation",
    capability="specification.reconcile",
    inputs={
        "plan": w.input("approved_plan"),
        "qa_evidence": qa.output("evidence_ref"),
    },
    depends_on=[qa],
)

publication = w.activity(
    id="prepare_and_publish_pr",
    capability="github.publish_pr_if_authorized",
    inputs={
        "review": review.output("evidence_ref"),
        "qa": qa.output("evidence_ref"),
        "reconciliation": reconciliation.output("result_ref"),
    },
    depends_on=[reconciliation],
)

w.complete(
    id="implementation_phase_complete",
    depends_on=[publication],
    outputs={"pr_ref": publication.output("pull_request_ref")},
)

workflow = w.build()

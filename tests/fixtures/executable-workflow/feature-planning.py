from koolade_workflow import WorkflowBuilder

w = WorkflowBuilder(
    name="feature_planning",
    schema_version=1,
    template="feature-planning-v1",
)

context = w.activity(
    id="discover_context",
    capability="repository.inspect",
    inputs={"intent": w.input("task_intent")},
)

spec = w.agent(
    id="generate_spec",
    role="manager",
    operation="specification.generate",
    inputs={
        "request": w.input("request"),
        "context": context.output("artifact_ref"),
    },
    depends_on=[context],
)

plan = w.agent(
    id="generate_plan",
    role="manager",
    operation="planning.generate",
    inputs={"specification": spec.output("artifact_ref")},
    depends_on=[spec],
)

review = w.review_loop(
    id="review_plan",
    reviewer_role="independent_plan_reviewer",
    remediation_role="manager",
    subject=plan.output("artifact_ref"),
    max_attempts=3,
    depends_on=[plan],
)

approval = w.approval(
    id="approve_plan",
    kind="implementation_plan",
    subject=review.output("approved_artifact_ref"),
    depends_on=[review],
)

w.complete(
    id="planning_complete",
    depends_on=[approval],
    outputs={
        "approved_plan": approval.output("approved_artifact_ref"),
        "approval_receipt": approval.output("receipt_ref"),
    },
)

workflow = w.build()

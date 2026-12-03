from koolade_workflow import WorkflowBuilder

w = WorkflowBuilder(name="planning", template="fixture-planning-v1", schema_version=1)
discovery = w.activity(
    id="discover",
    display_name="Discover project context",
    capability="fixture.discover",
)
approval = w.approval(
    id="approve",
    display_name="Review the discovery result",
    kind="fixture_review",
    subject=discovery.output("artifact_ref"),
    depends_on=[discovery],
)
w.complete(id="complete", depends_on=[approval])
workflow = w.build()

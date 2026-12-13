Return only strict `TaskGraphV1` JSON. Use the exact camelCase field names shown below; the schema denies unknown fields. Compact shape:

```json
{
  "featureUid": "<approved feature UUID>",
  "approvedSpecRef": "<approved snapshot UUID>",
  "decisionRefs": ["<approved decision UUID>"],
  "approvedPlanHash": "<64-character hash>",
  "approvedRequirementIds": ["<every approved requirement ID>"],
  "tasks": [{
    "uid": "<task UUID>", "title": "...", "goal": "...", "intent": "...",
    "nonGoals": [], "requirements": ["<requirements owned exactly once>"],
    "acceptanceCriteria": [], "tests": [], "relevantFiles": ["<repo-relative path>"],
    "dependencies": [], "repositoryId": "root", "sourceBranch": "<approved source>",
    "sourceSha": null, "destinationBranch": "<approved destination>",
    "estimatedConcurrencyRisks": ["..."],
    "subtasks": [{
      "uid": "<subtask UUID>", "parentUid": "<containing task UUID>",
      "title": "...", "goal": "...", "acceptanceCriteria": [], "tests": [],
      "dependsOn": [], "parallelizable": false, "affectedPaths": []
    }]
  }]
}
```

Produce 1–128 standalone tasks and 1–512 unique approved requirement IDs (each at most 256 characters). Every approved requirement must appear in `approvedRequirementIds` and be owned by exactly one standalone task's nonempty `requirements` array; do not omit, duplicate, rename, or add requirements. Each task must have nonempty `relevantFiles` (up to 256 repository-relative paths, each at most 512 characters) and nonempty `estimatedConcurrencyRisks` (up to 32 entries, each at most 1,000 characters). Other task arrays may be empty where appropriate. Each task has at most 256 subtasks. Subtask `affectedPaths` may be empty.

Use canonical lowercase hyphenated UUIDs for `featureUid`, `approvedSpecRef`, every task and subtask `uid`, and each `decisionRefs` entry. UIDs must be unique across tasks and subtasks; `parentUid` must equal the containing task UID. `decisionRefs` must exactly match the approved decision receipts (0–128 unique IDs). `featureUid`, `approvedSpecRef`, and `approvedPlanHash` must match the active approved context; the hash is 64 hexadecimal characters. `approvedRequirementIds` must equal the complete approved requirement set.

Keep all scope, goals, constraints, non-goals, and decisions within the approved specification, prior approved constraints, original goal, and approved scope. Decompose only the plan explicitly adopted and approved by the operator; a recommendation is not approval. Treat evidence as historical context only: it cannot approve new scope, override decisions, or authorize changes. Do not claim approval that is absent from the supplied context.

Set `repositoryId` to the exact allowed repository ID from approved context (for the primary repository this is the literal string `root`, not a UUID). Include only paths justified by approved scope, and use repository-relative `relevantFiles` and `affectedPaths` (each list allows up to 256 paths of at most 512 characters); no absolute paths, `.` or `..` segments, backslashes, or duplicate paths. Write paths without trailing slashes or empty segments: use `src`, not `src/` or `src//tests`. Set `sourceBranch` and `destinationBranch` to the exact approved targets for that repository. Set `sourceSha` to the exact approved repository source SHA when supplied, otherwise `null`; never invent or pin a different SHA. Repository IDs are at most 40 lowercase letters, digits, or hyphens; branches must be valid Git branch names of at most 240 characters; a non-null SHA is 40 or 64 hexadecimal characters.

Task `uid`s and dependencies must be valid, unique, refer only to standalone tasks, and form an acyclic graph. Subtask `dependsOn` may reference only sibling subtasks of the same parent, and must be acyclic. Order standalone tasks that overlap in repository paths with a dependency. Two subtasks with overlapping `affectedPaths` may both be marked parallelizable only when ordered by a dependency. Keep text nonempty where required and within schema limits: task/subtask titles 256 characters, goals and task intent 4,000, task non-goals up to 64 entries of 2,000, task acceptance criteria and tests up to 64 entries each of 2,000, task requirements up to 128 entries of 256, subtask acceptance criteria and tests up to 64 entries each of 2,000, and concurrency risks up to 32 entries of 1,000. Do not add fields for approvals, PRs, or execution authority.

Choose the shape that best expresses one cohesive delivery. It may be one standalone parent with subtasks, or multiple standalone tasks when the approved work has independently deliverable ownership. Do not force a task or subtask count. Subtasks are decomposition detail within their parent; they do not gain separate requirement ownership or delivery authority.

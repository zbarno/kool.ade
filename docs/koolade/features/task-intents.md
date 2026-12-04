# Task intents

A TaskIntent is a durable, private request to plan or perform work. Its task
tree, conversation, decisions, approvals, worker activity, and QA evidence are
stored in the local application data root, outside code repositories and task
clones.

Task records do not synchronize between installations. Workers may use
isolated task clones, but task clones contain only the code needed to perform
their work. Human approval and independent QA remain required by the applicable
workflow gates.

## Review a Feature workflow pull request

In the executable Feature workflow, aggregate QA can finish while a generated task still has QA or specification review in progress. Task Details shows how many tasks are pending. Once they finish, Man.ager reconciles the feature specification and prepares a pull request preview.

Open the publication node in Task Details. Review the repository, source and destination branches, commit revisions, changed files, title and proposed public body. Choose **Authorize this pull request** to publish that proposal. An open PR appears with its URL after Man.ager verifies the hosted result. Merging is a separate action.

If GitHub loses the creation response, Man.ager checks the original branch for the PR. Task Details reports an unknown outcome while GitHub cannot confirm it. You can inspect the destination repository for that branch and PR while recovery is pending.

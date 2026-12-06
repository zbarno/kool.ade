# Task intents

A TaskIntent is a durable, private request to plan or perform work. Its task
tree, conversation, decisions, approvals, worker activity, and QA evidence are
stored in the local application data root, outside code repositories and task
clones.

Task records do not synchronize between installations. Workers may use
isolated task clones, but task clones contain only the code needed to perform
their work. Human approval and independent QA remain required by the applicable
workflow gates.

## Plan a Feature or Bug from a GitHub issue

1. Open **New Task** and choose **Feature** or **Bug**.
2. Select the primary code repository and review its source branch,
   destination branch, and publication mode.
3. Expand **GitHub issue (optional)**, enter the issue number or GitHub URL,
   and select **Fetch issue**. The issue must belong to the selected primary
   repository. Kool.ad/e reads it through the signed-in GitHub CLI.
4. Review the fetched title and body, enter what you want to accomplish in
   **Goal and details**, and select **Create Task**.

The task keeps a private copy of the issue and its recorded revision.
Man.ager uses the issue as evidence within the scope of your goal and
approved repository assignment. The task proceeds through its applicable
planning, implementation, and publication approvals.

## Review a Feature workflow pull request

In the executable Feature workflow, aggregate QA can finish while a generated task still has QA or specification review in progress. Task Details shows how many tasks are pending. Once they finish, Man.ager reconciles the feature specification and prepares a pull request preview.

Open the publication node in Task Details. Review the repository, source and destination branches, commit revisions, changed files, title and proposed public body. Choose **Authorize this pull request** to publish that proposal. An open PR appears with its URL after Man.ager verifies the hosted result. Merging is a separate action.

If GitHub loses the creation response, Man.ager checks the original branch for the PR. Task Details reports an unknown outcome while GitHub cannot confirm it. You can inspect the destination repository for that branch and PR while recovery is pending.

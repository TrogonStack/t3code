# Subagents and delegation

For parallel edits, ask the agent to delegate each task in a separate Git worktree. **Uncommitted edits stay behind.** Without isolation, agents can edit the same files.

- **Same machine**. The worktree starts at the parent thread's commit. Commit any required edits first.
- **[Linked machine](./remote-access.md#link-another-environment)**. The worktree uses the target project's remote default branch when available. If it needs changes from your feature branch, give the agent a patch or a commit it can fetch.

Use `@` to suggest another model. A delegated agent can't exceed the parent's [permissions](./permission-modes.md).

Expand the work duration or tap the mobile agent count. Open a delegated thread to send instructions or approve work. Provider-native agents are read-only here. Message their parent instead.

## Quiet subagents

When a subagent of either type shows no activity for a while, T3 Code tells the parent agent so it can look into it. The message goes into the parent's current turn when that won't interrupt work of its own, and otherwise waits for the turn to end. A provider-native subagent can't receive messages, so it isn't told about subagents it started itself. If the parent doesn't react either, its thread shows **Needs you** and alerts you like any other request for input, on every device where you have notifications on. T3 Code never stops a quiet subagent for you.

Change the wait, or turn this off, with **Quiet task alert** in **Settings → Threads** on web, desktop or mobile.

## Stop and finish

Stopping the parent also stops delegated work. Finish or cancel it before archiving. Ask the parent to [watch PRs](./source-control.md#linked-pull-requests-and-watching).

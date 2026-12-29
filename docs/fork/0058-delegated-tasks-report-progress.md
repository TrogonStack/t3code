# 0058: Delegated tasks report progress and wake their parent when quiet

- PR: [TrogonStack/t3code#318](https://github.com/TrogonStack/t3code/pull/318)
- Status: active

## What you can do now

- See what a delegated task is doing and when it last made progress, on web and mobile, so a slow
  task and a hung one no longer look the same.
- Let a parent agent hear about a task that has gone quiet, once and with backoff, without
  polling. Nothing is cancelled automatically.
- The same goes for a provider's own subagents, except ones started by another provider subagent.
- Reach a parent that is blocked on its own subagents, whose turn may never end. Where a message can
  interrupt tools (Cursor, GitHub Copilot), the alert joins the turn only after the parent has been
  quiet for the same time with no tool or request open. Otherwise it is queued.
- Get told yourself when the parent does nothing about a quiet subagent, through the same alerts,
  badges, and push as any other request for input.
- Set how long a task may stay quiet in server settings, or turn the alert off.

## Why

A parent only learned when a delegated task finished, so it could wait on a stuck child forever.
Upstream has no progress signal for delegated tasks.

## Upstream considerations

Possible to propose upstream, but it spans the server runtime, provider adapters, and every
client. Syncs that rework the orchestration runtime layer or delegated task projections carry the
most conflict risk.

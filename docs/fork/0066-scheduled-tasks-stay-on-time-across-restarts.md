# 0066: Scheduled tasks stay on time across restarts

- PR: [#334](https://github.com/TrogonStack/t3code/pull/334)
- Status: active

## What you can do now

- Let Trogon keep one-time, interval and fixed-time scheduled tasks, so a slot that
  falls due while the server is stopped still runs once after a restart within ten minutes.
- Restart a server in the middle of a scheduled run without the run launching twice.
- See an error, never an old or empty list, while the task service cannot be reached.
- Keep the default local tasks and timers; the task service is opt-in per server, and
  webhooks stay local either way.

## Why

Local timers cannot record a slot that passes while the server is down, so a stopped or
restarting server silently skipped work. Each slot is a durable delivery, and the task
service accepts a run for it once. Keeping definitions and runs in one place avoids
reconciling a local copy with the service after an outage.

## Upstream considerations

Fork only: it depends on the Trogon task service. The upstream scheduled task service is
kept as it is and serves webhook tasks; `apps/server/src/scheduledTasks/trogon/` wraps it
for timed tasks and shares its launch, gate-script and queue checks through
`ScheduledTaskLaunch`. Check each upstream change to how a timed run launches or is judged
against the wrapper, which does not inherit it.

# 0039: Command latency and event throughput are recorded again

- PR: [TrogonStack/t3code#76](https://github.com/TrogonStack/t3code/pull/76)
- Status: active

## What you can do now

- Chart how long each orchestration command takes to commit, and how many orchestration events
  and provider runtime events a T3 Code server processes. Upstream records turns, sessions, and
  command counts again on its own; these three are the ones it still leaves out.

## Why

Replacing the old orchestration stack removed every provider and orchestration metric along
with it. Upstream has since restored most of them, but dashboards that track command latency and
event throughput still go empty without these.

## Upstream considerations

A good candidate to propose, since it restores numbers upstream used to export. The rebase
burden sits in the orchestrator's dispatch path: every new place upstream dispatches a command
needs the dispatch start time passed along, so a sync that adds dispatch sites has to carry it.

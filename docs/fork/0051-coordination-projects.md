# 0051: Coordinate work across workspace projects

- PR: [TrogonStack/t3code#289](https://github.com/TrogonStack/t3code/pull/289)
- Status: active

## What you can do now

- Create a named coordination project that spans several workspace projects in one environment,
  with a coordinator thread to assign tasks, follow up, and review results.
- Run each task as an ordinary thread in its own workspace, able to delegate to its own subagents.
- Open a worker thread beside the coordinator, and pin or snooze the whole effort at once in
  either sidebar layout.
- Follow coordination conversations from mobile at the checkout level.

## Why

A release often spans several repositories and still needs one place where the work is planned
and reviewed. Without it, the threads for one effort scatter across unrelated projects.

## Upstream considerations

Not submitted. It touches the sidebar, thread list, and thread launch paths, which upstream
changes often, so every sync re-applies it on top of upstream's thread list partitioning and
visibility filters.

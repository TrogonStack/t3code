# 0053: Repositories in git-ignored folders stay out of a thread's workspace

- PR: [TrogonStack/t3code#250](https://github.com/TrogonStack/t3code/pull/250)
- Status: active

## What you can do now

- Keep scratch clones and throwaway checkouts in an ignored folder such as `tmp/` inside a project
  without every new thread fetching them and creating worktrees for them.

## Why

Discovery treated every repository under the project as part of it, so a launch paid the fetch
and checkout cost for clones nobody meant to include. Upstream now leaves out a discovered
repository whose worktree fails, which stops the failure but not the cost.

## Upstream considerations

A reasonable candidate to propose upstream. Upstream's tests place a discovered repository under
an ignored folder, so a sync touching project folder discovery has to move such fixtures outside
ignored folders rather than drop this behavior.

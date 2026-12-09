# 0047: Managed workspaces run in TrogonAI sandboxes

- PR: [TrogonStack/t3code#273](https://github.com/TrogonStack/t3code/pull/273)
- Status: active

## What you can do now

- Run a thread in a TrogonAI sandbox that owns its workspace. Git, files, terminals, and
  checkpoints follow that workspace, on every client and across server restarts.
- Use remote Git from inside the sandbox without handing the guest your host credentials.

## Why

Teams that opt in to managed workspaces need each thread isolated in a sandbox, and a thread
whose state pointed at the host checkout instead of the workspace it owns would show and change
the wrong files.

## Upstream considerations

Not a candidate while it depends on TrogonAI's workspace and lease interfaces. The schema lives on
the fork's own migration ledger, never in upstream's, so upstream migration ids cannot collide with
it (the 2026-12-03 sync moved it there after upstream claimed the id it first used). The rebase
burden sits in file metadata and file saves, which are scoped per thread here and which upstream
edits often.

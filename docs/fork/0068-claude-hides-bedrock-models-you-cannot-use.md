# 0068: Claude hides Bedrock models you cannot use

- PR: [TrogonStack/t3code#427](https://github.com/TrogonStack/t3code/pull/427)
- Status: active

## What you can do now

- Pick only the Claude models your Bedrock gateway lets you read, on every client and when an agent
  delegates work. A model that would be refused is left out of the list.
- Get the same list when your organization sets Bedrock up through Claude Code's managed settings.
- Keep custom models you added by hand, whatever the gateway reports.

## Why

A gateway can list a model as active while denying access to it. The model then looked available and
failed only once a turn started.

## Upstream considerations

A reasonable candidate to submit. The rebase burden is how Claude's settings and login are read,
which upstream changes often. A sync touching it has to keep a credential from ever going to a
different endpoint than the one it was configured for.

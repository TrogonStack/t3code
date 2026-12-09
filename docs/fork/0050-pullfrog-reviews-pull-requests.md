# 0050: Pullfrog reviews pull requests

- PR: [TrogonStack/t3code#276](https://github.com/TrogonStack/t3code/pull/276)
- Status: active

## What you can do now

- Get an automated Pullfrog review on pull requests from branches in this repository, self-hosted,
  without Pullfrog's hosted service or GitHub App.

## Why

The fork wants the same review it runs on its other repositories, kept on infrastructure it
controls.

## Upstream considerations

Fork local. The workflows and their scripts exist only here, so they do not conflict on a sync,
but every action they use must stay pinned to a commit SHA.

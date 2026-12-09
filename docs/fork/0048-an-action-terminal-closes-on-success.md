# 0048: An action's terminal closes when its command succeeds

- PR: [TrogonStack/t3code#286](https://github.com/TrogonStack/t3code/pull/286)
- Status: active

## What you can do now

- Turn on **Close the terminal when the command succeeds** for an action (`closeOnSuccess` in
  `t3.json`), so one-shot actions such as a login or a build close their terminal when they finish.
- Keep the terminal open when the command fails, so the error stays readable.

## Why

One-shot actions left a terminal behind after every run, and each one had to be closed by hand.

## Upstream considerations

A reasonable candidate to submit. It adds one optional field to the project config and changes
nothing for actions that leave it off. The rebase burden sits in the action editor, the terminal
launch path, and the `t3.json` schema, which upstream edits now and then.

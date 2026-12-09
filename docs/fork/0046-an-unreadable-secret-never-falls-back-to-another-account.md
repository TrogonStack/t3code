# 0046: An unreadable secret never falls back to another account

- PR: [TrogonStack/t3code#242](https://github.com/TrogonStack/t3code/pull/242)
- Status: active

## What you can do now

- Trust usage totals for a provider instance whose home directory comes from a secret. If that
  secret cannot be read, the instance is left out with a warning naming the variable, instead of
  counting the default account's history as its own.
- Trust the session scanner the same way: an instance whose home secret is unreadable is skipped,
  not scanned in the default home.
- Remove an install safely. When a secret-backed `PATH` cannot be read, removal fails instead of
  risking a binary another instance still runs.

## Why

Usage, the session scanner, and install removal dropped a secret-backed variable whose read failed
and carried on against the host default. With several accounts side by side, that quietly reports
one account's work as another's.

## Upstream considerations

A reasonable candidate to submit as a bug fix. The rebase burden sits in how usage, the scanner,
and removal build each instance's environment, which upstream reworks often (the 2026-11-29 sync
added usage access consent around the same loop), so a sync touching any of them has to keep
resolving secrets first and skipping on failure.

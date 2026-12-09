# 0052: A hung DNS lookup cannot stall outbound calls

- PR: [TrogonStack/t3code#241](https://github.com/TrogonStack/t3code/pull/241)
- Status: active

## What you can do now

- Keep using providers, GitHub, and other outbound services on macOS after the system resolver
  stops answering the server for a few names. Lookups that hang give up after a short wait and are
  answered through a second resolver, instead of every later request timing out.

## Why

The system name lookup has no timeout and shares a small pool of worker threads. On macOS a few
lookups that never return fill that pool, and from then on every outbound request in the server
fails with a connect timeout until it restarts.

## Upstream considerations

Upstream fixed the same stall for peer name lookups only (a worker-based resolver for peer links,
2026-12-08 sync); this entry covers every other outbound request. A reasonable candidate to submit
as a bug fix. The rebase burden sits in the HTTP/1.1 dispatcher setup, which upstream reshaped in
the 2026-12-08 sync; requests sent through an environment proxy no longer get the bounded lookup
for the proxy connection itself.

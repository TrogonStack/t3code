# Providers

## Choose the integration shape

Generic [ACP](../user/providers-acp.md) follows the spec. No per-agent branches, private APIs or
vendor credential and history readers. Report violations upstream with a minimal transcript and
spec section. Fix misleading T3 permission claims here.

A dedicated driver needs explicit maintainer approval. Precedent grants no exception.
Reserve [ACP flavors](../../packages/provider-acp) for first-party extensions and native
[adapters](../../packages/provider-core/src/server/ProviderAdapter.ts) for non-ACP protocols.
Use `ProviderHost` instead of importing the server. Keep client exports browser and mobile safe.

## Secret references and credential liveness (fork)

- **Drivers never see a reference.** A provider environment variable is a literal `value` or a
  `secret` naming a `secretProviders` entry. The registry resolves references through
  [`SecretResolver`](../../packages/secret-provider-core/src/server/SecretResolver.ts) before
  `driver.create`; paths that build an environment without it (terminals, usage, installation,
  session scanning) use `literalProviderInstanceEnvironment`, which drops references.
- **Reads are cached until a refresh,** failures included, so a locked vault prompts once per
  refresh rather than once per thread start. A failed read unsets the variable instead of setting it
  empty: an empty `ANTHROPIC_API_KEY` looks like a configured but broken credential, and leaving the
  name alone would keep the server's inherited value. Settings from earlier fork builds are rewritten
  on load in [`legacySecretSettings.ts`](../../apps/server/src/secrets/legacySecretSettings.ts).
- **A revoked Claude setup token reads as revoked.** The probe only reports which credential the CLI
  found, so [`ClaudeCredential.ts`](../../apps/server/src/provider/Drivers/ClaudeCredential.ts)
  adds one authenticated `GET /v1/models`. It only sends values shaped like `sk-ant-` key material,
  only treats an explicit `401` as revoked (everything else is `unknown`, so an outage or proxy never
  signs a working install out), only ever downgrades an authenticated result, and only runs when the
  CLI took its token from the environment. Bearer auth with an OAuth token is verified working, not
  a public contract.

## Review boundaries

- Isolate caches, sessions and credentials by instance. Strip unconfigured ambient credentials.
  Scope native IDs to session and thread. Route late updates by subagent. Never settle its parent.
- Pass the thread's authenticated T3 MCP server to the provider. Keep turns running if it's unreachable.
- [Shared processes](../../packages/provider-acp/src/server/SharedAcpProcess.ts) must isolate cwd,
  MCP credentials, cancellation and cleanup. Never put thread credentials in shared env.
  Give `agy` a private process for MCP commands because it keeps them alive past session close.
- Expose only permission modes the provider enforces natively. Never emulate a mode by
  auto-answering approvals. Fall back to Supervised if a saved mode disappears.
  Preserve native option IDs and always allow users to decline.
- Advertise only supported capabilities. Plan mode requires plan cards.
  Wait for advertised options. `Default` clears model selection.
- Keep probes passive. Never start MCP, hooks or login in background checks. Update only proven
  installer-owned binaries. Keep uploads outside the workspace.
- Gate Stop on the provider's turn-start signal. Settle pending tools, subagents and requests
  on every exit. Check pending work and listening servers before recycling a process.
- Report quota and rate limits as `usage_limit` with the reset time when known.
- Bump `updatedAt` on every [manifest](../../apps/server/src/provider/model-manifest.json) edit.
  Replay real recordings through orchestration. Register every adapter in `adapterContract`.

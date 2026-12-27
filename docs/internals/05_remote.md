# Remote architecture

Each connection joins a client to one environment over HTTP and WebSocket. Direct access, Tailscale,
SSH, and T3 Connect change how the client reaches the server; they do not introduce a different
execution model.

## Identity is independent of the route

- An environment keeps its ID across restarts and endpoint changes. Repository identity can
  correlate clones across environments (preferring `upstream` for PR features, grouping forks by
  `origin`), but work never silently crosses environments.
- [Environment ID initialization](../../apps/server/src/environment/ServerEnvironment.ts) publishes
  atomically and retains repair state so concurrent initializers choose the same winner; do not
  sweep that recovery state as temp cleanup.
- **Routes are untrusted hints.** Only the connecting client can prove reachability. Never fall back
  to loopback when a shareable endpoint is unavailable (loopback names the client's own machine).
  Verify a direct or learned route answers as the expected environment before sending credentials,
  and never let a token paired over HTTPS downgrade to plain HTTP.
- Pull request routing trust covers the saved route set: adding or changing a route revokes trust;
  reordering does not.

## Peer links

A [peer link](../../apps/server/src/peer/PeerLinks.ts) lets one environment's agents work in another
by signing in to the target's `/mcp` as an ordinary OAuth client (`t3code-peer-link`). The receiving
side lists and revokes it in Sharing & access like any other session, and owns its expiry/renewal.

- **Mode ceilings always narrow.** Forwarded calls carry the calling agent's modes in
  `T3-Mode-Limit`, which the receiving `/mcp` can only intersect downward with the link's approved
  access.
- **Non-full-access links are fenced by `linkOrigin`.** Threads launched by a peer link (and their
  derived forks, subagents, and spawned threads) carry an immutable `linkOrigin` stamp enforced in
  shared access rules ([`mcp/linkOrigin.ts`](../../apps/server/src/mcp/linkOrigin.ts)). Below full
  access, linked work can mutate only threads with the same origin, cannot touch projects, settings,
  scheduled tasks, or further links, and skips project setup scripts and worktree layout commands
  (in a project that declares a layout, a worktree launch or handoff for such a thread fails;
  restoring a missing folder brings back plain checkouts). Full-access links are not fenced because
  their agents already run as the receiving OS user. Being unfenced only answers who asked: a
  layout command still runs only with a person's approval of its text, and for an agent only from
  a thread in Full access, both checked in
  [`TaskFolders`](../../apps/server/src/workspace/TaskFolders.ts) at every run.
- **Namespace idempotency keys.** All callers on the linking side share one session on the receiving
  side, so idempotency keys must be hashed with the caller's namespace before forwarding.
- **Clients read linked threads as standard thread streams.**
  [`PeerThreadRelay`](../../apps/server/src/peer/PeerThreadRelay.ts) proxies the same stream format
  read-only so there is no second transcript schema to maintain.

## Hosted web is a client

The hosted web app stores its connection catalog in the browser and connects directly to each
environment without proxying traffic. A [hosted pairing URL](../../apps/web/src/hostedPairing.ts)
puts the backend target in the query and the pairing secret in the URL fragment so the secret never
reaches the hosted origin, then strips it from history.

## Desktop previews tunnel loopback

A desktop webview for a remote environment keeps `localhost` URLs and tunnels loopback connections
through `/api/preview/tunnel` on the environment's own origin:

- **Fixed SOCKS5 proxy, not PAC.** Chromium ignores PAC scripts for loopback hosts. Use a fixed
  proxy that routes only loopback through the tunnel (excluding link-local addresses) and never
  falls back directly—a failed or disabled tunnel must error rather than silently load the
  reviewer's own localhost.
- **Media tickets and local-owner check.** Desktop main holds no environment credentials, so the
  renderer supplies a media ticket per connection (also tracking route switches). Because Chromium
  cannot authenticate to SOCKS5 and a forwarded port is a plain local port, on Linux and macOS both
  listeners serve only connections the system attributes to the current OS user (`/proc/net/tcp`
  on Linux, `lsof` on macOS), and a connection whose owner cannot be read is refused. On Windows
  the listeners do not check the owner.

## NATS carries HTTP and WebSocket whole

A NATS route tunnels the environment's ordinary HTTP and WebSocket traffic instead of defining a
second protocol, so pairing, scopes, DPoP and every RPC work unchanged.
[`natsTunnel.ts`](../../packages/shared/src/natsTunnel.ts) holds the framing.

- **Core NATS drops messages silently.** Frames are numbered and flow-controlled, and a gap ends the
  tunnel so the connection supervisor opens another. NATS reopens a dropped broker connection by
  itself, and a tunnel that lost nothing goes on. JetStream would add storage of private traffic for
  streams that are useless after a disconnect.
- **The address is a name, not a host.** Requests are written to `https://<hash>.nats.invalid`.
  [`transport.ts`](../../packages/shared/src/transport.ts) picks the protocol from the address, so
  code that loads from an environment calls `t3Fetch`, `t3WebSocket` or `t3Upload`, never the global
  ones. The name can never resolve, so code that forgets fails instead of leaking a token. Anything
  the platform loads by URL itself needs a local copy of the bytes first.
- **The bridge must not look local.** It reaches the server over loopback, so it
  passes on only the client headers it knows and marks each request as forwarded. A header that
  clients start to send has to be added there.
- **The pairing code carries the broker sign-in.** A device needs the broker before it can pair. The
  code stays in the URL fragment, and it never falls back to the host's own sign-in, which can answer
  for the environment.
- **Encryption is a setting, off by default like on every other route.** Without it the broker and the
  other devices are trusted: devices usually share one NATS user, which may read every `down` subject
  and write to every `up` one, so scopes and revocation do not separate them.
- **With it, neither is trusted.** Each tunnel starts with the
  [Noise](https://noiseprotocol.org/noise.html) handshake NK
  ([`natsNoise.ts`](../../packages/shared/src/natsNoise.ts)): the pairing link carries the host's
  public key, both sides add a key used once, and all that follows is sealed except for the number of
  each frame. Three choices keep that meaningful:
  - The request goes in the first sealed frame, not in the handshake, whose first message can be
    replayed and has no forward secrecy. A host therefore offers a tunnel before it knows what for.
  - A frame that does not open is dropped, not treated as an error, or anyone on the broker could end
    any tunnel. A real frame that went missing still shows as a gap in the numbers.
  - The handshake proves the host, not the device. Who the device is stays the business of the token
    inside, as on every other route, so scopes and revocation work unchanged.
- **The pairing link decides, never the connection.** Anything the two sides could agree on in the open,
  someone on the broker could ask for. So going without encryption takes a host that allows it and a
  link that says it, and the handshake, which always runs, covers what the device asked for. A host
  with the setting off still takes devices that were paired with encryption.
- **What the broker can do in both cases.** It sees subjects, sizes, times and frame numbers, can drop
  traffic, and can refuse a tunnel with a message of its own. Anyone it lets in can fill the host's
  places for tunnels.

## Access and process ownership are separate

- Tailscale supplies an endpoint for normal pairing; auth remains the environment's responsibility.
- [SSH cleanup](../../packages/ssh/src/tunnel.ts) stops a remote server only if the launcher started
  it; a server discovered already running must survive client disconnect.
- Remote servers outlive client releases. Clients negotiate features via advertised capabilities
  rather than assuming version parity. Process replacement uses the
  [update protocol](./07_server-updates.md).

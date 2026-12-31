# Remote environments

Verify environment identity before sending credentials. Routes and repository matches are hints.
Never downgrade HTTPS or fall back to loopback. Changing the route set revokes PR routing trust.
Reordering preserves it. Keep [identity repair state](../../apps/server/src/environment/ServerEnvironment.ts)
across competing initializers.

## Peer links

- [Peer calls](../../apps/server/src/peer/PeerLinks.ts) intersect `T3-Mode-Limit` with the target's grant.
  Namespace retry keys by caller because callers share one target session.
- Below Full access, preserve [linkOrigin](../../apps/server/src/mcp/linkOrigin.ts) through forks,
  children and spawns. Only same-origin threads may be changed. No project, settings, schedule
  or link changes. Skip setup and layout commands. Refuse launches requiring a layout.
  Even Full access needs [layout approval](04_environment-auth.md#non-standard-principals).
- Keep thread relay read-only. Only Full access can mint client pairing on the target.
  Enforce it there. Keep pairing human-triggered and check every delegated scope for new links.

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

## Route traps

- Hosted pairing keeps the secret in the fragment and strips it from history.
- Chromium ignores PAC for loopback. Remote previews need fixed SOCKS5, renderer-issued media
  tickets per connection and no direct fallback. Tunnel loopback only, never link-local.
  Both listeners must verify the local OS user on Linux and macOS. Windows lacks that check.
- [SSH cleanup](../../packages/ssh/src/tunnel.ts) stops only servers it launched.
  Negotiate capabilities across versions. See [updates](07_server-updates.md).

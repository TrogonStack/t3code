# 0067: Connect to an environment over NATS

- PR: [#396](https://github.com/TrogonStack/t3code/pull/396)
- Status: active

## What you can do now

- Reach a host through your own NATS broker from web, desktop and mobile. The host only connects
  out, so it needs no open port, tailnet or T3 Connect account.
- Set it up in Settings or with environment variables, using whatever sign-in the broker has.
- Pair a device with one link, from Settings or `t3 pair --nats`.
- Share a broker without trusting it: traffic is encrypted between the device and the host, and the
  pairing link says which host to believe. A setting turns this off for a broker you trust.

## Why

T3 Connect depends on a hosted service and its limits, and Tailscale needs every device on one
tailnet. People who already run NATS have a broker every machine can reach, with its own accounts and
permissions.

## Upstream considerations

Fork only: upstream has T3 Connect for this. A NATS route tunnels ordinary HTTP and WebSocket traffic,
so upstream protocol changes need no port. A sync does have to check two things: new code that opens
an environment URL or socket with the global `fetch` or `WebSocket` instead of `t3Fetch` and
`t3WebSocket`, which a NATS route cannot serve, and new request headers that clients send, which the bridge drops until its list names them.

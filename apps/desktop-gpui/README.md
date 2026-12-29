# T3 Code desktop (GPUI)

This native desktop client uses Rust and [GPUI](https://github.com/zed-industries/gpui). It can manage a local T3 server or attach to a running one. The native UI communicates with the server over the RPC WebSocket.

On the primary environment you can start and continue conversations, attach files, run project actions and inspect changes. Some workflows still require Electron. For example, the main composer cannot send to a linked conversation, and the native transcript omits pending agent approvals and questions.

## Browser profiles

Copying a profile name creates an empty profile. See [browser profile support](./browser-profiles.md) for what each preview saves, where GPUI differs from Electron, and how to verify the remaining gaps.

## Run

From the repo root:

```sh
vp run dev:desktop-gpui
```

This works like `vp run dev:desktop`: one command. The dev runner derives the server port and the per-worktree `.t3` home (never `~/.t3`), then runs `cargo run` here. No Vite or web server starts. Pass `--home-dir` to use another T3 home.

The dev runner supplies the following launch settings. A standalone app bundle also needs the port, home and command to start a local server. Bundling the CLI alone leaves the app disconnected on a fresh launch. To use an existing server instead, set `T3CODE_GPUI_SERVER_URL`.

| Variable                     | Meaning                                                             |
| ---------------------------- | ------------------------------------------------------------------- |
| `T3CODE_GPUI_SERVER_PORT`    | Loopback port for the server.                                       |
| `T3CODE_GPUI_HOME`           | T3 home passed to the server.                                       |
| `T3CODE_GPUI_SERVER_COMMAND` | Program that starts the server (`node` in dev, `t3` once packaged). |
| `T3CODE_GPUI_SERVER_ENTRY`   | Optional first argument, the server entry script in dev.            |

When attaching to a running server, such as one started by `vp run dev:desktop`, that server keeps sole ownership of its database.

| Variable                    | Meaning                                                                             |
| --------------------------- | ----------------------------------------------------------------------------------- |
| `T3CODE_GPUI_SERVER_URL`    | HTTP origin of the running server. Takes precedence.                                |
| `T3CODE_GPUI_PAIRING_TOKEN` | Single-use pairing token or link from `t3 pair` when no saved session is available. |

Mint a token with `node apps/server/src/bin.ts pair --base-dir <its T3 home>` and launch with both variables. macOS release builds store saved sessions in the Keychain. Debug builds use an owner-only plaintext file, so use a disposable development environment. Memory-only mode discards sessions on exit. See [session storage](./src/secret_store.rs) for platform support.

With a saved session, later launches need only `T3CODE_GPUI_SERVER_URL`. When the server rejects the saved session, the app deletes it and shows how to pair again. To forget a pairing yourself, launch once with `--unpair` against that server.

When attached, the project picker also shows an environment badge ("Also on <environment>") for projects that exist on the other environments this app is paired with. Pairing with several servers over time (one launch each) is what fills that list.

Other scripts:

```sh
vp run --filter @t3tools/desktop-gpui build  # cargo build --release
vp run --filter @t3tools/desktop-gpui test   # cargo test
```

## Bundle the macOS CLI

Set `T3CODE_GPUI_CLI_RUNTIME_DIR` to the extracted macOS archive produced by
[`scripts/build-cli-archive.ts`](../../scripts/build-cli-archive.ts), then run
`vp run --filter @t3tools/desktop-gpui bundle`. Pass the directory containing
`t3`, `client/`, `resource-monitor/`, and `node_modules/` for the build's architecture.
The packager checks `t3 --version` and copies the runtime into the app. Set
`T3CODE_GPUI_CLI_VERSION` to require an exact version, and `T3CODE_GPUI_UPDATE_CONFIG` to
embed the signed-feed public configuration. The standard fork release task sets both.

In that bundle, Settings → About can install or remove `~/.local/bin/t3` and
append its directory to PATH for zsh and fish. After moving the app, remove the
old command link before installing it again. Existing links from other app
locations are preserved. Bundles built without the archive omit the CLI row.

## How it connects

1. Spawns `<command> [entry] --bootstrap-fd 3` and writes one JSON bootstrap line (`packages/contracts/src/desktopBootstrap.ts`) to a pipe dup'd onto fd 3, as Electron does. The secret is random per launch.
2. Polls `GET /.well-known/t3/environment` until the server is ready.
3. Exchanges the HMAC bootstrap token for a bearer session, mints a WebSocket ticket, and opens `/ws`.
4. Subscribes to `orchestration.subscribeShell`, acks each stream chunk, and reduces snapshot and delta items into project and thread counts (`src/rpc.rs`, `src/shell.rs`).
5. Subscribes to `orchestration.subscribeThread` for the selected thread and reduces its snapshot and `turn-item.updated` events into transcript rows (`src/thread.rs`). Switching threads interrupts the previous stream; a reconnect resubscribes from a fresh snapshot.
6. Sends an RPC `Ping` every 5 seconds and reconnects with backoff after 15 seconds of silence or when the stream ends.

On quit the app sends SIGTERM to the server it spawned and SIGKILL after 5 seconds. If the app is killed, the server notices its parent changed within about 2 seconds and shuts itself down.

## Wire types

`packages/contracts/schema/rpc.schema.json` is generated from the Effect schemas (`vp run --filter @t3tools/contracts generate`, or `generate --check` to verify). It holds the encoded side of every `WsRpcGroup` method as shared `$defs` plus a `methods` index (payload, success, error refs, stream flag).

`src/wire/generated.rs` is generated from the methods this client calls (`METHODS` in `tests/wire_types.rs`) with [typify](https://github.com/oxidecomputer/typify) and committed, so normal builds need no codegen and diffs stay reviewable. To add a method, add its tag to `METHODS`, then regenerate:

```sh
T3_UPDATE_GENERATED=1 cargo test --test wire_types
```

Without the variable the same test fails when the committed file is stale. Drift in the schema itself is caught by `generate --check` in CI and `vp run check:changed`.

Known gaps: typify cannot represent the success union of `orchestration.subscribeThread`, so the `UNTYPED_SUCCESS` list keeps it as one `serde_json::Value` and `src/thread.rs` reads its items from JSON. typify cannot flatten the `projectIcon` union (an `anyOf` with a `{kind: string}` catch-all), so `ProjectsEntry.projectIcon` is kept opaque (`serde_json::Value`) through the `OPAQUE` list. Its flatten output for the `PendingBackgroundTasks` kind union keeps `kind` only for the first member, so `UNTYPED_DEFINITIONS` keeps that array opaque and `thread_notifications.rs` reads the task kind directly. Unions without a discriminator generate as `#[serde(untagged)]` enums.

`server.getConfig` is not generated: typify cannot represent its schema. `src/providers.rs` decodes the small subset the composer's model trigger reads (provider snapshots and the provider and default-model settings) straight from the JSON, dropping entries it cannot read.

## Notes

- Run Cargo from the app directory so rustup selects the [shared GPUI toolchain](../rust-toolchain.toml). The pinned GPUI source needs Rust 1.100 or newer.
- Keep the desktop and [mobile](../mobile-gpui/Cargo.toml) clients on the same Zed GPUI revision. The [Kit fork](https://github.com/TrogonStack/gpui-kit) lets `gpui-component` and `gpui-kit-assets` use that same revision. Before switching to published releases, verify raised Arabic marks on Apple platforms and run the headless screenshot tests.
- macOS needs the Xcode Metal toolchain (`xcodebuild -downloadComponent MetalToolchain`) and the `font-kit` feature, which is enabled.
- Server spawning uses a unix pipe for fd 3, so it is macOS and Linux only for now.
- The GPUI Desktop job runs on macOS for changes to the crate, its build and test inputs, or CI routing. It checks formatting, builds the native client, and runs the locked headless tests, including the generated wire check and Chromium preview tunnel fixture. To exercise the tunnel locally, set `T3CODE_GPUI_TEST_HEADLESS_SHELL` to a Chrome Headless Shell executable. The test skips its browser assertions when this variable is absent. CI does not launch the app or exercise live accounts, hardware, or release packaging.

# Run scheduled tasks with Trogon

T3 Code keeps scheduled tasks in its database and uses local timers by default. A
server can instead keep its timed tasks (interval, fixed time and once) in
[the T3 Code task service](https://github.com/TrogonStack/trogonai/blob/be7e8d943260db6aa6aa3c5d19c3cc67ad3a4490/docs/how-to/run-t3code-tasks.md),
which holds their definitions, runs and timers through
[the external scheduler](https://github.com/TrogonStack/trogonai/blob/be7e8d943260db6aa6aa3c5d19c3cc67ad3a4490/docs/how-to/run-t3code-scheduler.md).
Clients need no configuration. The server still launches the work and reports
outcomes. Webhook tasks stay local.

The task service is then the only home of timed tasks. There is no local copy and
no fallback: while the broker or the service cannot be reached, listing and every
change to a timed task fail, and the task list (webhook tasks included) shows the
error. The server starts and threads work as usual, and it reconnects by itself.

## Plan for database upgrades

Starting this version adds scheduler tables to the shared database even when
you use local timers. Older server and CLI builds that only know the previous
fork migrations reject the upgraded database. Switching clocks leaves the
database at the new version.

Before upgrading, stop writers and take a consistent backup of the environment,
including its SQLite database and any WAL files. Verify the backup in isolation
with the current build and no access to production brokers or providers.

If the upgraded server fails, keep the upgraded data intact. Start the same
build with local timing if the broker is the problem, or deploy a corrected
build that understands the new migrations. Use a matching CLI. This preserves
writes made since the upgrade. Never remove entries from the migration ledger
to force a downgrade.

Restoring a pre-upgrade backup loses newer writes and can replay accepted
work. If a restore is unavoidable, stop all writers, preserve the newer
database separately, and reconcile later edits, dispatches and outstanding
broker deliveries before allowing the restored environment to run tasks.

## Prepare an environment

Use a persistent JetStream account per tenant and start the scheduler, then the
task service. Give each T3 Code environment its own mapped service principal and
credentials. Run only one T3 Code server for that principal. A run does not
record which server started it, so a second one would end the first one's work.
Do not reuse an owner when cloning a database.

For example, for the mapped ID `west`, have the administrator provision a **pull**
consumer named `t3code_due_west` on `T3CODE_DUE`. Set the exact filter
`t3code.due.v1.service.west.*`, explicit acknowledgements, deliver all, and unlimited
redelivery. Keep deliveries for longer than the longest expected outage.

Restrict the caller's NATS permissions to its own resources:

- Requests on `t3code.tasks.v1.service.west.DeciderService.Decide`,
  `t3code.tasks.v1.service.west.TaskQueryService.GetTask` and
  `t3code.tasks.v1.service.west.TaskQueryService.ListTasks`.
- Requests on `t3code.scheduler.v1.service.west.ScheduleQueryService.GetSchedule`,
  for next run times, and `t3code.scheduler.v1.service.west.DeciderService.Decide`,
  to remove timers set before the task service held them.
- Reply inboxes, and consumer info, fetch and acknowledgement for `t3code_due_west`.
- An ordered consumer on `T3CODE_TASK_EVENTS` filtered to
  `t3code.tasks.events.v1.service.west.*`. The server creates it, so allow consumer
  creation only with that filter subject, plus fetching from it.

Keep stream management, publishing to delivery and event subjects and access to
other consumers with the administrator.

## Move existing tasks

The first time the server connects, it creates each local timed task in the task
service under its current id, keeps an interval's next run time, removes the old scheduler timer and turns the local
row off. Task ids change to `tsk_` ids; the old ids still work in past messages
and agent calls. Repeating this is harmless. A task the service refuses, for
example because its prompt is over 64 KiB, is logged and stays off.

Missed runs are recorded in the service but no longer show a "missed" error on the
task. Fixed times keep the time zone the server had when the task was last saved.

## Select the clock

In the target environment, configure a [secret provider](../user/secrets.md)
under **Settings → Secrets**. Store the complete multiline NATS `.creds` file
for the mapped principal as one value in that provider. Make sure the server
can read it unattended.

Set these variables in the server environment (or `service.env` for an installed
service). This example uses a 1Password provider created with the name `work`.

```dotenv
T3CODE_TASK_CLOCK=trogon
T3CODE_TROGON_OWNER=west
T3CODE_TROGON_NATS_URL=tls://broker.example.org:4222
T3CODE_TROGON_NATS_CREDS_PROVIDER=work
T3CODE_TROGON_NATS_CREDS_REF=op://vault/scheduler/credentials
```

Use the provider ID (the key under `secretProviders` in the environment's
`settings.json`) and a reference in that provider's format. Keep credential
contents out of the URL and environment.

For native NATS, use a `nats://` or `tls://` URL. For a secure WebSocket
listener, set `T3CODE_TROGON_NATS_URL=wss://broker.example.org`. A reverse
proxy must forward WebSocket upgrades to the broker's WebSocket port.
The server reconnects through that URL even when the broker advertises other
cluster addresses.

Use a host and optional port. Omit paths, query parameters, and fragments.
Remote connections require TLS and credentials. Plain `ws://` is unsupported.
For an isolated loopback test with `nats://127.0.0.1:4222`, omit both credential variables.

Restart the server. Check the next run in Scheduled Tasks and the server logs for
reconnects. The resolver caches secret reads,
including failed reads. Restart the server after rotating credentials or
restoring access to the provider.

A delivery more than ten minutes late is recorded as missed. Exactly ten minutes is
still on time. On reconnection a backlog can contain several slots.

## Check the clock status

Open **Settings → Services** to inspect the active task clock for each server.
The Trogon scheduler shows its connection, whether all timers are set, owner, and
configured endpoint and authentication provider. **Scheduled tasks** links to
these details from its clock status. Configuration comes from the server's
environment variables; changing it requires a server restart.

The `list_scheduled_tasks` MCP tool returns the same clock status as `clock`.
A warning means the scheduler has not yet confirmed a timer, or refused one, and
that task will not run.

## Switch back to local timing

Set `T3CODE_TASK_CLOCK=local` and restart. The local rows that were moved are
still there, turned off, as they were before the move: later edits and new tasks
exist only in the task service. Turn the local tasks you want back on. Before
switching, pause or delete the tasks in the service, because their timers keep
publishing to `T3CODE_DUE` with no consumer.

If you switch to the task service again, tasks it already knows keep the service's
definition and their local rows are turned off again.

## Refresh the wire types

Use a clean checkout of the scheduler revision linked above with its TypeScript
workspace dependencies installed. From `apps/server`, run
`vp run generate:proto "$TROGONAI"`, where `TROGONAI` is the checkout root.
The generator checks the pinned schema tree before rebuilding the server bindings
in `apps/server/src/_generated/proto/`.

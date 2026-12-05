import { assert, describe, it } from "@effect/vitest";
import * as NodeSqliteClient from "@t3tools/shared/nodeSqliteClient";
import * as Effect from "effect/Effect";
import * as SqlClient from "effect/sql/SqlClient";

import {
  hasPendingAnyMigrations,
  repairStaleForkMigrations,
  runAllMigrations,
  runForkMigrations,
} from "./ForkMigrations.ts";
import { migrationManifest, runMigrations } from "./Migrations.ts";

const ledger = (table: string) =>
  Effect.gen(function* () {
    const sql = yield* SqlClient.SqlClient;
    const rows = yield* sql<{ readonly migration_id: number; readonly name: string }>`
      SELECT migration_id, name FROM ${sql(table)} ORDER BY migration_id
    `;
    return rows.map((row) => [row.migration_id, row.name] as const);
  });

const forkLedger: Array<readonly [number, string]> = [
  [1, "ManagedWorkspaceSlots"],
  [2, "ManagedWorkspaceGuestLeases"],
  [3, "BrokerSandboxes"],
  [4, "BrokerSandboxConversations"],
  [5, "SharedBrokerSandboxConversations"],
];

describe("fork migrations", () => {
  it.effect("a fresh database gets upstream migrations and all fork migrations", () =>
    Effect.gen(function* () {
      const sql = yield* SqlClient.SqlClient;
      assert.isTrue(yield* hasPendingAnyMigrations());
      yield* runAllMigrations();

      assert.deepStrictEqual(yield* ledger("effect_sql_migrations"), migrationManifest);
      assert.deepStrictEqual(yield* ledger("fork_sql_migrations"), forkLedger);
      const columns = yield* sql<{ readonly name: string }>`
        SELECT name FROM pragma_table_info('managed_workspace_slots')
      `;
      assert.include(
        columns.map((column) => column.name),
        "guest_deadline_ms",
      );
      assert.isFalse(yield* hasPendingAnyMigrations());
      assert.deepStrictEqual(yield* runAllMigrations(), []);
    }).pipe(Effect.provide(NodeSqliteClient.layer({ filename: ":memory:" }))),
  );

  it.effect("moves stale fork rows 127 and 128 to the fork ledger and keeps the data", () =>
    Effect.gen(function* () {
      const sql = yield* SqlClient.SqlClient;
      // A from-source fork build: upstream through 126, then the fork's schema recorded as 127 and 128.
      yield* runMigrations({ toMigrationInclusive: 126 });
      yield* runForkMigrations();
      yield* sql`DROP TABLE broker_sandbox_conversations`;
      yield* sql`DROP TABLE broker_sandboxes`;
      yield* sql`DROP TABLE fork_sql_migrations`;
      yield* sql`
        INSERT INTO effect_sql_migrations (migration_id, name) VALUES
          (127, 'ManagedWorkspaceSlots'), (128, 'ManagedWorkspaceGuestLeases')
      `;
      yield* sql`
        INSERT INTO managed_workspace_slots (
          reservation_id, thread_id, preparation_id, project_root, binary, pool_config,
          pool_root, slot_count, repository, commit_sha, branch, path
        ) VALUES ('r1', 't1', 'p1', '/root', 'bin', 'cfg', '/pool', 1, 'repo', 'sha', 'main', '/slot')
      `;

      assert.isTrue(yield* hasPendingAnyMigrations());
      yield* runAllMigrations();

      assert.deepStrictEqual(yield* ledger("effect_sql_migrations"), migrationManifest);
      assert.deepStrictEqual(yield* ledger("fork_sql_migrations"), forkLedger);
      const rows = yield* sql<{ readonly reservation_id: string }>`
        SELECT reservation_id FROM managed_workspace_slots
      `;
      assert.deepStrictEqual(rows, [{ reservation_id: "r1" }]);
      assert.isFalse(yield* hasPendingAnyMigrations());
    }).pipe(Effect.provide(NodeSqliteClient.layer({ filename: ":memory:" }))),
  );

  it.effect("repairs by id and name only", () =>
    Effect.gen(function* () {
      const sql = yield* SqlClient.SqlClient;
      yield* runMigrations({ toMigrationInclusive: 126 });
      yield* sql`INSERT INTO effect_sql_migrations (migration_id, name) VALUES (127, 'SomethingElse')`;
      yield* repairStaleForkMigrations();
      assert.deepStrictEqual(
        (yield* ledger("effect_sql_migrations")).filter(([id]) => id >= 127),
        [[127, "SomethingElse"]],
      );
    }).pipe(Effect.provide(NodeSqliteClient.layer({ filename: ":memory:" }))),
  );
});

it.effect(
  "preserves prior conversation custody while allowing another thread on the same resource",
  () =>
    Effect.gen(function* () {
      const sql = yield* SqlClient.SqlClient;
      yield* runForkMigrations();
      yield* sql`DROP TABLE broker_sandbox_conversations`;
      yield* sql`DELETE FROM fork_sql_migrations WHERE migration_id > 4`;
      yield* sql`CREATE TABLE broker_sandbox_conversations (
      thread_id TEXT PRIMARY KEY,resource_id TEXT NOT NULL UNIQUE,request_id TEXT NOT NULL UNIQUE,
      project_id TEXT NOT NULL,provider_instance_id TEXT NOT NULL,control_root TEXT NOT NULL,created_at_ms INTEGER NOT NULL
    ) STRICT`;
      yield* sql`INSERT INTO broker_sandbox_conversations VALUES ('first','resource','request-first','project','agent','/home/user/control',123)`;
      const before = yield* sql`SELECT * FROM broker_sandbox_conversations`;
      yield* runForkMigrations();
      assert.deepEqual(yield* sql`SELECT * FROM broker_sandbox_conversations`, before);
      yield* sql`INSERT INTO broker_sandbox_conversations VALUES ('second','resource','request-second','project','agent','/home/user/control',456)`;
      assert.equal(
        (yield* sql<{
          count: number;
        }>`SELECT count(*) AS count FROM broker_sandbox_conversations`)[0]?.count,
        2,
      );
    }).pipe(Effect.provide(NodeSqliteClient.layer({ filename: ":memory:" }))),
);

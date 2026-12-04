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
  [3, "ProjectCoordinatorWorkers"],
];

describe("fork migrations", () => {
  it.effect("a fresh database gets upstream and fork migrations", () =>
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

  it.effect.each([false, true])(
    "repairs legacy fork ids while keeping managed slots (coordinator backfill present: %s)",
    (hadCoordinator) =>
      Effect.gen(function* () {
        const sql = yield* SqlClient.SqlClient;
        // A from-source fork build: upstream through 126, then the fork's schema recorded as 127 and 128.
        yield* runMigrations({ toMigrationInclusive: 126 });
        yield* runForkMigrations();
        yield* sql`DROP TABLE fork_sql_migrations`;
        yield* sql`
        INSERT INTO effect_sql_migrations (migration_id, name) VALUES
          (127, 'ManagedWorkspaceSlots'), (128, 'ManagedWorkspaceGuestLeases')
      `;
        if (hadCoordinator)
          yield* sql`INSERT INTO effect_sql_migrations (migration_id, name) VALUES (129, 'ProjectCoordinatorWorkers')`;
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

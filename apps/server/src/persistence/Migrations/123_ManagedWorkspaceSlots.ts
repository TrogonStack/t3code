import * as Effect from "effect/Effect";
import * as SqlClient from "effect/sql/SqlClient";

export default Effect.gen(function* () {
  const sql = yield* SqlClient.SqlClient;
  yield* sql`
    CREATE TABLE managed_workspace_slots (
      reservation_id TEXT PRIMARY KEY,
      thread_id TEXT NOT NULL UNIQUE,
      preparation_id TEXT NOT NULL,
      project_root TEXT NOT NULL,
      binary TEXT NOT NULL,
      pool_config TEXT NOT NULL,
      pool_root TEXT NOT NULL,
      slot_count INTEGER NOT NULL,
      repository TEXT NOT NULL,
      commit_sha TEXT NOT NULL,
      branch TEXT NOT NULL,
      path TEXT,
      released INTEGER NOT NULL DEFAULT 0 CHECK (released IN (0, 1))
    ) STRICT
  `;
  yield* sql`
    CREATE INDEX managed_workspace_slots_path
    ON managed_workspace_slots (path, thread_id)
  `;
});

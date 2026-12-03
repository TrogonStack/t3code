import * as Effect from "effect/Effect";
import * as SqlClient from "effect/sql/SqlClient";

export default Effect.gen(function* () {
  const sql = yield* SqlClient.SqlClient;
  yield* sql`ALTER TABLE managed_workspace_slots ADD COLUMN guest_config TEXT`;
  yield* sql`
    ALTER TABLE managed_workspace_slots ADD COLUMN guest_state TEXT
    CHECK (guest_state IN ('planned', 'creating', 'ready', 'stopping', 'stopped'))
  `;
  yield* sql`ALTER TABLE managed_workspace_slots ADD COLUMN guest_lease_id TEXT`;
  yield* sql`ALTER TABLE managed_workspace_slots ADD COLUMN guest_cwd TEXT`;
  yield* sql`ALTER TABLE managed_workspace_slots ADD COLUMN guest_deadline_ms INTEGER`;
  yield* sql`
    CREATE UNIQUE INDEX managed_workspace_guest_lease_id
    ON managed_workspace_slots (guest_lease_id) WHERE guest_lease_id IS NOT NULL
  `;
  yield* sql`
    CREATE UNIQUE INDEX managed_workspace_active_path
    ON managed_workspace_slots (path) WHERE released = 0 AND path IS NOT NULL
  `;
});

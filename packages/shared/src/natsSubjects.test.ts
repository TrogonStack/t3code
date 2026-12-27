import { expect, it } from "vite-plus/test";

import { isNatsSubjectPrefix, natsTunnelSubjects } from "./natsSubjects.ts";

it("builds subjects only from safe tokens", () => {
  expect(natsTunnelSubjects("env-1", "acme.prod").open).toBe("acme.prod.t3code.env.v1.env-1.open");
  for (const id of ["", "*", ">", "a.b", "a b"]) expect(() => natsTunnelSubjects(id)).toThrow();
  for (const prefix of ["", "*", "a.>", "a..b", ".a", "a.", "$SYS", "_INBOX", "_INBOX.a", "a b"]) {
    expect(isNatsSubjectPrefix(prefix), prefix).toBe(false);
  }
  expect(isNatsSubjectPrefix("a".repeat(101))).toBe(false);
});

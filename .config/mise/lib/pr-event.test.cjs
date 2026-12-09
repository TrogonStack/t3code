const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const test = require("node:test");

const { readPullRequestEvent } = require("./pr-event.cjs");

const HEAD = "a".repeat(40);

function eventDir(files) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pr-event-"));
  for (const [name, value] of Object.entries(files)) {
    fs.writeFileSync(path.join(dir, name), `${value}\n`);
  }
  return dir;
}

function harness({ headSha = HEAD } = {}) {
  const notices = [];
  const requests = [];
  return {
    notices,
    requests,
    args: {
      core: { notice: (message) => notices.push(message) },
      context: { repo: { owner: "o", repo: "r" } },
      github: {
        rest: {
          pulls: {
            get: async (params) => {
              requests.push(params);
              return { data: { number: params.pull_number, head: { sha: headSha }, labels: [] } };
            },
          },
        },
      },
      runHeadSha: HEAD,
    },
  };
}

test("returns the pull request read back from the API", async () => {
  const h = harness();
  const dir = eventDir({ number: "42", action: "opened", label: "" });
  const event = await readPullRequestEvent({ ...h.args, dir });
  assert.equal(event.number, 42);
  assert.equal(event.action, "opened");
  assert.deepEqual(h.requests, [{ owner: "o", repo: "r", pull_number: 42 }]);
});

test("ignores a number that is not numeric without calling the API", async () => {
  for (const number of ["0", "-1", "1e3", "1 2", "42; rm -rf /", "1234567890"]) {
    const h = harness();
    const dir = eventDir({ number, action: "opened", label: "" });
    assert.equal(await readPullRequestEvent({ ...h.args, dir }), null, number);
    assert.equal(h.requests.length, 0, number);
  }
});

test("ignores an action the receiver does not handle", async () => {
  const h = harness();
  const dir = eventDir({ number: "42", action: "closed", label: "" });
  assert.equal(await readPullRequestEvent({ ...h.args, dir, actions: ["opened"] }), null);
  assert.equal(h.requests.length, 0);
});

test("ignores an incomplete artifact", async () => {
  const h = harness();
  const dir = eventDir({ number: "42" });
  assert.equal(await readPullRequestEvent({ ...h.args, dir }), null);
});

test("ignores a number whose pull request head is another commit", async () => {
  const h = harness({ headSha: "b".repeat(40) });
  const dir = eventDir({ number: "42", action: "opened", label: "" });
  assert.equal(await readPullRequestEvent({ ...h.args, dir }), null);
  assert.match(h.notices[0], /not the commit this run was for/);
});

test("caps the label length", async () => {
  const h = harness();
  const dir = eventDir({ number: "42", action: "unlabeled", label: "x".repeat(500) });
  const event = await readPullRequestEvent({ ...h.args, dir });
  assert.equal(event.label.length, 100);
});

const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const test = require("node:test");

const { createCore, createGithub, repoFromEnv } = require("./github-client.cjs");

function stubFetch(responses) {
  const calls = [];
  const fetchImpl = async (url, init) => {
    calls.push({ url, init });
    const next = responses.shift();
    return {
      ok: next.status < 400,
      status: next.status,
      statusText: "",
      headers: new Map(Object.entries(next.headers ?? {})),
      text: async () => (next.body === undefined ? "" : JSON.stringify(next.body)),
    };
  };
  return { calls, fetchImpl };
}

const env = { GH_TOKEN: "t", GITHUB_REPOSITORY: "o/r" };

test("reads the repository from the environment", () => {
  assert.deepEqual(repoFromEnv(env), { owner: "o", repo: "r" });
  assert.throws(() => repoFromEnv({}));
});

test("sends reads as a query and writes as a body, with the token", async () => {
  const { calls, fetchImpl } = stubFetch([
    { status: 200, body: { number: 5 } },
    { status: 200, body: [] },
  ]);
  const github = createGithub({ env, fetchImpl });
  await github.rest.pulls.get({ owner: "o", repo: "r", pull_number: 5 });
  await github.rest.issues.addLabels({ owner: "o", repo: "r", issue_number: 5, labels: ["a"] });
  assert.equal(calls[0].url, "https://api.github.com/repos/o/r/pulls/5");
  assert.equal(calls[0].init.body, undefined);
  assert.equal(calls[1].init.method, "POST");
  assert.equal(calls[1].init.body, JSON.stringify({ labels: ["a"] }));
  assert.equal(calls[0].init.headers.Authorization, "Bearer t");
});

test("a failed request carries its status", async () => {
  const { fetchImpl } = stubFetch([{ status: 404, body: { message: "Not Found" } }]);
  const github = createGithub({ env, fetchImpl });
  await assert.rejects(
    github.rest.issues.removeLabel({ owner: "o", repo: "r", issue_number: 1, name: "a b" }),
    (error) => error.status === 404,
  );
});

test("paginate follows the next link and unwraps a listing", async () => {
  const { calls, fetchImpl } = stubFetch([
    {
      status: 200,
      headers: { link: '<https://api.github.com/page2>; rel="next"' },
      body: { total_count: 2, artifacts: [{ id: 1 }] },
    },
    { status: 200, body: { total_count: 2, artifacts: [{ id: 2 }] } },
  ]);
  const github = createGithub({ env, fetchImpl });
  const items = await github.paginate(github.rest.actions.listWorkflowRunArtifacts, {
    owner: "o",
    repo: "r",
    run_id: 9,
  });
  assert.deepEqual(items, [{ id: 1 }, { id: 2 }]);
  assert.match(calls[0].url, /per_page=100/);
  assert.equal(calls[1].url, "https://api.github.com/page2");
});

test("graphql returns the data and throws on errors", async () => {
  const { fetchImpl } = stubFetch([
    { status: 200, body: { data: { ok: true } } },
    { status: 200, body: { errors: [{ message: "bad" }] } },
  ]);
  const github = createGithub({ env, fetchImpl });
  assert.deepEqual(await github.graphql("query", {}), { ok: true });
  await assert.rejects(github.graphql("query", {}), /bad/);
});

test("outputs cannot inject another output through a newline", () => {
  const file = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "core-")), "out");
  createCore({ env: { GITHUB_OUTPUT: file } }).setOutput("label", "x\nnumber=1");
  const text = fs.readFileSync(file, "utf8");
  const [header, ...rest] = text.split("\n");
  const delimiter = header.slice("label<<".length);
  assert.deepEqual(rest, ["x", "number=1", delimiter, ""]);
});

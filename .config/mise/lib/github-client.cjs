"use strict";

// A small GitHub client for the workflow tasks. It has no dependencies, uses the global fetch, and
// reads the token from GH_TOKEN or GITHUB_TOKEN. The `github.rest.<group>.<method>`, `paginate` and
// `graphql` shapes follow Octokit, so the code that moved here from github-script kept its form.
const fs = require("node:fs");
const crypto = require("node:crypto");

const REPO = "/repos/{owner}/{repo}";
const ROUTES = {
  actions: {
    listWorkflowRunArtifacts: `GET ${REPO}/actions/runs/{run_id}/artifacts`,
  },
  issues: {
    addLabels: `POST ${REPO}/issues/{issue_number}/labels`,
    createComment: `POST ${REPO}/issues/{issue_number}/comments`,
    createLabel: `POST ${REPO}/labels`,
    deleteComment: `DELETE ${REPO}/issues/comments/{comment_id}`,
    getLabel: `GET ${REPO}/labels/{name}`,
    listComments: `GET ${REPO}/issues/{issue_number}/comments`,
    listLabelsOnIssue: `GET ${REPO}/issues/{issue_number}/labels`,
    removeLabel: `DELETE ${REPO}/issues/{issue_number}/labels/{name}`,
    updateComment: `PATCH ${REPO}/issues/comments/{comment_id}`,
    updateLabel: `PATCH ${REPO}/labels/{name}`,
  },
  pulls: {
    get: `GET ${REPO}/pulls/{pull_number}`,
    list: `GET ${REPO}/pulls`,
    update: `PATCH ${REPO}/pulls/{pull_number}`,
  },
  repos: {
    getCollaboratorPermissionLevel: `GET ${REPO}/collaborators/{username}/permission`,
  },
};

function repoFromEnv(env = process.env) {
  const [owner, repo] = (env.GITHUB_REPOSITORY ?? "").split("/");
  if (!owner || !repo) throw new Error("GITHUB_REPOSITORY is required");
  return { owner, repo };
}

function createGithub({ env = process.env, fetchImpl = globalThis.fetch } = {}) {
  const token = env.GH_TOKEN || env.GITHUB_TOKEN;
  if (!token) throw new Error("GH_TOKEN is required");
  const apiUrl = (env.GITHUB_API_URL || "https://api.github.com").replace(/\/$/, "");
  const graphqlUrl = env.GITHUB_GRAPHQL_URL || `${apiUrl}/graphql`;
  const headers = {
    Accept: "application/vnd.github+json",
    Authorization: `Bearer ${token}`,
    "Content-Type": "application/json",
    "User-Agent": "workflow-task",
    "X-GitHub-Api-Version": "2022-11-28",
  };

  async function send(url, init) {
    const response = await fetchImpl(url, { ...init, headers });
    const text = await response.text();
    let data = null;
    if (text) {
      try {
        data = JSON.parse(text);
      } catch {
        data = text;
      }
    }
    if (!response.ok) {
      const error = new Error(
        `${init.method} ${url}: ${response.status} ${data?.message ?? response.statusText}`,
      );
      error.status = response.status;
      throw error;
    }
    return { data, status: response.status, headers: response.headers };
  }

  function build(route, params) {
    const [method, template] = route.split(" ");
    const rest = { ...params };
    const path = template.replace(/\{(\w+)\}/g, (_, key) => {
      const value = rest[key];
      delete rest[key];
      if (value === undefined) throw new Error(`${route}: missing ${key}`);
      return encodeURIComponent(String(value));
    });
    const url = new URL(apiUrl + path);
    const carriesBody = method !== "GET" && method !== "DELETE";
    if (!carriesBody) {
      for (const [key, value] of Object.entries(rest)) url.searchParams.set(key, String(value));
    }
    return {
      method,
      url: url.toString(),
      init: {
        method,
        body: carriesBody && Object.keys(rest).length ? JSON.stringify(rest) : undefined,
      },
    };
  }

  const call = (route) => {
    const fn = async (params = {}) => {
      const { url, init } = build(route, params);
      return send(url, init);
    };
    fn.route = route;
    return fn;
  };

  const rest = Object.fromEntries(
    Object.entries(ROUTES).map(([group, methods]) => [
      group,
      Object.fromEntries(Object.entries(methods).map(([name, route]) => [name, call(route)])),
    ]),
  );

  // Follows the Link header to the end. Endpoints that wrap their list, such as an artifact
  // listing, are unwrapped the way Octokit does.
  async function paginate(method, params = {}) {
    const first = build(method.route, { per_page: 100, ...params });
    const items = [];
    for (let url = first.url; url;) {
      const { data, headers: responseHeaders } = await send(url, first.init);
      if (Array.isArray(data)) {
        items.push(...data);
      } else {
        const list = Object.values(data ?? {}).find(Array.isArray);
        if (list) items.push(...list);
      }
      const next = /<([^>]+)>;\s*rel="next"/.exec(responseHeaders.get("link") ?? "");
      url = next ? next[1] : null;
    }
    return items;
  }

  async function graphql(query, variables = {}) {
    const { data } = await send(graphqlUrl, {
      method: "POST",
      body: JSON.stringify({ query, variables }),
    });
    if (data?.errors?.length) {
      throw new Error(`GraphQL: ${data.errors.map((entry) => entry.message).join("; ")}`);
    }
    return data.data;
  }

  return { rest, paginate, graphql };
}

function escapeCommand(value) {
  return String(value).replace(/%/g, "%25").replace(/\r/g, "%0D").replace(/\n/g, "%0A");
}

// The slice of @actions/core the tasks use. Outputs go to $GITHUB_OUTPUT with a random delimiter,
// so a value that holds a newline cannot start another output.
function createCore({ env = process.env } = {}) {
  return {
    info: (message) => console.log(message),
    notice: (message) => console.log(`::notice::${escapeCommand(message)}`),
    warning: (message) => console.log(`::warning::${escapeCommand(message)}`),
    setOutput(name, value) {
      const file = env.GITHUB_OUTPUT;
      if (!file) {
        console.log(`${name}=${value}`);
        return;
      }
      const delimiter = `ghadelimiter_${crypto.randomUUID()}`;
      fs.appendFileSync(file, `${name}<<${delimiter}\n${value}\n${delimiter}\n`);
    },
  };
}

module.exports = { createCore, createGithub, repoFromEnv };

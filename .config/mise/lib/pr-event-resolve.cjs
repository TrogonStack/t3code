"use strict";

const { createCore, createGithub, repoFromEnv } = require("./github-client.cjs");
const { readPullRequestEvent } = require("./pr-event.cjs");

// The body of every `resolve` task: validates the downloaded PR Events artifact against the pull
// request and writes the step outputs the later jobs read. Reads EVENT_DIR and RUN_HEAD_SHA.
async function resolve({ actions } = {}) {
  const core = createCore();
  const event = await readPullRequestEvent({
    github: createGithub(),
    context: { repo: repoFromEnv() },
    core,
    dir: process.env.EVENT_DIR,
    runHeadSha: process.env.RUN_HEAD_SHA,
    actions,
  });
  if (!event) {
    core.setOutput("number", "");
    return;
  }
  const { pr } = event;
  core.setOutput("number", String(event.number));
  core.setOutput("action", event.action);
  core.setOutput("label", event.label);
  core.setOutput("labels", JSON.stringify(pr.labels.map((entry) => entry.name)));
  core.setOutput("base_sha", pr.base.sha);
  core.setOutput("head_sha", pr.head.sha);
}

module.exports = { resolve };

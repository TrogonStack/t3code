const fs = require("node:fs");
const path = require("node:path");

// Every pull request action PR Events records. A receiver passes the subset it acts on.
const ALL_ACTIONS = [
  "opened",
  "reopened",
  "synchronize",
  "ready_for_review",
  "converted_to_draft",
  "unlabeled",
  "closed",
];
const NUMBER_PATTERN = /^[1-9][0-9]{0,8}$/;
const MAX_LABEL_LENGTH = 100;

// The artifact comes from a run of the PR's own copy of PR Events, so it is data to check, never
// to trust. Only the number, action and label are read from it, and the number has to belong to a
// pull request whose head is the commit that run was for. Everything else comes from the API.
// Returns null, after a notice saying why, when the run should be ignored.
async function readPullRequestEvent({
  github,
  context,
  core,
  dir,
  runHeadSha,
  actions = ALL_ACTIONS,
}) {
  const skip = (why) => {
    core.notice(`Ignoring this run: ${why}.`);
    return null;
  };

  let number;
  let action;
  let label;
  try {
    const read = (name) => fs.readFileSync(path.join(dir, name), "utf8").trim();
    number = read("number");
    action = read("action");
    label = read("label").slice(0, MAX_LABEL_LENGTH);
  } catch {
    return skip("the artifact is incomplete");
  }

  if (!NUMBER_PATTERN.test(number)) {
    return skip("the pull request number is not numeric");
  }
  if (!actions.includes(action)) {
    return skip(`the action is not one this workflow handles`);
  }

  const { data: pr } = await github.rest.pulls.get({
    ...context.repo,
    pull_number: Number(number),
  });
  if (pr.head.sha !== runHeadSha) {
    return skip(`the head of pull request ${number} is not the commit this run was for`);
  }

  return { number: pr.number, action, label, pr };
}

module.exports = { ALL_ACTIONS, readPullRequestEvent };

"use strict";

// Label upkeep shared by the PR Size and PR Vouch tasks.

// Creates a label, or brings its color and description in line. A concurrent run may create it
// first, which GitHub reports as 422.
async function ensureLabels(github, repo, labels) {
  for (const label of labels) {
    try {
      const { data: existing } = await github.rest.issues.getLabel({ ...repo, name: label.name });
      if (existing.color !== label.color || (existing.description ?? "") !== label.description) {
        await github.rest.issues.updateLabel({
          ...repo,
          name: label.name,
          color: label.color,
          description: label.description,
        });
      }
    } catch (error) {
      if (error.status !== 404) throw error;
      try {
        await github.rest.issues.createLabel({
          ...repo,
          name: label.name,
          color: label.color,
          description: label.description,
        });
      } catch (createError) {
        if (createError.status !== 422) throw createError;
      }
    }
  }
}

// Leaves exactly one of the managed labels on the issue: `next`.
async function setManagedLabel(github, repo, number, managedNames, next) {
  const { data: current } = await github.rest.issues.listLabelsOnIssue({
    ...repo,
    issue_number: number,
    per_page: 100,
  });
  for (const label of current) {
    if (!managedNames.has(label.name) || label.name === next) continue;
    try {
      await github.rest.issues.removeLabel({ ...repo, issue_number: number, name: label.name });
    } catch (error) {
      if (error.status !== 404) throw error;
    }
  }
  if (!current.some((label) => label.name === next)) {
    await github.rest.issues.addLabels({ ...repo, issue_number: number, labels: [next] });
  }
}

module.exports = { ensureLabels, setManagedLabel };

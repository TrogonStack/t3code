import { expect } from "e2e";

import { test, WEB } from "./t3.ts";

test("Opening a project returns to its conversation", WEB, async ({ t3, browser, screen, app }) => {
  await t3.project("payments");
  await t3.open("/settings/projects");
  await screen.getByRole("button", /^Project scope:/).tap();
  await screen.getByRole("menuitemradio", "payments").tap();
  const instructions = screen.getByRole("textbox", "Project instructions");
  await instructions.fill("Use a worktree for each change.");
  const save = screen.getByRole("button", "Save instructions");
  await save.tap();
  await save.waitFor({ state: "hidden" });
  const settings = new URL(await browser.url());
  const open = screen.getByRole("button", "Open project conversation");
  await open.tap();
  await screen.getByTestId("composer-editor").waitFor();
  const conversation = new URL(await browser.url()).pathname;
  const task = "Review this project and summarize what needs attention.";
  await screen.getByTestId("composer-editor").fill(task);
  await screen.getByRole("button", "Submit message").tap();
  await screen.getByRole("region", "Conversation").getByText(task, { exact: true }).waitFor();
  await browser.locator('[data-message-role="assistant"]').first().waitFor({ timeout: 30_000 });
  await t3.open(settings.pathname + settings.search);
  await instructions.waitFor();
  expect(await instructions.inputValue()).toBe("Use a worktree for each change.");
  await t3.open();
  await screen.getByRole("combobox", "Projects").tap();
  const project = screen.getByRole("option", "payments");
  await project.hover();
  await project.getByRole("button", "Open project conversation").tap();
  await screen.getByTestId("composer-editor").waitFor();
  expect(new URL(await browser.url()).pathname).toBe(conversation);
  await screen.getByRole("region", "Conversation").getByText(task, { exact: true }).waitFor();
  await app.screenshot("project-coordinator-reopened");
});

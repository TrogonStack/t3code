# Coordinate work across workspaces

Use a **Coordination Project** when one effort produces tasks in several T3 workspaces. For example, _Ship checkout v2_ can coordinate changes in **Payments** and **Storefront**. You direct the effort in its **Coordinator** conversation. Each task gets its own T3 thread where the work runs.

## Create the effort

1. In the web or desktop app, open the command palette and choose **New coordination project**.
2. Enter a name, such as _Ship checkout v2_. Under **Participating workspaces**, select one or more existing workspace projects, then choose **Create coordination project**. All participants must belong to the same connected environment. You can include the same workspace in several efforts.
3. The coordinator opens in the main panel. Send it a request such as “In Payments, keep the checkout API compatible with older clients. In Storefront, update the checkout form.”

## Follow the work

Expand _Ship checkout v2_ in the sidebar. **Coordinator** stays first. Below it, expand **Payments** or **Storefront** to see that effort's tasks in the workspace. Select a task there, or choose **Open chat** on its card in the coordinator. The task opens in the right panel with the coordinator still selected in the main panel.

Ask “Where are we?” in the coordinator for an update from the task threads. You can also say “Have Payments test the older client.” The coordinator passes that request to the Payments thread. To steer it directly, open the thread and send your message there. Answer approvals and press **Stop** there too. Stopping the coordinator's reply leaves independently running tasks in progress. A task can use [its own subagents](./subagents.md).

## Pin or snooze the effort

Open the actions menu beside the effort's name. **Pin project** moves it above unpinned efforts. **Unpin project** restores its usual order. **Snooze project** moves the effort into **Snoozed projects** until the time you select. To bring it back early, expand **Snoozed projects** and choose **Unsnooze project** from its menu. Snoozing changes sidebar visibility while task execution continues. A separate action to mark an entire effort complete is still pending.

## Work in a single checkout

For an ongoing conversation tied to a particular checkout, use **Open project conversation** for that workspace project. Workspace-specific rules belong in **Project instructions** under that project's settings. A task running there receives those instructions, including when it uses a Git worktree.

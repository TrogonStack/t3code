//! Copy for T3 Code's own MCP tools, generated from
//! `packages/shared/src/t3McpToolPresentation.ts` and `packages/client-runtime/src/t3ToolSummary.ts`.

pub struct Tool {
    pub name: &'static str,
    pub action: &'static str,
    pub running: &'static str,
    pub done: &'static str,
    pub detail: &'static str,
    pub icon: &'static str,
    pub summary: &'static str,
}

const fn tool(
    name: &'static str,
    [action, running, done, detail]: [&'static str; 4],
    icon: &'static str,
    summary: &'static str,
) -> Tool {
    Tool {
        name,
        action,
        running,
        done,
        detail,
        icon,
        summary,
    }
}

pub static REMOVE_SERVER: Tool = tool(
    "t3_mcp_server_update",
    ["Remove", "Removing", "Removed", "an MCP server"],
    "t3-code",
    "mcp-server-remove",
);
pub static SEARCH_PULLS: Tool = tool(
    "pull_request_list",
    ["Search", "Searching", "Searched", "pull requests"],
    "pull-request",
    "search-repo-prs",
);

pub static TOOLS: &[Tool] = &[
    tool(
        "link_pull_request",
        ["Link", "Linking", "Linked", "a pull request"],
        "pull-request",
        "link-pr",
    ),
    tool(
        "link_pull_requests",
        ["Link", "Linking", "Linked", "pull requests"],
        "pull-request",
        "link-pr",
    ),
    tool(
        "unlink_pull_request",
        ["Unlink", "Unlinking", "Unlinked", "a pull request"],
        "pull-request",
        "unlink-pr",
    ),
    tool(
        "unlink_pull_requests",
        ["Unlink", "Unlinking", "Unlinked", "pull requests by state"],
        "pull-request",
        "unlink-pr",
    ),
    tool(
        "list_thread_pull_requests",
        ["Check", "Checking", "Checked", "linked pull requests"],
        "pull-request",
        "list-prs",
    ),
    tool(
        "watch_pull_request",
        ["Watch", "Watching", "Watching", "a pull request"],
        "pull-request",
        "watch-pr",
    ),
    tool(
        "unwatch_pull_request",
        [
            "Stop watching",
            "Unwatching",
            "Stopped watching",
            "a pull request",
        ],
        "pull-request",
        "unwatch-pr",
    ),
    tool(
        "write_pull_request_guides",
        ["Write", "Writing", "Started writing", "review guides"],
        "pull-request",
        "write-pr-guides",
    ),
    tool(
        "read_pull_request_guide",
        ["Read", "Reading", "Read", "a review guide"],
        "pull-request",
        "read-pr-guide",
    ),
    tool(
        "list_issues",
        ["List", "Listing", "Listed", "issues"],
        "t3-code",
        "list-issues",
    ),
    tool(
        "read_issue",
        ["Read", "Reading", "Read", "an issue"],
        "t3-code",
        "read-issue",
    ),
    tool(
        "create_issue",
        ["File", "Filing", "Filed", "an issue"],
        "t3-code",
        "create-issue",
    ),
    tool(
        "comment_on_issue",
        ["Comment on", "Commenting on", "Commented on", "an issue"],
        "t3-code",
        "comment-issue",
    ),
    tool(
        "set_issue_state",
        ["Change", "Changing", "Changed", "an issue's state"],
        "t3-code",
        "set-issue-state",
    ),
    tool(
        "link_issue",
        ["Link", "Linking", "Linked", "an issue"],
        "t3-code",
        "link-issue",
    ),
    tool(
        "unlink_issue",
        ["Unlink", "Unlinking", "Unlinked", "an issue"],
        "t3-code",
        "unlink-issue",
    ),
    tool(
        "list_thread_issues",
        ["Check", "Checking", "Checked", "linked issues"],
        "t3-code",
        "list-thread-issues",
    ),
    tool(
        "pull_request_read",
        ["Read", "Reading", "Read", "a pull request"],
        "pull-request",
        "read-pr",
    ),
    tool(
        "pull_request_list",
        ["List", "Listing", "Listed", "pull requests"],
        "pull-request",
        "list-repo-prs",
    ),
    tool(
        "pull_request_create",
        ["Open", "Opening", "Opened", "a pull request"],
        "pull-request",
        "create-pr",
    ),
    tool(
        "pull_request_update",
        ["Update", "Updating", "Updated", "a pull request"],
        "pull-request",
        "update-pr",
    ),
    tool(
        "pull_request_respond",
        ["Respond", "Responding", "Responded", "on a pull request"],
        "pull-request",
        "respond-pr",
    ),
    tool(
        "pull_request_review",
        ["Review", "Reviewing", "Reviewed", "a pull request"],
        "pull-request",
        "review-pr",
    ),
    tool(
        "ci_logs",
        ["Read", "Reading", "Read", "CI logs"],
        "pull-request",
        "ci-logs",
    ),
    tool(
        "ci_rerun",
        ["Re-run", "Re-running", "Re-ran", "CI"],
        "pull-request",
        "ci-rerun",
    ),
    tool(
        "pull_request_merge",
        ["Merge", "Merging", "Merged", "a pull request"],
        "pull-request",
        "merge-pr",
    ),
    tool(
        "orchestrator_capabilities",
        ["Get", "Getting", "Got", "orchestration capabilities"],
        "t3-code",
        "capabilities",
    ),
    tool(
        "delegate_task",
        ["Delegate", "Delegating", "Delegated", "a child task"],
        "t3-code",
        "delegate",
    ),
    tool(
        "task_status",
        ["Get", "Getting", "Got", "delegated task status"],
        "t3-code",
        "task-status",
    ),
    tool(
        "task_cancel",
        [
            "Cancel",
            "Canceling",
            "Requested cancellation of",
            "a delegated task",
        ],
        "t3-code",
        "task-cancel",
    ),
    tool(
        "schedule_task",
        ["Schedule", "Scheduling", "Scheduled", "a task"],
        "t3-code",
        "schedule-create",
    ),
    tool(
        "list_scheduled_tasks",
        ["List", "Listing", "Listed", "scheduled tasks"],
        "t3-code",
        "schedule-list",
    ),
    tool(
        "update_scheduled_task",
        ["Update", "Updating", "Updated", "a scheduled task"],
        "t3-code",
        "schedule-update",
    ),
    tool(
        "delete_scheduled_task",
        [
            "Delete",
            "Deleting",
            "Requested deletion of",
            "a scheduled task",
        ],
        "t3-code",
        "schedule-delete",
    ),
    tool(
        "request_secret",
        ["Ask for", "Asking for", "Asked for", "a secret"],
        "t3-code",
        "secret-request",
    ),
    tool(
        "create_threads",
        ["Create", "Creating", "Created", "T3 threads"],
        "t3-code",
        "thread-create",
    ),
    tool(
        "t3_thread_start",
        ["Start", "Starting", "Started", "a T3 thread"],
        "t3-code",
        "thread-create",
    ),
    tool(
        "t3_thread_list",
        ["List", "Listing", "Listed", "T3 threads"],
        "t3-code",
        "thread-list",
    ),
    tool(
        "t3_thread_read",
        ["Read", "Reading", "Read", "a T3 thread"],
        "t3-code",
        "thread-read",
    ),
    tool(
        "t3_thread_send",
        ["Send", "Sending", "Sent", "to a T3 thread"],
        "t3-code",
        "thread-send",
    ),
    tool(
        "t3_thread_wait",
        ["Wait", "Waiting", "Waited", "for a T3 thread"],
        "t3-code",
        "thread-wait",
    ),
    tool(
        "t3_workflow_stop",
        ["Stop", "Stopping", "Requested a stop for", "a workflow"],
        "t3-code",
        "workflow-stop",
    ),
    tool(
        "t3_background_wait",
        ["Update", "Updating", "Updated", "background waits"],
        "t3-code",
        "background-wait",
    ),
    tool(
        "t3_thread_interrupt",
        [
            "Interrupt",
            "Interrupting",
            "Requested an interrupt of",
            "a T3 thread",
        ],
        "t3-code",
        "thread-interrupt",
    ),
    tool(
        "t3_worktree_handoff",
        [
            "Hand off",
            "Handing off",
            "Handed off",
            "thread to a git worktree",
        ],
        "t3-code",
        "worktree-handoff",
    ),
    tool(
        "t3_worktree_status",
        ["Get", "Getting", "Got", "thread worktree status"],
        "t3-code",
        "worktree-status",
    ),
    tool(
        "preview_status",
        ["Get", "Getting", "Got", "preview browser status"],
        "browser",
        "browser",
    ),
    tool(
        "preview_open",
        ["Open", "Opening", "Opened", "a page in the preview browser"],
        "browser",
        "browser",
    ),
    tool(
        "preview_navigate",
        ["Navigate", "Navigating", "Navigated", "the preview browser"],
        "browser",
        "browser",
    ),
    tool(
        "preview_dialog",
        [
            "Respond",
            "Responding",
            "Responded",
            "to a preview browser dialog",
        ],
        "browser",
        "browser",
    ),
    tool(
        "preview_snapshot",
        [
            "Take a snapshot of",
            "Taking a snapshot of",
            "Took a snapshot of",
            "the preview page",
        ],
        "browser",
        "browser",
    ),
    tool(
        "preview_act",
        ["Use", "Using", "Used", "the preview browser"],
        "browser",
        "browser",
    ),
    tool(
        "preview_click",
        ["Click", "Clicking", "Clicked", "in the preview browser"],
        "browser",
        "browser",
    ),
    tool(
        "preview_press",
        [
            "Press",
            "Pressing",
            "Pressed",
            "a key in the preview browser",
        ],
        "browser",
        "browser",
    ),
    tool(
        "preview_type",
        ["Type", "Typing", "Typed", "in the preview browser"],
        "browser",
        "browser",
    ),
    tool(
        "preview_hover",
        ["Hover", "Hovering", "Hovered", "in the preview browser"],
        "browser",
        "browser",
    ),
    tool(
        "preview_select",
        [
            "Choose",
            "Choosing",
            "Chose",
            "an option in the preview browser",
        ],
        "browser",
        "browser",
    ),
    tool(
        "preview_drag",
        ["Drag", "Dragging", "Dragged", "in the preview browser"],
        "browser",
        "browser",
    ),
    tool(
        "preview_upload",
        [
            "Upload",
            "Uploading",
            "Uploaded",
            "files to the preview browser",
        ],
        "browser",
        "browser",
    ),
    tool(
        "preview_scroll",
        ["Scroll", "Scrolling", "Scrolled", "the preview browser"],
        "browser",
        "browser",
    ),
    tool(
        "preview_resize",
        ["Resize", "Resizing", "Resized", "the preview browser"],
        "browser",
        "browser",
    ),
    tool(
        "preview_evaluate",
        [
            "Evaluate",
            "Evaluating",
            "Evaluated",
            "script in the preview browser",
        ],
        "browser",
        "browser",
    ),
    tool(
        "preview_wait_for",
        ["Wait", "Waiting", "Waited", "for the preview page"],
        "browser",
        "browser",
    ),
    tool(
        "preview_set_appearance",
        ["Set", "Setting", "Set", "preview browser appearance"],
        "browser",
        "browser",
    ),
    tool(
        "preview_recording_start",
        [
            "Start",
            "Starting",
            "Started",
            "recording the preview browser",
        ],
        "browser",
        "browser",
    ),
    tool(
        "preview_recording_stop",
        [
            "Stop",
            "Stopping",
            "Stopped",
            "recording the preview browser",
        ],
        "browser",
        "browser",
    ),
    tool(
        "device_list",
        ["List", "Listing", "Listed", "simulators and emulators"],
        "device",
        "device",
    ),
    tool(
        "device_open",
        ["Open", "Opening", "Opened", "a device in the Device panel"],
        "device",
        "device",
    ),
    tool(
        "device_screenshot",
        [
            "Take a screenshot of",
            "Taking a screenshot of",
            "Took a screenshot of",
            "the device",
        ],
        "device",
        "device",
    ),
    tool(
        "device_close",
        ["Close", "Closing", "Closed", "a device"],
        "device",
        "device",
    ),
    tool(
        "run_scheduled_task_now",
        ["Run", "Running", "Requested a run of", "a scheduled task"],
        "t3-code",
        "schedule-run",
    ),
    tool(
        "t3_queue",
        ["Manage", "Managing", "Managed", "queued messages"],
        "t3-code",
        "queue-edit",
    ),
    tool(
        "t3_pending_request",
        ["Handle", "Handling", "Handled", "pending questions"],
        "t3-code",
        "question-respond",
    ),
    tool(
        "t3_workflow",
        ["Use", "Using", "Used", "workflow runs"],
        "t3-code",
        "thread-send",
    ),
    tool(
        "t3_submit_output",
        ["Submit", "Submitting", "Submitted", "the result"],
        "t3-code",
        "thread-send",
    ),
    tool(
        "t3_queue_list",
        ["List", "Listing", "Listed", "queued messages"],
        "t3-code",
        "queue-list",
    ),
    tool(
        "t3_queue_read",
        ["Read", "Reading", "Read", "a queued message"],
        "t3-code",
        "queue-read",
    ),
    tool(
        "t3_queue_edit",
        ["Edit", "Editing", "Edited", "a queued message"],
        "t3-code",
        "queue-edit",
    ),
    tool(
        "t3_queue_cancel",
        [
            "Cancel",
            "Canceling",
            "Requested cancellation of",
            "a queued run",
        ],
        "t3-code",
        "queue-cancel",
    ),
    tool(
        "t3_queue_reorder",
        ["Reorder", "Reordering", "Reordered", "a queued run"],
        "t3-code",
        "queue-reorder",
    ),
    tool(
        "t3_queue_promote_to_steer",
        [
            "Steer with",
            "Steering with",
            "Requested steering with",
            "a queued message",
        ],
        "t3-code",
        "queue-steer",
    ),
    tool(
        "t3_pending_request_list",
        ["List", "Listing", "Listed", "pending questions"],
        "t3-code",
        "question-list",
    ),
    tool(
        "t3_pending_request_read",
        ["Read", "Reading", "Read", "pending questions"],
        "t3-code",
        "question-read",
    ),
    tool(
        "t3_pending_request_respond",
        ["Answer", "Answering", "Answered", "pending questions"],
        "t3-code",
        "question-respond",
    ),
    tool(
        "t3_thread_configuration",
        ["Read", "Reading", "Read", "thread configuration"],
        "t3-code",
        "thread-configuration",
    ),
    tool(
        "t3_thread_configure",
        ["Use", "Using", "Used", "thread model settings"],
        "t3-code",
        "thread-configure",
    ),
    tool(
        "t3_thread_transfer",
        ["Use", "Using", "Used", "thread transfers"],
        "t3-code",
        "thread-fork",
    ),
    tool(
        "t3_thread_fork",
        ["Fork", "Forking", "Requested a fork of", "this thread"],
        "t3-code",
        "thread-fork",
    ),
    tool(
        "t3_thread_merge_back",
        ["Merge", "Merging", "Requested a merge of", "thread context"],
        "t3-code",
        "thread-merge",
    ),
    tool(
        "t3_thread_search",
        ["Search", "Searching", "Searched", "thread content"],
        "t3-code",
        "thread-search",
    ),
    tool(
        "t3_thread_transfers",
        ["Read", "Reading", "Read", "thread transfers"],
        "t3-code",
        "thread-transfers",
    ),
    tool(
        "t3_thread_organize",
        ["Organize", "Organizing", "Organized", "a thread"],
        "t3-code",
        "thread-organize",
    ),
    tool(
        "t3_thread_update",
        ["Update", "Updating", "Updated", "T3 thread metadata"],
        "t3-code",
        "thread-update",
    ),
    tool(
        "t3_worktree_list",
        ["List", "Listing", "Listed", "workspace branches"],
        "t3-code",
        "worktree-list",
    ),
    tool(
        "t3_preview_list",
        ["List", "Listing", "Listed", "preview tabs"],
        "browser",
        "browser",
    ),
    tool(
        "t3_preview_close",
        ["Close", "Closing", "Closed", "a preview tab"],
        "browser",
        "browser",
    ),
    tool(
        "t3_environment_read",
        ["Read", "Reading", "Read", "environment preferences"],
        "t3-code",
        "environment-read",
    ),
    tool(
        "t3_thread_handoff",
        [
            "Ask",
            "Asking",
            "Asked",
            "to move this thread to another environment",
        ],
        "t3-code",
        "thread-update",
    ),
    tool(
        "t3_environment_links",
        ["List", "Listing", "Listed", "linked environments"],
        "t3-code",
        "environment-links",
    ),
    tool(
        "t3_environment_link",
        [
            "Ask to link",
            "Asking to link",
            "Asked to link",
            "an environment",
        ],
        "t3-code",
        "environment-link",
    ),
    tool(
        "t3_environment_unlink",
        ["Forget", "Forgetting", "Forgot", "a linked environment"],
        "t3-code",
        "environment-unlink",
    ),
    tool(
        "t3_environment_preferences_update",
        ["Update", "Updating", "Updated", "environment preferences"],
        "t3-code",
        "environment-update",
    ),
    tool(
        "t3_theme_read",
        ["Read", "Reading", "Read", "themes"],
        "t3-code",
        "theme-read",
    ),
    tool(
        "t3_theme_set",
        ["Set", "Setting", "Set", "the theme"],
        "t3-code",
        "theme-set",
    ),
    tool(
        "t3_mcp_servers_read",
        ["List", "Listing", "Listed", "MCP servers"],
        "t3-code",
        "mcp-server-list",
    ),
    tool(
        "t3_mcp_server_update",
        ["Set up", "Setting up", "Set up", "an MCP server"],
        "t3-code",
        "mcp-server-update",
    ),
    tool(
        "t3_thread_launch",
        ["Launch", "Launching", "Launched", "a project thread"],
        "t3-code",
        "thread-create",
    ),
    tool(
        "t3_thread_import",
        [
            "Import",
            "Importing",
            "Imported",
            "a thread from another environment",
        ],
        "t3-code",
        "thread-create",
    ),
    tool(
        "t3_project_list",
        ["List", "Listing", "Listed", "projects"],
        "t3-code",
        "project-list",
    ),
    tool(
        "t3_project_open_coordinator",
        ["Open", "Opening", "Opened", "a project coordinator"],
        "t3-code",
        "project-read",
    ),
    tool(
        "t3_project_read",
        ["Read", "Reading", "Read", "a project"],
        "t3-code",
        "project-read",
    ),
    tool(
        "t3_project_create",
        ["Register", "Registering", "Registered", "a project"],
        "t3-code",
        "project-create",
    ),
    tool(
        "t3_project_update",
        ["Update", "Updating", "Updated", "a project"],
        "t3-code",
        "project-update",
    ),
    tool(
        "t3_project_delete",
        ["Delete", "Deleting", "Deleted", "a project"],
        "t3-code",
        "project-delete",
    ),
    tool(
        "t3_project_clone",
        ["Clone", "Cloning", "Cloned", "a repository"],
        "t3-code",
        "project-clone",
    ),
    tool(
        "t3_attachment_prepare_upload",
        ["Prepare", "Preparing", "Prepared", "an attachment upload"],
        "t3-code",
        "attachment-prepare",
    ),
    tool(
        "t3_attachment_discard",
        ["Discard", "Discarding", "Discarded", "a pending attachment"],
        "t3-code",
        "attachment-discard",
    ),
    tool(
        "t3_thread_send_attachments",
        ["Send", "Sending", "Sent", "attachments"],
        "t3-code",
        "attachment-send",
    ),
    tool(
        "html_preview",
        ["Preview", "Previewing", "Previewed", "an HTML page"],
        "t3-code",
        "html-preview",
    ),
    tool(
        "html_render",
        ["Render", "Rendering", "Rendered", "an HTML page"],
        "t3-code",
        "html-render",
    ),
    tool(
        "send_to_user",
        ["Send", "Sending", "Sent", "a message"],
        "t3-code",
        "send-to-user",
    ),
];

/// Summary action, then the completed and attempted sentences for one call and for `{n}` calls.
pub static SUMMARIES: &[(&str, [&str; 4])] = &[
    (
        "link-pr",
        [
            "Linked 1 pull request",
            "Linked {n} pull requests",
            "Tried to link 1 pull request",
            "Tried to link {n} pull requests",
        ],
    ),
    (
        "unlink-pr",
        [
            "Unlinked 1 pull request",
            "Unlinked {n} pull requests",
            "Tried to unlink 1 pull request",
            "Tried to unlink {n} pull requests",
        ],
    ),
    (
        "list-prs",
        [
            "Checked linked pull requests",
            "Checked linked pull requests {n} times",
            "Tried to check linked pull requests",
            "Tried to check linked pull requests {n} times",
        ],
    ),
    (
        "watch-pr",
        [
            "Watching 1 pull request",
            "Watching {n} pull requests",
            "Tried to watch 1 pull request",
            "Tried to watch {n} pull requests",
        ],
    ),
    (
        "unwatch-pr",
        [
            "Stopped watching 1 pull request",
            "Stopped watching {n} pull requests",
            "Tried to stop watching 1 pull request",
            "Tried to stop watching {n} pull requests",
        ],
    ),
    (
        "write-pr-guides",
        [
            "Started writing review guides",
            "Started writing review guides {n} times",
            "Tried to start writing review guides",
            "Tried to start writing review guides {n} times",
        ],
    ),
    (
        "read-pr-guide",
        [
            "Read 1 review guide",
            "Read {n} review guides",
            "Tried to read 1 review guide",
            "Tried to read {n} review guides",
        ],
    ),
    (
        "list-issues",
        [
            "Listed issues 1 time",
            "Listed issues {n} times",
            "Tried to list issues 1 time",
            "Tried to list issues {n} times",
        ],
    ),
    (
        "read-issue",
        [
            "Read 1 issue",
            "Read {n} issues",
            "Tried to read 1 issue",
            "Tried to read {n} issues",
        ],
    ),
    (
        "create-issue",
        [
            "Filed 1 issue",
            "Filed {n} issues",
            "Tried to file 1 issue",
            "Tried to file {n} issues",
        ],
    ),
    (
        "comment-issue",
        [
            "Commented on 1 issue",
            "Commented on {n} issues",
            "Tried to comment on 1 issue",
            "Tried to comment on {n} issues",
        ],
    ),
    (
        "set-issue-state",
        [
            "Changed the state of 1 issue",
            "Changed the state of {n} issues",
            "Tried to change the state of 1 issue",
            "Tried to change the state of {n} issues",
        ],
    ),
    (
        "link-issue",
        [
            "Linked 1 issue",
            "Linked {n} issues",
            "Tried to link 1 issue",
            "Tried to link {n} issues",
        ],
    ),
    (
        "unlink-issue",
        [
            "Unlinked 1 issue",
            "Unlinked {n} issues",
            "Tried to unlink 1 issue",
            "Tried to unlink {n} issues",
        ],
    ),
    (
        "list-thread-issues",
        [
            "Checked linked issues",
            "Checked linked issues {n} times",
            "Tried to check linked issues",
            "Tried to check linked issues {n} times",
        ],
    ),
    (
        "read-pr",
        [
            "Read 1 pull request",
            "Read {n} pull requests",
            "Tried to read 1 pull request",
            "Tried to read {n} pull requests",
        ],
    ),
    (
        "list-repo-prs",
        [
            "Listed pull requests 1 time",
            "Listed pull requests {n} times",
            "Tried to list pull requests 1 time",
            "Tried to list pull requests {n} times",
        ],
    ),
    (
        "create-pr",
        [
            "Opened 1 pull request",
            "Opened {n} pull requests",
            "Tried to open 1 pull request",
            "Tried to open {n} pull requests",
        ],
    ),
    (
        "update-pr",
        [
            "Updated 1 pull request",
            "Updated {n} pull requests",
            "Tried to update 1 pull request",
            "Tried to update {n} pull requests",
        ],
    ),
    (
        "respond-pr",
        [
            "Responded on pull requests 1 time",
            "Responded on pull requests {n} times",
            "Tried to respond on pull requests 1 time",
            "Tried to respond on pull requests {n} times",
        ],
    ),
    (
        "review-pr",
        [
            "Reviewed 1 pull request",
            "Reviewed {n} pull requests",
            "Tried to review 1 pull request",
            "Tried to review {n} pull requests",
        ],
    ),
    (
        "ci-logs",
        [
            "Read CI logs 1 time",
            "Read CI logs {n} times",
            "Tried to read CI logs 1 time",
            "Tried to read CI logs {n} times",
        ],
    ),
    (
        "ci-rerun",
        [
            "Re-ran CI 1 time",
            "Re-ran CI {n} times",
            "Tried to re-run CI 1 time",
            "Tried to re-run CI {n} times",
        ],
    ),
    (
        "merge-pr",
        [
            "Merged 1 pull request",
            "Merged {n} pull requests",
            "Tried to merge 1 pull request",
            "Tried to merge {n} pull requests",
        ],
    ),
    (
        "capabilities",
        [
            "Checked orchestration capabilities 1 time",
            "Checked orchestration capabilities {n} times",
            "Tried to check orchestration capabilities 1 time",
            "Tried to check orchestration capabilities {n} times",
        ],
    ),
    (
        "delegate",
        [
            "Delegated 1 task",
            "Delegated {n} tasks",
            "Tried to delegate 1 task",
            "Tried to delegate {n} tasks",
        ],
    ),
    (
        "task-status",
        [
            "Checked task status 1 time",
            "Checked task status {n} times",
            "Tried to check task status 1 time",
            "Tried to check task status {n} times",
        ],
    ),
    (
        "task-cancel",
        [
            "Requested cancellation of 1 task",
            "Requested cancellation of {n} tasks",
            "Tried to cancel 1 task",
            "Tried to cancel {n} tasks",
        ],
    ),
    (
        "schedule-create",
        [
            "Scheduled 1 task",
            "Scheduled {n} tasks",
            "Tried to schedule 1 task",
            "Tried to schedule {n} tasks",
        ],
    ),
    (
        "schedule-list",
        [
            "Listed scheduled tasks 1 time",
            "Listed scheduled tasks {n} times",
            "Tried to list scheduled tasks 1 time",
            "Tried to list scheduled tasks {n} times",
        ],
    ),
    (
        "schedule-update",
        [
            "Updated 1 scheduled task",
            "Updated {n} scheduled tasks",
            "Tried to update 1 scheduled task",
            "Tried to update {n} scheduled tasks",
        ],
    ),
    (
        "schedule-delete",
        [
            "Requested deletion of 1 scheduled task",
            "Requested deletion of {n} scheduled tasks",
            "Tried to delete 1 scheduled task",
            "Tried to delete {n} scheduled tasks",
        ],
    ),
    (
        "secret-request",
        [
            "Asked for 1 secret",
            "Asked for {n} secrets",
            "Tried to ask for 1 secret",
            "Tried to ask for {n} secrets",
        ],
    ),
    (
        "thread-create",
        [
            "Requested thread creation 1 time",
            "Requested thread creation {n} times",
            "Requested thread creation 1 time",
            "Requested thread creation {n} times",
        ],
    ),
    (
        "thread-list",
        [
            "Listed threads 1 time",
            "Listed threads {n} times",
            "Tried to list threads 1 time",
            "Tried to list threads {n} times",
        ],
    ),
    (
        "thread-read",
        [
            "Read threads 1 time",
            "Read threads {n} times",
            "Tried to read threads 1 time",
            "Tried to read threads {n} times",
        ],
    ),
    (
        "thread-send",
        [
            "Sent 1 message",
            "Sent {n} messages",
            "Tried to send 1 message",
            "Tried to send {n} messages",
        ],
    ),
    (
        "thread-wait",
        [
            "Waited on threads 1 time",
            "Waited on threads {n} times",
            "Tried to wait on threads 1 time",
            "Tried to wait on threads {n} times",
        ],
    ),
    (
        "workflow-stop",
        [
            "Requested stops for 1 workflow",
            "Requested stops for {n} workflows",
            "Tried to stop 1 workflow",
            "Tried to stop {n} workflows",
        ],
    ),
    (
        "background-wait",
        [
            "Updated background waits 1 time",
            "Updated background waits {n} times",
            "Tried to update background waits 1 time",
            "Tried to update background waits {n} times",
        ],
    ),
    (
        "thread-interrupt",
        [
            "Requested interrupts for 1 thread",
            "Requested interrupts for {n} threads",
            "Tried to interrupt 1 thread",
            "Tried to interrupt {n} threads",
        ],
    ),
    (
        "worktree-handoff",
        [
            "Handed off to 1 worktree",
            "Handed off to {n} worktrees",
            "Tried to hand off to 1 worktree",
            "Tried to hand off to {n} worktrees",
        ],
    ),
    (
        "worktree-status",
        [
            "Checked worktree status 1 time",
            "Checked worktree status {n} times",
            "Tried to check worktree status 1 time",
            "Tried to check worktree status {n} times",
        ],
    ),
    (
        "browser",
        [
            "Used browser 1 time",
            "Used browser {n} times",
            "Tried to use browser 1 time",
            "Tried to use browser {n} times",
        ],
    ),
    (
        "device",
        [
            "Used device controls 1 time",
            "Used device controls {n} times",
            "Tried to use device controls 1 time",
            "Tried to use device controls {n} times",
        ],
    ),
    (
        "schedule-run",
        [
            "Requested 1 scheduled task run",
            "Requested {n} scheduled task runs",
            "Tried to request 1 scheduled task run",
            "Tried to request {n} scheduled task runs",
        ],
    ),
    (
        "queue-edit",
        [
            "Edited 1 queued message",
            "Edited {n} queued messages",
            "Tried to edit 1 queued message",
            "Tried to edit {n} queued messages",
        ],
    ),
    (
        "question-respond",
        [
            "Answered 1 pending question request",
            "Answered {n} pending question requests",
            "Tried to answer 1 pending question request",
            "Tried to answer {n} pending question requests",
        ],
    ),
    (
        "queue-list",
        [
            "Listed queued messages 1 time",
            "Listed queued messages {n} times",
            "Tried to list queued messages 1 time",
            "Tried to list queued messages {n} times",
        ],
    ),
    (
        "queue-read",
        [
            "Read 1 queued message",
            "Read {n} queued messages",
            "Tried to read 1 queued message",
            "Tried to read {n} queued messages",
        ],
    ),
    (
        "queue-cancel",
        [
            "Requested cancellation of 1 queued run",
            "Requested cancellation of {n} queued runs",
            "Tried to cancel 1 queued run",
            "Tried to cancel {n} queued runs",
        ],
    ),
    (
        "queue-reorder",
        [
            "Reordered 1 queued run",
            "Reordered {n} queued runs",
            "Tried to reorder 1 queued run",
            "Tried to reorder {n} queued runs",
        ],
    ),
    (
        "queue-steer",
        [
            "Requested steering with 1 queued message",
            "Requested steering with {n} queued messages",
            "Tried to steer with 1 queued message",
            "Tried to steer with {n} queued messages",
        ],
    ),
    (
        "question-list",
        [
            "Listed pending questions 1 time",
            "Listed pending questions {n} times",
            "Tried to list pending questions 1 time",
            "Tried to list pending questions {n} times",
        ],
    ),
    (
        "question-read",
        [
            "Read 1 pending question request",
            "Read {n} pending question requests",
            "Tried to read 1 pending question request",
            "Tried to read {n} pending question requests",
        ],
    ),
    (
        "thread-configuration",
        [
            "Checked thread configuration 1 time",
            "Checked thread configuration {n} times",
            "Tried to check thread configuration 1 time",
            "Tried to check thread configuration {n} times",
        ],
    ),
    (
        "thread-configure",
        [
            "Set thread model 1 time",
            "Set thread model {n} times",
            "Tried to set thread model 1 time",
            "Tried to set thread model {n} times",
        ],
    ),
    (
        "thread-fork",
        [
            "Requested 1 thread fork",
            "Requested {n} thread forks",
            "Tried to request 1 thread fork",
            "Tried to request {n} thread forks",
        ],
    ),
    (
        "thread-merge",
        [
            "Requested 1 context merge",
            "Requested {n} context merges",
            "Tried to request 1 context merge",
            "Tried to request {n} context merges",
        ],
    ),
    (
        "thread-search",
        [
            "Searched threads 1 time",
            "Searched threads {n} times",
            "Tried to search threads 1 time",
            "Tried to search threads {n} times",
        ],
    ),
    (
        "thread-transfers",
        [
            "Checked thread transfers 1 time",
            "Checked thread transfers {n} times",
            "Tried to check thread transfers 1 time",
            "Tried to check thread transfers {n} times",
        ],
    ),
    (
        "thread-organize",
        [
            "Organized threads 1 time",
            "Organized threads {n} times",
            "Tried to organize threads 1 time",
            "Tried to organize threads {n} times",
        ],
    ),
    (
        "thread-update",
        [
            "Updated 1 thread",
            "Updated {n} threads",
            "Tried to update 1 thread",
            "Tried to update {n} threads",
        ],
    ),
    (
        "worktree-list",
        [
            "Listed workspace branches 1 time",
            "Listed workspace branches {n} times",
            "Tried to list workspace branches 1 time",
            "Tried to list workspace branches {n} times",
        ],
    ),
    (
        "environment-read",
        [
            "Checked environment preferences 1 time",
            "Checked environment preferences {n} times",
            "Tried to check environment preferences 1 time",
            "Tried to check environment preferences {n} times",
        ],
    ),
    (
        "environment-links",
        [
            "Listed linked environments 1 time",
            "Listed linked environments {n} times",
            "Tried to list linked environments 1 time",
            "Tried to list linked environments {n} times",
        ],
    ),
    (
        "environment-link",
        [
            "Asked to link 1 environment",
            "Asked to link {n} environments",
            "Tried to ask to link 1 environment",
            "Tried to ask to link {n} environments",
        ],
    ),
    (
        "environment-unlink",
        [
            "Forgot 1 linked environment",
            "Forgot {n} linked environments",
            "Tried to forget 1 linked environment",
            "Tried to forget {n} linked environments",
        ],
    ),
    (
        "environment-update",
        [
            "Updated environment preferences 1 time",
            "Updated environment preferences {n} times",
            "Tried to update environment preferences 1 time",
            "Tried to update environment preferences {n} times",
        ],
    ),
    (
        "theme-read",
        [
            "Checked themes 1 time",
            "Checked themes {n} times",
            "Tried to check themes 1 time",
            "Tried to check themes {n} times",
        ],
    ),
    (
        "theme-set",
        [
            "Set the theme 1 time",
            "Set the theme {n} times",
            "Tried to set the theme 1 time",
            "Tried to set the theme {n} times",
        ],
    ),
    (
        "mcp-server-list",
        [
            "Checked MCP servers 1 time",
            "Checked MCP servers {n} times",
            "Tried to check MCP servers 1 time",
            "Tried to check MCP servers {n} times",
        ],
    ),
    (
        "mcp-server-update",
        [
            "Set up 1 MCP server",
            "Set up {n} MCP servers",
            "Tried to set up 1 MCP server",
            "Tried to set up {n} MCP servers",
        ],
    ),
    (
        "project-list",
        [
            "Listed projects 1 time",
            "Listed projects {n} times",
            "Tried to list projects 1 time",
            "Tried to list projects {n} times",
        ],
    ),
    (
        "project-read",
        [
            "Read 1 project",
            "Read {n} projects",
            "Tried to read 1 project",
            "Tried to read {n} projects",
        ],
    ),
    (
        "project-create",
        [
            "Registered 1 project",
            "Registered {n} projects",
            "Tried to register 1 project",
            "Tried to register {n} projects",
        ],
    ),
    (
        "project-update",
        [
            "Updated 1 project",
            "Updated {n} projects",
            "Tried to update 1 project",
            "Tried to update {n} projects",
        ],
    ),
    (
        "project-delete",
        [
            "Deleted 1 project",
            "Deleted {n} projects",
            "Tried to delete 1 project",
            "Tried to delete {n} projects",
        ],
    ),
    (
        "project-clone",
        [
            "Cloned 1 repository",
            "Cloned {n} repositories",
            "Tried to clone 1 repository",
            "Tried to clone {n} repositories",
        ],
    ),
    (
        "attachment-prepare",
        [
            "Prepared 1 attachment upload",
            "Prepared {n} attachment uploads",
            "Tried to prepare 1 attachment upload",
            "Tried to prepare {n} attachment uploads",
        ],
    ),
    (
        "attachment-discard",
        [
            "Discarded 1 pending attachment",
            "Discarded {n} pending attachments",
            "Tried to discard 1 pending attachment",
            "Tried to discard {n} pending attachments",
        ],
    ),
    (
        "attachment-send",
        [
            "Sent attachments 1 time",
            "Sent attachments {n} times",
            "Tried to send attachments 1 time",
            "Tried to send attachments {n} times",
        ],
    ),
    (
        "html-preview",
        [
            "Previewed 1 HTML page",
            "Previewed {n} HTML pages",
            "Tried to preview 1 HTML page",
            "Tried to preview {n} HTML pages",
        ],
    ),
    (
        "html-render",
        [
            "Rendered 1 HTML page",
            "Rendered {n} HTML pages",
            "Tried to render 1 HTML page",
            "Tried to render {n} HTML pages",
        ],
    ),
    (
        "send-to-user",
        [
            "Sent 1 message",
            "Sent {n} messages",
            "Tried to send 1 message",
            "Tried to send {n} messages",
        ],
    ),
    (
        "mcp-server-remove",
        [
            "Removed 1 MCP server",
            "Removed {n} MCP servers",
            "Tried to remove 1 MCP server",
            "Tried to remove {n} MCP servers",
        ],
    ),
    (
        "search-repo-prs",
        [
            "Searched pull requests",
            "Searched pull requests {n} times",
            "Tried to search pull requests",
            "Tried to search pull requests {n} times",
        ],
    ),
];

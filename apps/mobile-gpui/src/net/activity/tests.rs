use super::*;
use serde_json::json;

fn read(mut item: Value, status: &str) -> Activity {
    item["id"] = "a".into();
    item["status"] = status.into();
    Activity::read(&item).unwrap()
}

#[test]
fn rows_use_the_work_log_copy() {
    let command = json!({"type":"command_execution","input":"zsh -lc 'cd x && vp test'"});
    for (item, status, row, solo, live) in [
        (
            command.clone(),
            "completed",
            "cd x && vp test",
            "cd x && vp test",
            "Running vp",
        ),
        (
            command,
            "running",
            "cd x && vp test",
            "cd x && vp test",
            "Running vp",
        ),
        (
            json!({"type":"command_execution","input":""}),
            "failed",
            "Failed command",
            "Failed command",
            "Failed command",
        ),
        (
            json!({"type":"dynamic_tool","toolName":"Read","input":{"file_path":"/a.rs"}}),
            "completed",
            "Read /a.rs",
            "Read /a.rs",
            "Read /a.rs",
        ),
        (
            json!({"type":"dynamic_tool","toolName":"Grep","input":{"pattern":"fold","path":"/src/app"}}),
            "completed",
            "Searched fold in app",
            "Searched fold in app",
            "Searched fold in app",
        ),
        (
            json!({"type":"dynamic_tool","toolName":"mcp__t3-code__device_open","input":{}}),
            "running",
            "Opening a device in the Device panel",
            "Opening a device in the Device panel",
            "Opening a device in the Device panel",
        ),
        (
            json!({"type":"dynamic_tool","toolName":"link_pull_request","input":{"url":"https://github.com/a/b/pull/7"}}),
            "completed",
            "Linked PR #7",
            "Linked PR #7",
            "Linking PR #7",
        ),
        (
            json!({"type":"dynamic_tool","toolName":"js","input":{"code":"sky.click()"}}),
            "completed",
            "Computer use",
            "Computer use",
            "Computer use",
        ),
        (
            json!({"type":"reasoning","text":"**Check** the plan. Then go."}),
            "completed",
            "**Check** the plan. Then go.",
            "Check the plan.",
            "Check the plan.",
        ),
        (
            json!({"type":"reasoning","text":""}),
            "running",
            "Thinking",
            "Thought",
            "Thinking",
        ),
        (
            json!({"type":"file_change","fileName":"a.rs"}),
            "completed",
            "a.rs",
            "Changed a.rs",
            "a.rs",
        ),
        (
            json!({"type":"approval_request","prompt":"cargo test"}),
            "waiting",
            "cargo test",
            "Approval requested",
            "cargo test",
        ),
        (
            json!({"type":"subagent","title":"Subagent: /root/x/deep_review"}),
            "running",
            "Deep Review",
            "Deep Review",
            "Deep Review",
        ),
        (
            json!({"type":"compaction","beforeTokenCount":128_000,"afterTokenCount":1200}),
            "completed",
            "Context compacted 128K → 1.20K tokens",
            "Context compacted 128K → 1.20K tokens",
            "Context compacted 128K → 1.20K tokens",
        ),
    ] {
        let a = read(item.clone(), status);
        assert_eq!(
            (a.row.as_str(), a.solo.as_str(), a.live.as_str()),
            (row, solo, live),
            "{item}"
        );
    }
}

#[test]
fn failures_come_from_exit_codes_before_output_text() {
    for (item, failed) in [
        (
            json!({"type":"command_execution","output":"file not found"}),
            true,
        ),
        (
            json!({"type":"command_execution","output":"file not found","exitCode":0}),
            false,
        ),
        (
            json!({"type":"command_execution","outputIndicatesFailure":true}),
            true,
        ),
        (
            json!({"type":"dynamic_tool","toolName":"x","output":{"isError":true}}),
            true,
        ),
        (
            json!({"type":"dynamic_tool","toolName":"task_status","output":{"content":[{"type":"text","text":"{\"_tag\":\"NotFoundError\"}"}]}}),
            true,
        ),
        (
            json!({"type":"dynamic_tool","toolName":"task_status","output":"no such file"}),
            false,
        ),
    ] {
        assert_eq!(read(item.clone(), "completed").failed, failed, "{item}");
    }
}

#[test]
fn hidden_items_and_question_answers() {
    for item in [
        json!({"type":"command_execution","input":"Preparing workspace","status":"completed"}),
        json!({"type":"error","status":"cancelled","failure":{"code":"workspace_preparation_failed"}}),
        json!({"type":"todo_list","status":"completed"}),
        json!({"type":"user_message","status":"completed"}),
    ] {
        assert_eq!(Activity::read(&item), None);
    }
    let a = read(
        json!({"type":"user_input_request","questions":[
            {"id":"q1","question":"Which?","options":[{"label":"Yes","value":"y"}]},
            {"id":"q2","question":"Why?"}],
            "questionAnswer":{"answers":{"q1":["y","other"],"q2":{"answers":["so\nit works"]}},
                "attachmentsByQuestionId":{"q2":[{"name":"a.png"}]}}}),
        "completed",
    );
    assert_eq!(a.label, "Input requested");
    assert_eq!(a.preview, "Yes, other · so it works");
    assert_eq!(a.answers.len(), 2);
    assert_eq!(a.answers[1].files, ["a.png"]);
}

#[test]
fn outputs_read_as_text() {
    for (output, text) in [
        (
            json!({"content":[{"type":"text","text":"done"}],"isError":false}),
            "done",
        ),
        (
            json!([{"type":"text","text":"a"},{"type":"image"}]),
            "a\n[image]",
        ),
        (json!("{\"a\":1}"), "{\n  \"a\": 1\n}"),
        (json!({}), ""),
    ] {
        assert_eq!(tools::output(&output), text);
    }
    assert_eq!(
        tools::file_results(&json!({"results":[
            {"fileName":"a","line":1,"preview":"x"},{"fileName":"b","line":2,"column":3,"preview":"y"},{"fileName":"a","line":4,"preview":"z"}]})),
        "a\n1: x\n4: z\n\nb\n2:3: y"
    );
}

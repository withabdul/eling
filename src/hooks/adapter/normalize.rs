use serde_json::{json, Value};

use super::super::{CommonHookInput, PostToolUseInput, SystemMessageStep, ToolCallPayload};

pub(in crate::hooks) fn parse_stdin_value(raw: &str) -> Value {
    match serde_json::from_str::<Value>(raw) {
        Ok(val) => val,
        Err(err) => {
            eprintln!("eling warning: invalid hook JSON payload ({err}), using defaults");
            json!({})
        }
    }
}

pub(in crate::hooks) fn normalize_common_input(payload: &Value) -> CommonHookInput {
    let conversation_id = first_str(
        payload,
        &[
            "conversation_id",
            "conversationId",
            "session_id",
            "sessionId",
            "task_id",
            "taskId",
            "generation_id",
        ],
    )
    .map(ToString::to_string);

    let workspace_paths = extract_string_array(
        payload,
        &["workspacePaths", "workspace_paths", "workspace_roots"],
    );

    let cwd = first_str(payload, &["cwd", "working_directory", "workingDirectory"])
        .map(ToString::to_string);

    let transcript_path =
        first_str(payload, &["transcriptPath", "transcript_path"]).map(ToString::to_string);

    let last_user_input = first_str(
        payload,
        &[
            "lastUserInput",
            "last_user_input",
            "prompt",
            "user_prompt",
            "query",
            "input",
        ],
    )
    .map(ToString::to_string);

    let hook_event_name =
        first_str(payload, &["hookEventName", "hook_event_name"]).map(ToString::to_string);

    CommonHookInput {
        conversation_id,
        workspace_paths,
        transcript_path,
        artifact_directory_path: None,
        model_name: first_str(payload, &["modelName", "model"]).map(ToString::to_string),
        last_user_input,
        hook_event_name,
        cwd,
    }
}

pub(in crate::hooks) fn normalize_post_tool_use(
    payload: &Value,
    common: CommonHookInput,
) -> PostToolUseInput {
    let tool_name = payload
        .get("toolCall")
        .and_then(|t| t.get("name"))
        .and_then(Value::as_str)
        .or_else(|| first_str(payload, &["tool_name", "toolName"]))
        .map(ToString::to_string)
        .or_else(|| {
            if first_str(payload, &["command", "cmd"]).is_some() {
                Some("shell".to_string())
            } else {
                None
            }
        });

    let tool_id = payload
        .get("toolCall")
        .and_then(|t| t.get("id"))
        .and_then(Value::as_str)
        .or_else(|| first_str(payload, &["tool_use_id", "toolUseId", "call_id", "callId"]))
        .map(ToString::to_string);

    let tool_args = payload
        .get("toolCall")
        .and_then(|t| t.get("args"))
        .cloned()
        .or_else(|| payload.get("tool_input").cloned())
        .or_else(|| payload.get("toolInput").cloned())
        .or_else(|| payload.get("args").cloned())
        .or_else(|| first_str(payload, &["command", "cmd"]).map(|cmd| json!({ "command": cmd })));

    let error = extract_tool_error(payload);

    let tool_call = tool_name.map(|name| ToolCallPayload {
        id: tool_id,
        name: Some(name),
        args: tool_args,
    });

    PostToolUseInput {
        common,
        tool_call,
        step_idx: payload
            .get("stepIdx")
            .or_else(|| payload.get("step_idx"))
            .and_then(Value::as_u64),
        error,
    }
}

fn extract_nonzero_exit_summary(obj: &Value) -> Option<String> {
    let code = obj
        .get("exit_code")
        .or_else(|| obj.get("exitCode"))
        .and_then(Value::as_i64)?;
    if code == 0 {
        return None;
    }
    let output = first_str(obj, &["output", "stdout"]).unwrap_or("");
    let summary = if output.trim().is_empty() {
        format!("command exited with status {code}")
    } else {
        format!("exit {code}: {}", output.trim())
    };
    Some(summary)
}

fn extract_tool_error(payload: &Value) -> Option<String> {
    if let Some(err) = first_str(payload, &["error", "error_message", "stderr"]) {
        if !err.trim().is_empty() {
            return Some(err.trim().to_string());
        }
    }
    if let Some(resp) = payload
        .get("tool_response")
        .or_else(|| payload.get("result"))
    {
        if let Some(err) = first_str(resp, &["error", "stderr"]) {
            if !err.trim().is_empty() {
                return Some(err.trim().to_string());
            }
        }
        if let Some(summary) = extract_nonzero_exit_summary(resp) {
            return Some(summary);
        }
    }
    extract_nonzero_exit_summary(payload)
}

pub(in crate::hooks) fn join_injected_messages(steps: &[SystemMessageStep]) -> String {
    steps
        .iter()
        .map(|s| s.system_message.system_message.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub(in crate::hooks) fn first_str<'a>(val: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(s) = val.get(*key).and_then(Value::as_str) {
            if !s.trim().is_empty() {
                return Some(s);
            }
        }
    }
    None
}

fn extract_string_array(val: &Value, keys: &[&str]) -> Option<Vec<String>> {
    for key in keys {
        if let Some(arr) = val.get(*key).and_then(Value::as_array) {
            let items: Vec<String> = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
            if !items.is_empty() {
                return Some(items);
            }
        }
    }
    None
}

from __future__ import annotations

import json
import logging
import os
import subprocess
import threading
from typing import Any, Callable

try:
    from agent.memory_provider import spawn_context_thread as _hermes_spawn_context_thread
except ImportError:
    _hermes_spawn_context_thread = None

FALLBACK_TOOL_SCHEMAS: list[dict[str, Any]] = [
    {
        "name": "eling_recall",
        "description": "Search local centralized eling memory using hybrid lexical and semantic recall.",
        "parameters": {
            "type": "object",
            "properties": {
                "query": {"type": "string", "description": "Natural-language memory query"},
                "limit": {"type": "integer", "description": "Maximum memory items to return"},
                "all_projects": {"type": "boolean", "description": "Search across all projects in the active space"},
            },
            "required": ["query"],
        },
    },
    {
        "name": "eling_grep",
        "description": "Exact substring search across raw eling memory events, errors, and code symbols.",
        "parameters": {
            "type": "object",
            "properties": {
                "pattern": {"type": "string", "description": "Exact text or symbol to match"},
                "limit": {"type": "integer", "description": "Maximum matching records"},
                "case_sensitive": {"type": "boolean", "description": "Enable case-sensitive matching"},
                "all_projects": {"type": "boolean", "description": "Search across all projects in the active space"},
            },
            "required": ["pattern"],
        },
    },
    {
        "name": "eling_remember",
        "description": "Persist a standing rule, user preference, or verified semantic fact into eling memory.",
        "parameters": {
            "type": "object",
            "properties": {
                "content": {"type": "string", "description": "Fact, preference, or standing rule to remember"},
                "item_type": {
                    "type": "string",
                    "enum": ["standing_rule", "preference", "semantic_fact"],
                    "description": "Category for the memory item",
                },
            },
            "required": ["content"],
        },
    },
    {
        "name": "eling_forget",
        "description": "Permanently scrub matching memories and events from eling.",
        "parameters": {
            "type": "object",
            "properties": {
                "query": {"type": "string", "description": "Text or topic to forget and erase"},
            },
            "required": ["query"],
        },
    },
]

TOOL_SYSTEM_NOTE = (
    "Eling memory tools are enabled: use eling_recall for historical decisions, "
    "eling_grep for exact logs or symbols, eling_remember to store standing rules or facts, "
    "and eling_forget to erase memory."
)


def spawn_daemon_thread(target: Callable[[], None], name: str) -> threading.Thread:
    if _hermes_spawn_context_thread is not None:
        return _hermes_spawn_context_thread(target, name=name)
    return threading.Thread(target=target, name=name, daemon=True)


def extract_text(content: Any) -> str:
    if content is None:
        return ""
    if isinstance(content, str):
        return content.strip()
    if isinstance(content, list):
        parts: list[str] = []
        for part in content:
            if isinstance(part, str) and part.strip():
                parts.append(part.strip())
            elif isinstance(part, dict):
                text = part.get("text") or part.get("content")
                if isinstance(text, str) and text.strip():
                    parts.append(text.strip())
        return "\n".join(parts).strip()
    return str(content).strip()


def extract_turns(messages: Any) -> list[dict[str, Any]]:
    if not isinstance(messages, list):
        return []
    turns: list[dict[str, Any]] = []
    for idx, msg in enumerate(messages):
        if not isinstance(msg, dict):
            continue
        role = str(msg.get("role", "")).strip().lower()
        if role not in {"user", "assistant"}:
            continue
        text = extract_text(msg.get("content"))
        if text:
            turns.append({"role": role, "content": text, "turn_index": idx})
    return turns


def parse_tool_result(result: Any) -> dict[str, Any]:
    parsed_result: Any = result
    if isinstance(result, str):
        stripped = result.strip()
        if stripped.startswith("{") or stripped.startswith("["):
            try:
                parsed_result = json.loads(stripped)
            except json.JSONDecodeError:
                parsed_result = {"output": result}
        elif stripped:
            parsed_result = {"output": result}
        else:
            parsed_result = {}
    return parsed_result if isinstance(parsed_result, dict) else {}


def run_cli(
    binary: str | None,
    global_args: list[str],
    subcommand: list[str],
    *,
    cwd: str,
    timeout: float,
    logger: logging.Logger,
    stdin_text: str | None = None,
) -> str | None:
    if not binary:
        return None
    cmd = [binary, *global_args, *subcommand]
    try:
        completed = subprocess.run(
            cmd,
            input=stdin_text,
            capture_output=True,
            text=True,
            encoding="utf-8",
            cwd=cwd if os.path.isdir(cwd) else None,
            timeout=timeout,
            check=False,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        logger.warning("eling subprocess failed (%s): %s", subcommand[0], exc)
        return None

    if completed.returncode != 0:
        err_msg = (completed.stderr or "").strip()
        logger.warning("eling %s exited with %d: %s", subcommand[0], completed.returncode, err_msg)
        return None
    return completed.stdout


def format_cli_json_reply(stdout: str | None, command_name: str) -> str:
    if stdout is None:
        return json.dumps({"error": f"eling {command_name} failed"})
    stripped = stdout.strip()
    if not stripped:
        return json.dumps({"status": "ok"})
    try:
        json.loads(stripped)
        return stripped
    except json.JSONDecodeError:
        return json.dumps({"output": stripped})


def parse_hook_output(stdout: str | None, event: str, logger: logging.Logger) -> dict[str, Any] | None:
    if stdout is None:
        return None
    stripped = stdout.strip()
    if not stripped:
        return {}
    try:
        parsed = json.loads(stripped)
        return parsed if isinstance(parsed, dict) else {}
    except json.JSONDecodeError as exc:
        logger.warning("Invalid JSON from eling hook %s: %s", event, exc)
        return None


def dispatch_tool_call(
    tool_name: str,
    args: Any,
    session_id: str,
    run_reply: Callable[[list[str], str | None], str],
) -> str:
    safe_args = args if isinstance(args, dict) else {}

    if tool_name == "eling_recall":
        query = str(safe_args.get("query", "")).strip()
        if not query:
            return json.dumps({"error": "query is required"})
        cmd = ["recall", "--json"]
        if safe_args.get("limit"):
            cmd.extend(["--limit", str(int(safe_args["limit"]))])
        if safe_args.get("all_projects"):
            cmd.append("--all-projects")
        cmd.append(query)
        return run_reply(cmd, None)

    if tool_name == "eling_grep":
        pattern = str(safe_args.get("pattern", "")).strip()
        if not pattern:
            return json.dumps({"error": "pattern is required"})
        cmd = ["grep", "--json"]
        if safe_args.get("limit"):
            cmd.extend(["--limit", str(int(safe_args["limit"]))])
        if safe_args.get("case_sensitive"):
            cmd.append("--case-sensitive")
        if safe_args.get("all_projects"):
            cmd.append("--all-projects")
        cmd.append(pattern)
        return run_reply(cmd, None)

    if tool_name == "eling_remember":
        content = str(safe_args.get("content", "")).strip()
        if not content:
            return json.dumps({"error": "content is required"})
        item_type = str(safe_args.get("item_type") or "semantic_fact").strip()
        if item_type not in {"standing_rule", "preference", "semantic_fact"}:
            item_type = "semantic_fact"
        cmd = [
            "remember",
            "--item-type",
            item_type,
            "--session",
            session_id,
            "--stdin",
            "--json",
        ]
        return run_reply(cmd, content)

    if tool_name == "eling_forget":
        query = str(safe_args.get("query", "")).strip()
        if not query:
            return json.dumps({"error": "query is required"})
        return run_reply(["forget", query], None)

    return json.dumps({"error": f"Unknown tool: {tool_name}"})


def mirror_memory_write(
    action: str,
    target: str,
    text: str,
    session_id: str,
    timeout: float,
    run_cli_fn: Callable[..., str | None],
) -> None:
    action_lower = (action or "").strip().lower()
    target_lower = (target or "").strip().lower()
    if action_lower in {"remove", "delete", "forget"}:
        run_cli_fn(["forget", text], timeout=timeout)
        return
    item_type = "standing_rule" if "rule" in target_lower else "semantic_fact"
    run_cli_fn(
        ["remember", "--item-type", item_type, "--session", session_id, "--stdin", "--json"],
        stdin_text=text,
        timeout=timeout,
    )

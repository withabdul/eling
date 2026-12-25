from __future__ import annotations

import json
import logging
import os
from pathlib import Path
import threading
from typing import Any, Callable
import uuid

try:
    from agent.memory_provider import MemoryProvider as _BaseMemoryProvider
except ImportError:
    class _BaseMemoryProvider:
        pass

from .config import (
    build_global_cli_args,
    default_hermes_home,
    get_config_schema,
    is_capture_tool_hooks_enabled,
    is_expose_tools_enabled,
    is_mirror_memory_writes_enabled,
    load_config,
    load_rules_block,
    read_timeout,
    resolve_binary,
    resolve_rules_path,
    save_config_file,
    write_timeout,
)
from .runner import (
    FALLBACK_TOOL_SCHEMAS,
    TOOL_SYSTEM_NOTE,
    dispatch_tool_call,
    extract_text,
    extract_turns,
    format_cli_json_reply,
    mirror_memory_write,
    parse_hook_output,
    parse_tool_result,
    run_cli,
    spawn_daemon_thread,
)

logger = logging.getLogger("eling.hermes")


class ElingMemoryProvider(_BaseMemoryProvider):
    pre_compress_checkpoint_api_version = 2

    def __init__(self, hermes_home: str | Path | None = None) -> None:
        self._hermes_home = Path(hermes_home).expanduser() if hermes_home else default_hermes_home()
        self._config: dict[str, Any] = {}
        self._session_id: str = "hermes-session"
        self._cwd: str = os.getcwd()
        self._frozen_system_prompt_block: str = ""
        self._frozen_expose_tools: bool = False
        self._turn_counter: int = 0
        self._tool_call_counter: int = 0
        self._sync_thread: threading.Thread | None = None
        self._bg_threads: list[threading.Thread] = []
        self._lock = threading.Lock()
        self._reload_config()

    @property
    def name(self) -> str:
        return "eling"

    @property
    def capture_tool_hooks(self) -> bool:
        return is_capture_tool_hooks_enabled(self._config)

    def get_config_schema(self) -> list[dict[str, Any]]:
        return get_config_schema()

    def save_config(self, values: dict[str, Any], hermes_home: str) -> None:
        home_path = Path(hermes_home).expanduser()
        save_config_file(home_path, values)
        self._hermes_home = home_path
        self._reload_config()

    def is_available(self) -> bool:
        return self._resolve_binary() is not None

    def initialize(self, session_id: str, **kwargs: Any) -> None:
        hermes_home = kwargs.get("hermes_home")
        if hermes_home:
            self._hermes_home = Path(str(hermes_home)).expanduser()
        self._reload_config()
        self._session_id = (session_id or "hermes-session").strip()
        cwd = kwargs.get("cwd") or kwargs.get("working_directory")
        self._cwd = str(cwd) if cwd else os.getcwd()
        self._turn_counter = 0
        self._tool_call_counter = 0
        self._frozen_expose_tools = self._is_expose_tools_enabled()
        self._frozen_system_prompt_block = self._build_frozen_system_prompt_block()

        if self._resolve_binary() is not None:
            payload = {
                "session_id": self._session_id,
                "cwd": self._cwd,
                "model": kwargs.get("model") or kwargs.get("model_name"),
            }
            self._start_background(
                lambda: self._run_hook("session-start", payload, self._write_timeout()),
                name="eling-session-start",
            )

    def system_prompt_block(self) -> str:
        return self._frozen_system_prompt_block

    def prefetch(self, query: str, *, session_id: str = "") -> str:
        clean_query = extract_text(query)
        if not clean_query or self._resolve_binary() is None:
            return ""
        sid = (session_id or self._session_id).strip()
        payload = {
            "session_id": sid,
            "cwd": self._cwd,
            "query": clean_query,
        }
        result = self._run_hook("pre-invocation", payload, self._read_timeout())
        if not isinstance(result, dict):
            return ""
        context = result.get("context", "")
        return context.strip() if isinstance(context, str) else ""

    def sync_turn(
        self,
        user_content: Any,
        assistant_content: Any,
        *,
        session_id: str = "",
        messages: Any = None,
    ) -> None:
        user_text = extract_text(user_content)
        assistant_text = extract_text(assistant_content)
        if not user_text and not assistant_text:
            return
        if self._resolve_binary() is None:
            return

        with self._lock:
            self._turn_counter += 1
            turn_index = self._turn_counter
            previous = self._sync_thread

        sid = (session_id or self._session_id).strip()
        payload: dict[str, Any] = {
            "session_id": sid,
            "cwd": self._cwd,
            "turn_index": turn_index,
        }
        if user_text:
            payload["user_content"] = user_text
        if assistant_text:
            payload["assistant_content"] = assistant_text

        def _worker() -> None:
            if previous is not None and previous.is_alive():
                previous.join(timeout=2.0)
            self._run_hook("stop", payload, self._write_timeout())

        thread = spawn_daemon_thread(_worker, name="eling-sync-turn")
        with self._lock:
            self._sync_thread = thread
        thread.start()

    def on_pre_compress(
        self,
        messages: Any = None,
        *,
        require_checkpoint: bool = False,
        **kwargs: Any,
    ) -> str:
        self._wait_for_sync_thread(timeout=5.0)
        if self._resolve_binary() is None:
            if require_checkpoint:
                raise RuntimeError("eling binary is not available for pre-compress checkpoint")
            return ""

        payload: dict[str, Any] = {
            "session_id": self._session_id,
            "cwd": self._cwd,
            "force_sleep": True,
        }
        turns = extract_turns(messages)
        if turns:
            payload["turns"] = turns

        result = self._run_hook("stop", payload, self._read_timeout())
        if result is None:
            if require_checkpoint:
                raise RuntimeError("eling failed to commit pre-compress checkpoint")
            return ""
        return ""

    def on_session_switch(
        self,
        new_session_id: str,
        *,
        parent_session_id: str = "",
        reset: bool = False,
        rewound: bool = False,
        **kwargs: Any,
    ) -> None:
        self._wait_for_sync_thread(timeout=5.0)
        clean_session_id = (new_session_id or "").strip()
        if not clean_session_id:
            return
        with self._lock:
            session_changed = clean_session_id != self._session_id
            self._session_id = clean_session_id
            if session_changed or reset:
                self._turn_counter = 0
                self._tool_call_counter = 0

    def on_session_end(self, messages: Any = None, **kwargs: Any) -> None:
        self._wait_for_sync_thread(timeout=5.0)
        if self._resolve_binary() is None:
            return
        sid = str(kwargs.get("session_id") or self._session_id).strip()
        payload: dict[str, Any] = {
            "session_id": sid,
            "cwd": self._cwd,
            "force_sleep": True,
        }
        turns = extract_turns(messages)
        if turns:
            payload["turns"] = turns
        self._run_hook("stop", payload, self._write_timeout())

    def on_memory_write(
        self,
        action: str,
        target: str,
        content: str,
        metadata: dict[str, Any] | None = None,
    ) -> None:
        if not self._is_mirror_memory_writes_enabled():
            return
        text = extract_text(content)
        if (action or "").strip().lower() == "remove":
            text = extract_text((metadata or {}).get("previous_content")) or text
        if not text or self._resolve_binary() is None:
            return
        session_id = self._session_id
        self._start_background(
            lambda: mirror_memory_write(
                action,
                target,
                text,
                session_id,
                self._write_timeout(),
                self._run_cli,
            ),
            name="eling-mirror-write",
        )

    def get_tool_schemas(self) -> list[dict[str, Any]]:
        if not self._frozen_expose_tools:
            return []
        return [dict(schema) for schema in FALLBACK_TOOL_SCHEMAS]

    def handle_tool_call(self, tool_name: str, args: dict[str, Any], **kwargs: Any) -> str:
        if self._resolve_binary() is None:
            return json.dumps({"error": "eling binary not found"})
        return dispatch_tool_call(
            tool_name,
            args,
            self._session_id,
            lambda cmd, stdin_text: self._run_cli_json_reply(cmd, stdin_text=stdin_text),
        )

    def record_post_tool_call(
        self,
        tool_name: str,
        args: Any = None,
        result: Any = None,
        task_id: str = "",
        duration_ms: int = 0,
        **kwargs: Any,
    ) -> None:
        if not self.capture_tool_hooks or self._resolve_binary() is None:
            return
        name = (tool_name or "").strip()
        if not name or name.startswith("eling_"):
            return

        with self._lock:
            self._tool_call_counter += 1
            step_idx = self._tool_call_counter

        sid = (task_id or self._session_id).strip()
        payload: dict[str, Any] = {
            "session_id": sid,
            "cwd": self._cwd,
            "tool_name": name,
            "call_id": f"hermes-{uuid.uuid4().hex}",
            "step_idx": step_idx,
            "duration_ms": duration_ms,
            "args": args if isinstance(args, dict) else {},
            "result": parse_tool_result(result),
        }
        self._start_background(
            lambda: self._run_hook("post-tool-use", payload, self._write_timeout()),
            name="eling-post-tool",
        )

    def shutdown(self) -> None:
        self._wait_for_sync_thread(timeout=3.0)
        with self._lock:
            threads = list(self._bg_threads)
            self._bg_threads.clear()
        for thread in threads:
            if thread.is_alive():
                thread.join(timeout=1.5)

    def _reload_config(self) -> None:
        self._config = load_config(self._hermes_home, logger)

    def _resolve_binary(self) -> str | None:
        return resolve_binary(self._config)

    def _resolve_rules_path(self) -> Path:
        return resolve_rules_path(self._config)

    def _is_expose_tools_enabled(self) -> bool:
        return is_expose_tools_enabled(self._config)

    def _is_mirror_memory_writes_enabled(self) -> bool:
        return is_mirror_memory_writes_enabled(self._config)

    def _read_timeout(self) -> float:
        return read_timeout(self._config)

    def _write_timeout(self) -> float:
        return write_timeout(self._config)

    def _build_frozen_system_prompt_block(self) -> str:
        sections: list[str] = []
        rules_text = load_rules_block(self._config, logger)
        if rules_text:
            sections.append(rules_text)
        if self._frozen_expose_tools:
            sections.append(TOOL_SYSTEM_NOTE)
        return "\n\n".join(sections)

    def _global_cli_args(self) -> list[str]:
        return build_global_cli_args(self._config)

    def _run_hook(
        self,
        event: str,
        payload: dict[str, Any],
        timeout: float,
    ) -> dict[str, Any] | None:
        stdout = self._run_cli(
            ["hook", "--harness", "hermes", event],
            stdin_text=json.dumps(payload),
            timeout=timeout,
        )
        return parse_hook_output(stdout, event, logger)

    def _run_cli(
        self,
        subcommand: list[str],
        *,
        stdin_text: str | None = None,
        timeout: float,
    ) -> str | None:
        return run_cli(
            self._resolve_binary(),
            self._global_cli_args(),
            subcommand,
            cwd=self._cwd,
            timeout=timeout,
            logger=logger,
            stdin_text=stdin_text,
        )

    def _run_cli_json_reply(
        self,
        subcommand: list[str],
        *,
        stdin_text: str | None = None,
    ) -> str:
        stdout = self._run_cli(subcommand, stdin_text=stdin_text, timeout=self._read_timeout())
        return format_cli_json_reply(stdout, subcommand[0])

    def _wait_for_sync_thread(self, timeout: float) -> None:
        with self._lock:
            thread = self._sync_thread
        if thread is not None and thread.is_alive():
            thread.join(timeout=timeout)

    def _start_background(self, target: Callable[[], None], name: str) -> None:
        thread = spawn_daemon_thread(target, name=name)
        with self._lock:
            self._bg_threads = [t for t in self._bg_threads if t.is_alive()]
            self._bg_threads.append(thread)
        thread.start()


def register(ctx: Any) -> None:
    provider = ElingMemoryProvider()
    ctx.register_memory_provider(provider)
    if provider.capture_tool_hooks and hasattr(ctx, "register_hook"):
        ctx.register_hook("post_tool_call", provider.record_post_tool_call)

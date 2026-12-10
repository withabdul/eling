from __future__ import annotations

import json
import logging
import os
from pathlib import Path
import shutil
from typing import Any

CONFIG_FILENAME = "eling.json"
DEFAULT_READ_TIMEOUT_SEC = 8.0
DEFAULT_WRITE_TIMEOUT_SEC = 5.0
MAX_RULES_CHARS = 12000


def get_config_schema() -> list[dict[str, Any]]:
    return [
        {
            "key": "eling_bin",
            "description": "Path to eling binary (leave blank to auto-detect PATH or ~/.eling/bin/eling)",
            "default": "",
        },
        {
            "key": "space",
            "description": "Optional eling space override (leave blank to use eling config/workspace)",
            "default": "",
        },
        {
            "key": "author",
            "description": "Optional provenance author identifier override",
            "default": "",
        },
        {
            "key": "rules_md_path",
            "description": "Optional path to standing rules AGENTS.md (defaults to ~/.eling/AGENTS.md)",
            "default": "",
        },
        {
            "key": "expose_tools",
            "description": "Expose fallback eling_* tools for non-shell environments",
            "default": "false",
            "choices": ["false", "true"],
        },
        {
            "key": "mirror_memory_writes",
            "description": "Mirror Hermes built-in MEMORY.md writes into eling",
            "default": "false",
            "choices": ["false", "true"],
        },
        {
            "key": "capture_tool_hooks",
            "description": "Capture verified shell receipts and tool failures via post_tool_call",
            "default": "true",
            "choices": ["true", "false"],
        },
    ]


def parse_bool(value: Any, default: bool) -> bool:
    if isinstance(value, bool):
        return value
    if value is None:
        return default
    text = str(value).strip().lower()
    if text in {"1", "true", "yes", "on"}:
        return True
    if text in {"0", "false", "no", "off"}:
        return False
    return default


def parse_float(value: Any, default: float) -> float:
    try:
        parsed = float(value)
        return parsed if parsed > 0 else default
    except (TypeError, ValueError):
        return default


def default_hermes_home() -> Path:
    raw = os.environ.get("HERMES_HOME", "").strip()
    if raw:
        return Path(raw).expanduser()
    return Path.home() / ".hermes"


def default_eling_binary_candidates() -> list[Path]:
    bin_dir = Path.home() / ".eling" / "bin"
    if os.name == "nt":
        return [bin_dir / "eling.exe", bin_dir / "eling"]
    return [bin_dir / "eling"]


def load_config(hermes_home: Path, logger: logging.Logger) -> dict[str, Any]:
    config_path = hermes_home / CONFIG_FILENAME
    if not config_path.is_file():
        return {}
    try:
        loaded = json.loads(config_path.read_text(encoding="utf-8"))
        return loaded if isinstance(loaded, dict) else {}
    except (OSError, json.JSONDecodeError) as exc:
        logger.warning("Failed to load %s: %s", config_path, exc)
        return {}


def save_config_file(hermes_home: Path, values: dict[str, Any]) -> None:
    hermes_home.mkdir(parents=True, exist_ok=True)
    config_path = hermes_home / CONFIG_FILENAME
    cleaned = {k: v for k, v in values.items() if v is not None}
    config_path.write_text(json.dumps(cleaned, indent=2) + "\n", encoding="utf-8")


def resolve_binary(config: dict[str, Any]) -> str | None:
    configured = (
        os.environ.get("ELING_BIN", "").strip()
        or str(config.get("eling_bin", "")).strip()
    )
    if configured:
        expanded = Path(configured).expanduser()
        if expanded.is_file():
            return str(expanded)
        resolved = shutil.which(configured)
        if resolved:
            return resolved

    from_path = shutil.which("eling")
    if from_path:
        return from_path

    for candidate in default_eling_binary_candidates():
        if candidate.is_file():
            return str(candidate)
    return None


def resolve_rules_path(config: dict[str, Any]) -> Path:
    configured = (
        os.environ.get("ELING_RULES_PATH", "").strip()
        or str(config.get("rules_md_path", "")).strip()
    )
    if configured:
        return Path(configured).expanduser()
    return Path.home() / ".eling" / "AGENTS.md"


def load_rules_block(config: dict[str, Any], logger: logging.Logger) -> str | None:
    rules_path = resolve_rules_path(config)
    if not rules_path.is_file():
        return None
    try:
        rules_text = rules_path.read_text(encoding="utf-8").strip()
        if not rules_text:
            return None
        if len(rules_text) > MAX_RULES_CHARS:
            return rules_text[:MAX_RULES_CHARS].rstrip()
        return rules_text
    except OSError as exc:
        logger.warning("Failed to read eling standing rules at %s: %s", rules_path, exc)
        return None


def is_expose_tools_enabled(config: dict[str, Any]) -> bool:
    return parse_bool(
        os.environ.get("ELING_HERMES_EXPOSE_TOOLS", config.get("expose_tools")),
        False,
    )


def is_mirror_memory_writes_enabled(config: dict[str, Any]) -> bool:
    return parse_bool(
        os.environ.get("ELING_HERMES_MIRROR_MEMORY_WRITES", config.get("mirror_memory_writes")),
        False,
    )


def is_capture_tool_hooks_enabled(config: dict[str, Any]) -> bool:
    return parse_bool(
        os.environ.get("ELING_HERMES_CAPTURE_TOOLS", config.get("capture_tool_hooks")),
        True,
    )


def read_timeout(config: dict[str, Any]) -> float:
    return parse_float(
        os.environ.get("ELING_HERMES_TIMEOUT_SEC", config.get("timeout_sec")),
        DEFAULT_READ_TIMEOUT_SEC,
    )


def write_timeout(config: dict[str, Any]) -> float:
    return parse_float(
        os.environ.get("ELING_HERMES_WRITE_TIMEOUT_SEC", config.get("write_timeout_sec")),
        DEFAULT_WRITE_TIMEOUT_SEC,
    )


def build_global_cli_args(config: dict[str, Any]) -> list[str]:
    args: list[str] = []
    space = str(config.get("space", "")).strip()
    if space and not os.environ.get("ELING_SPACE"):
        args.extend(["--space", space])
    author = str(config.get("author", "")).strip()
    if author and not os.environ.get("ELING_AUTHOR"):
        args.extend(["--author", author])
    rules_path = str(config.get("rules_md_path", "")).strip()
    if rules_path and not os.environ.get("ELING_RULES_PATH"):
        args.extend(["--rules-md", str(Path(rules_path).expanduser())])
    return args

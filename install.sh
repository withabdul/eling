#!/usr/bin/env sh
set -eu

REPO="${ELING_REPO:-withabdul/eling}"
MANAGED_START="# >>> eling >>>"
MANAGED_END="# <<< eling <<<"

VERSION="${ELING_VERSION:-latest}"
INSTALL_DIR="${ELING_INSTALL_DIR:-${HOME}/.eling}"
HARNESS="${ELING_HARNESS:-}"
WITH_SKILL="${ELING_WITH_SKILL:-0}"
EMBED_MODE="${ELING_EMBED:-}"
EMBED_MODEL="${ELING_EMBED_MODEL:-}"
NO_MODIFY_PATH="${ELING_NO_MODIFY_PATH:-0}"
UNINSTALL="${ELING_UNINSTALL:-0}"
YES="${ELING_YES:-0}"
EXPLICIT_OPTIONS=0

EMBED_PROVIDER=""
EMBED_URL=""
EMBED_ENV_MODEL=""
EMBED_TIMEOUT=""
TMP_DIR=""

if [ -n "$HARNESS" ] || [ "$WITH_SKILL" != "0" ] || [ -n "$EMBED_MODE" ]; then
  EXPLICIT_OPTIONS=1
fi

log() {
  printf '[eling] %s\n' "$1"
}

warn() {
  printf '[eling] warning: %s\n' "$1" >&2
}

die() {
  printf '[eling] error: %s\n' "$1" >&2
  exit 1
}

cleanup() {
  if [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR" ]; then
    rm -rf "$TMP_DIR"
  fi
}

trap cleanup EXIT INT TERM

print_help() {
  cat <<'EOF'
Eling cross-platform installer (macOS / Linux)

Usage:
  sh install.sh [OPTIONS]
  curl -fsSL https://raw.githubusercontent.com/withabdul/eling/main/install.sh | sh

Options:
  --version <TAG|latest>       Install a specific release tag (e.g. v0.6.1) or latest
  --install-dir <DIR>          Installation directory (default: ~/.eling)
  --harness <LIST>             Comma-separated harnesses to wire:
                               antigravity, codex, cursor, opencode, all, none
  --with-skill                 Install the eling agent skill (npx skills@latest add withabdul/eling)
  --embed [ollama|llama-server]
                               Configure local EmbeddingGemma 2 (default provider: ollama)
  --embed-model <MODEL>        Override embedding model name or Hugging Face GGUF spec
  --no-modify-path             Do not edit shell profile files
  --uninstall                  Remove eling binary, integrations, and shell PATH block
                               (preserves memory.db, config.json, and AGENTS.md)
  -y, --yes                    Skip interactive prompts
  -h, --help                   Show this help message

Environment variables (useful for piped installs):
  ELING_VERSION, ELING_INSTALL_DIR, ELING_HARNESS, ELING_WITH_SKILL=1,
  ELING_EMBED=ollama|llama-server, ELING_EMBED_MODEL, ELING_NO_MODIFY_PATH=1,
  ELING_UNINSTALL=1, ELING_YES=1
EOF
}

is_truthy() {
  case "$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]')" in
    1|true|yes|on) return 0 ;;
    *) return 1 ;;
  esac
}

normalize_embed_mode() {
  raw="$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]')"
  case "$raw" in
    ""|none|false|0|no) printf '' ;;
    1|true|yes|on|ollama) printf 'ollama' ;;
    llama-server|llama|llama.cpp|unsloth|gguf) printf 'llama-server' ;;
    *) die "Unsupported --embed provider '$1'. Expected 'ollama' or 'llama-server'." ;;
  esac
}

parse_args() {
  while [ "$#" -gt 0 ]; do
    case "$1" in
      -h|--help)
        print_help
        exit 0
        ;;
      --version)
        [ "$#" -ge 2 ] || die "--version requires a value"
        VERSION="$2"
        shift 2
        ;;
      --version=*)
        VERSION="${1#*=}"
        shift
        ;;
      --install-dir)
        [ "$#" -ge 2 ] || die "--install-dir requires a value"
        INSTALL_DIR="$2"
        shift 2
        ;;
      --install-dir=*)
        INSTALL_DIR="${1#*=}"
        shift
        ;;
      --harness)
        [ "$#" -ge 2 ] || die "--harness requires a value"
        HARNESS="$2"
        EXPLICIT_OPTIONS=1
        shift 2
        ;;
      --harness=*)
        HARNESS="${1#*=}"
        EXPLICIT_OPTIONS=1
        shift
        ;;
      --with-skill)
        WITH_SKILL=1
        EXPLICIT_OPTIONS=1
        shift
        ;;
      --embed)
        EXPLICIT_OPTIONS=1
        if [ "$#" -ge 2 ]; then
          case "$2" in
            -*) EMBED_MODE="ollama"; shift ;;
            *) EMBED_MODE="$2"; shift 2 ;;
          esac
        else
          EMBED_MODE="ollama"
          shift
        fi
        ;;
      --embed=*)
        EMBED_MODE="${1#*=}"
        EXPLICIT_OPTIONS=1
        shift
        ;;
      --embed-model)
        [ "$#" -ge 2 ] || die "--embed-model requires a value"
        EMBED_MODEL="$2"
        EXPLICIT_OPTIONS=1
        shift 2
        ;;
      --embed-model=*)
        EMBED_MODEL="${1#*=}"
        EXPLICIT_OPTIONS=1
        shift
        ;;
      --no-modify-path)
        NO_MODIFY_PATH=1
        shift
        ;;
      --uninstall)
        UNINSTALL=1
        shift
        ;;
      -y|--yes)
        YES=1
        shift
        ;;
      *)
        die "Unknown argument: $1 (run with --help for usage)"
        ;;
    esac
  done

  if is_truthy "$WITH_SKILL"; then
    WITH_SKILL=1
  else
    WITH_SKILL=0
  fi

  if is_truthy "$NO_MODIFY_PATH"; then
    NO_MODIFY_PATH=1
  else
    NO_MODIFY_PATH=0
  fi

  if is_truthy "$UNINSTALL"; then
    UNINSTALL=1
  else
    UNINSTALL=0
  fi

  if is_truthy "$YES"; then
    YES=1
  else
    YES=0
  fi

  EMBED_MODE="$(normalize_embed_mode "$EMBED_MODE")"
}

detect_target() {
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os:$arch" in
    Linux:x86_64|Linux:amd64)
      printf 'x86_64-unknown-linux-gnu'
      ;;
    Darwin:arm64|Darwin:aarch64)
      printf 'aarch64-apple-darwin'
      ;;
    Darwin:x86_64|Darwin:amd64)
      printf 'x86_64-apple-darwin'
      ;;
    *)
      die "No prebuilt archive for ${os}/${arch}. Supported targets: x86_64-unknown-linux-gnu, aarch64-apple-darwin, x86_64-apple-darwin. Build from source with: cargo build --release"
      ;;
  esac
}

release_asset_url() {
  asset="$1"
  if [ -n "${ELING_DOWNLOAD_BASE_URL:-}" ]; then
    base="${ELING_DOWNLOAD_BASE_URL%/}"
    printf '%s/%s' "$base" "$asset"
    return
  fi
  if [ "$VERSION" = "latest" ]; then
    printf 'https://github.com/%s/releases/latest/download/%s' "$REPO" "$asset"
  else
    case "$VERSION" in
      v*) tag="$VERSION" ;;
      *) tag="v${VERSION}" ;;
    esac
    printf 'https://github.com/%s/releases/download/%s/%s' "$REPO" "$tag" "$asset"
  fi
}

download_file() {
  url="$1"
  dest="$2"
  case "$url" in
    file://*)
      cp "${url#file://}" "$dest" || die "Failed to copy ${url}"
      return
      ;;
  esac
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL --retry 3 --retry-delay 1 -o "$dest" "$url" || die "Failed to download ${url}"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$dest" "$url" || die "Failed to download ${url}"
  else
    die "Neither curl nor wget is available. Install curl or wget and retry."
  fi
}

require_tar() {
  command -v tar >/dev/null 2>&1 || die "tar is required to extract release archives."
}

strip_managed_block() {
  file="$1"
  [ -f "$file" ] || return 0
  grep -F "$MANAGED_START" "$file" >/dev/null 2>&1 || return 0
  tmp_file="${file}.eling.tmp.$$"
  awk -v start="$MANAGED_START" -v end="$MANAGED_END" '
    $0 == start { skip = 1; next }
    $0 == end { skip = 0; next }
    !skip { print }
  ' "$file" > "$tmp_file"
  mv "$tmp_file" "$file"
}

write_posix_block() {
  file="$1"
  mkdir -p "$(dirname "$file")"
  touch "$file"
  strip_managed_block "$file"
  need_newline=0
  if [ -s "$file" ]; then
    need_newline=1
  fi
  {
    if [ "$need_newline" -eq 1 ]; then
      printf '\n'
    fi
    printf '%s\n' "$MANAGED_START"
    printf 'case ":%s:" in\n' "\$PATH"
    printf '  *":%s/bin:"*) ;;\n' "$INSTALL_DIR"
    printf '  *) export PATH="%s/bin:%s" ;;\n' "$INSTALL_DIR" "\$PATH"
    printf 'esac\n'
    if [ -n "$EMBED_PROVIDER" ]; then
      printf 'export ELING_EMBED_PROVIDER="%s"\n' "$EMBED_PROVIDER"
      printf 'export ELING_EMBED_URL="%s"\n' "$EMBED_URL"
      printf 'export ELING_EMBED_MODEL="%s"\n' "$EMBED_ENV_MODEL"
      printf 'export ELING_EMBED_TIMEOUT_MS="%s"\n' "$EMBED_TIMEOUT"
    fi
    printf '%s\n' "$MANAGED_END"
  } >> "$file"
}

write_fish_block() {
  file="$1"
  mkdir -p "$(dirname "$file")"
  touch "$file"
  strip_managed_block "$file"
  need_newline=0
  if [ -s "$file" ]; then
    need_newline=1
  fi
  {
    if [ "$need_newline" -eq 1 ]; then
      printf '\n'
    fi
    printf '%s\n' "$MANAGED_START"
    printf 'if not contains "%s/bin" %s\n' "$INSTALL_DIR" "\$PATH"
    printf '    set -gx PATH "%s/bin" %s\n' "$INSTALL_DIR" "\$PATH"
    printf 'end\n'
    if [ -n "$EMBED_PROVIDER" ]; then
      printf 'set -gx ELING_EMBED_PROVIDER "%s"\n' "$EMBED_PROVIDER"
      printf 'set -gx ELING_EMBED_URL "%s"\n' "$EMBED_URL"
      printf 'set -gx ELING_EMBED_MODEL "%s"\n' "$EMBED_ENV_MODEL"
      printf 'set -gx ELING_EMBED_TIMEOUT_MS "%s"\n' "$EMBED_TIMEOUT"
    fi
    printf '%s\n' "$MANAGED_END"
  } >> "$file"
}

detect_profile_file() {
  shell_name="$(basename "${SHELL:-sh}")"
  case "$shell_name" in
    zsh)
      printf '%s/.zshrc' "$HOME"
      ;;
    bash)
      if [ "$(uname -s)" = "Darwin" ] && [ -f "${HOME}/.bash_profile" ] && [ ! -f "${HOME}/.bashrc" ]; then
        printf '%s/.bash_profile' "$HOME"
      else
        printf '%s/.bashrc' "$HOME"
      fi
      ;;
    fish)
      printf '%s/.config/fish/config.fish' "$HOME"
      ;;
    *)
      printf '%s/.profile' "$HOME"
      ;;
  esac
}

update_shell_profile() {
  [ "$NO_MODIFY_PATH" -eq 0 ] || return 0
  profile="$(detect_profile_file)"
  case "$profile" in
    */config.fish)
      write_fish_block "$profile"
      ;;
    *)
      write_posix_block "$profile"
      ;;
  esac
  log "Updated shell profile: ${profile}"
}

remove_shell_profiles() {
  [ "$NO_MODIFY_PATH" -eq 0 ] || return 0
  for profile in \
    "${HOME}/.zshrc" \
    "${HOME}/.bashrc" \
    "${HOME}/.bash_profile" \
    "${HOME}/.profile" \
    "${HOME}/.config/fish/config.fish"
  do
    if [ -f "$profile" ] && grep -F "$MANAGED_START" "$profile" >/dev/null 2>&1; then
      strip_managed_block "$profile"
      log "Removed eling block from ${profile}"
    fi
  done
}

install_cli_bundle() {
  target="$1"
  asset="eling-cli-${target}.tar.gz"
  url="$(release_asset_url "$asset")"
  archive="${TMP_DIR}/${asset}"
  stage="${TMP_DIR}/cli"

  log "Downloading ${asset} (${VERSION})..."
  download_file "$url" "$archive"

  mkdir -p "$stage"
  tar -xzf "$archive" -C "$stage"
  [ -f "${stage}/bin/eling" ] || die "Archive ${asset} does not contain bin/eling"

  mkdir -p "${INSTALL_DIR}/bin"
  cp "${stage}/bin/eling" "${INSTALL_DIR}/bin/eling.tmp"
  chmod +x "${INSTALL_DIR}/bin/eling.tmp"
  mv -f "${INSTALL_DIR}/bin/eling.tmp" "${INSTALL_DIR}/bin/eling"

  if [ -d "${stage}/integrations" ]; then
    rm -rf "${INSTALL_DIR}/integrations"
    cp -R "${stage}/integrations" "${INSTALL_DIR}/integrations"
  fi
  if [ -f "${stage}/README.md" ]; then
    cp "${stage}/README.md" "${INSTALL_DIR}/README.md"
  fi
  if [ -f "${stage}/LICENSE" ]; then
    cp "${stage}/LICENSE" "${INSTALL_DIR}/LICENSE"
  fi
  if [ -f "${stage}/NOTICE" ]; then
    cp "${stage}/NOTICE" "${INSTALL_DIR}/NOTICE"
  fi

  log "Installed eling binary to ${INSTALL_DIR}/bin/eling"
}

install_antigravity_plugin() {
  target="$1"
  asset="eling-${target}.tar.gz"
  url="$(release_asset_url "$asset")"
  archive="${TMP_DIR}/${asset}"
  stage="${TMP_DIR}/plugin"
  plugin_dir="${HOME}/.gemini/config/plugins/eling"

  log "Downloading Antigravity plugin (${asset})..."
  download_file "$url" "$archive"

  mkdir -p "$stage"
  tar -xzf "$archive" -C "$stage"
  [ -d "${stage}/eling" ] || die "Plugin archive ${asset} does not contain eling/"

  mkdir -p "${plugin_dir}/rules"
  cp "${stage}/eling/plugin.json" "${plugin_dir}/plugin.json"
  cp "${stage}/eling/hooks.json" "${plugin_dir}/hooks.json"
  if [ ! -f "${plugin_dir}/rules/AGENTS.md" ] && [ -f "${stage}/eling/rules/AGENTS.md" ]; then
    cp "${stage}/eling/rules/AGENTS.md" "${plugin_dir}/rules/AGENTS.md"
  fi
  log "Wired Antigravity plugin at ${plugin_dir}"
}

install_json_hooks_safely() {
  label="$1"
  src="$2"
  dest_dir="$3"
  dest="${dest_dir}/hooks.json"
  sidecar="${dest_dir}/hooks.eling.json"

  [ -f "$src" ] || { warn "Template missing: ${src}"; return 0; }
  mkdir -p "$dest_dir"

  if [ ! -f "$dest" ]; then
    cp "$src" "$dest"
    log "Wired ${label} hooks at ${dest}"
  elif grep -F "eling hook" "$dest" >/dev/null 2>&1; then
    log "${label} hooks already configured at ${dest}"
  else
    cp "$src" "$sidecar"
    warn "${dest} already exists. Saved eling template to ${sidecar} — merge manually to preserve existing hooks."
  fi
}

install_opencode_plugin() {
  src="${INSTALL_DIR}/integrations/opencode/eling-plugin.ts"
  config_home="${XDG_CONFIG_HOME:-${HOME}/.config}"
  dest_dir="${config_home}/opencode/plugins"

  [ -f "$src" ] || { warn "Template missing: ${src}"; return 0; }
  mkdir -p "$dest_dir"
  cp "$src" "${dest_dir}/eling-plugin.ts"
  log "Wired OpenCode plugin at ${dest_dir}/eling-plugin.ts"
}

install_harnesses() {
  target="$1"
  [ -n "$HARNESS" ] || return 0

  normalized="$(printf '%s' "$HARNESS" | tr '[:upper:]' '[:lower:]' | tr ' ' ',')"
  old_ifs="$IFS"
  IFS=','
  for item in $normalized; do
    IFS="$old_ifs"
    case "$item" in
      ""|none)
        ;;
      all)
        install_antigravity_plugin "$target"
        install_json_hooks_safely "Codex CLI" "${INSTALL_DIR}/integrations/codex/hooks.json" "${HOME}/.codex"
        install_json_hooks_safely "Cursor" "${INSTALL_DIR}/integrations/cursor/hooks.json" "${HOME}/.cursor"
        install_opencode_plugin
        ;;
      antigravity)
        install_antigravity_plugin "$target"
        ;;
      codex)
        install_json_hooks_safely "Codex CLI" "${INSTALL_DIR}/integrations/codex/hooks.json" "${HOME}/.codex"
        ;;
      cursor)
        install_json_hooks_safely "Cursor" "${INSTALL_DIR}/integrations/cursor/hooks.json" "${HOME}/.cursor"
        ;;
      opencode)
        install_opencode_plugin
        ;;
      *)
        warn "Unknown harness '${item}'. Valid options: antigravity, codex, cursor, opencode, all, none."
        ;;
    esac
    IFS=','
  done
  IFS="$old_ifs"
}

install_skill() {
  [ "$WITH_SKILL" -eq 1 ] || return 0
  log "Installing eling agent skill..."
  if command -v npx >/dev/null 2>&1; then
    npx skills@latest add withabdul/eling || warn "Skill install exited non-zero. Run manually: npx skills@latest add withabdul/eling"
  elif command -v bunx >/dev/null 2>&1; then
    bunx skills@latest add withabdul/eling || warn "Skill install exited non-zero. Run manually: bunx skills@latest add withabdul/eling"
  else
    warn "Neither npx nor bunx found. Install Node.js or Bun, then run: npx skills@latest add withabdul/eling"
  fi
}

configure_embedding() {
  [ -n "$EMBED_MODE" ] || return 0

  case "$EMBED_MODE" in
    ollama)
      model="${EMBED_MODEL:-embeddinggemma-2}"
      EMBED_PROVIDER="ollama"
      EMBED_URL="http://127.0.0.1:11434"
      EMBED_ENV_MODEL="$model"
      EMBED_TIMEOUT="250"

      if command -v ollama >/dev/null 2>&1; then
        log "Pulling EmbeddingGemma 2 via Ollama (${model})..."
        ollama pull "$model" || warn "Failed to pull '${model}'. Ensure Ollama daemon is running and retry: ollama pull ${model}"
      else
        warn "Ollama not found. Install from https://ollama.com/download (or: curl -fsSL https://ollama.com/install.sh | sh), then run: ollama pull ${model}"
      fi
      log "Configured Ollama embedding env: ELING_EMBED_PROVIDER=ollama, ELING_EMBED_MODEL=${model}"
      ;;
    llama-server)
      hf_model="${EMBED_MODEL:-unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL}"
      EMBED_PROVIDER="openai-compatible"
      EMBED_URL="http://127.0.0.1:8080/v1"
      EMBED_ENV_MODEL="embeddinggemma-2"
      EMBED_TIMEOUT="300"

      launcher="${INSTALL_DIR}/bin/eling-embed-server"
      cat > "$launcher" <<EOF
#!/usr/bin/env sh
set -eu
exec llama-server -hf "${hf_model}" --no-mmproj --embeddings --host 127.0.0.1 --port 8080 -c 8192 -b 8192 -ub 8192 "\$@"
EOF
      chmod +x "$launcher"
      log "Created llama-server helper: ${launcher}"

      if ! command -v llama-server >/dev/null 2>&1; then
        warn "llama-server not found. Install llama.cpp (e.g. brew install llama.cpp) and run: eling-embed-server"
      else
        log "Start the local Unsloth EmbeddingGemma 2 server anytime with: eling-embed-server"
      fi
      log "Configured OpenAI-compatible embedding env: ELING_EMBED_PROVIDER=openai-compatible, ELING_EMBED_URL=${EMBED_URL}"
      ;;
  esac
}

prompt_optional_features() {
  [ "$YES" -eq 0 ] || return 0
  [ "$EXPLICIT_OPTIONS" -eq 0 ] || return 0
  [ -t 0 ] && [ -t 1 ] || return 0

  printf '\nOptional setup (press Enter to skip any step):\n'
  printf '  1) Wire harness hooks/plugins? [antigravity/codex/cursor/opencode/all, default: skip]: '
  read -r reply_harness || reply_harness=""
  if [ -n "$reply_harness" ]; then
    HARNESS="$reply_harness"
  fi

  printf '  2) Install eling agent skill (npx skills@latest add withabdul/eling)? [y/N]: '
  read -r reply_skill || reply_skill=""
  case "$reply_skill" in
    y|Y|yes|YES) WITH_SKILL=1 ;;
  esac

  printf '  3) Configure EmbeddingGemma 2? [ollama/llama-server, default: skip (FTS5-only)]: '
  read -r reply_embed || reply_embed=""
  if [ -n "$reply_embed" ]; then
    EMBED_MODE="$(normalize_embed_mode "$reply_embed")"
  fi
}

run_uninstall() {
  log "Uninstalling eling from ${INSTALL_DIR}..."
  rm -rf "${INSTALL_DIR:?}/bin" "${INSTALL_DIR:?}/integrations"
  rm -f "${INSTALL_DIR}/README.md" "${INSTALL_DIR}/LICENSE" "${INSTALL_DIR}/NOTICE"
  remove_shell_profiles
  log "Removed eling binaries and integrations."
  log "Preserved user data (memory.db, config.json, AGENTS.md) in ${INSTALL_DIR}."
  log "To erase all memory data permanently, remove ${INSTALL_DIR} manually."
}

main() {
  parse_args "$@"

  if [ "$UNINSTALL" -eq 1 ]; then
    run_uninstall
    exit 0
  fi

  require_tar
  target="$(detect_target)"
  TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/eling-install.XXXXXX")"

  prompt_optional_features
  install_cli_bundle "$target"
  install_harnesses "$target"
  configure_embedding
  update_shell_profile
  install_skill

  if "${INSTALL_DIR}/bin/eling" --version >/dev/null 2>&1; then
    installed_ver="$("${INSTALL_DIR}/bin/eling" --version)"
    log "Verified: ${installed_ver}"
  fi

  printf '\n'
  log "Installation complete."
  if [ "$NO_MODIFY_PATH" -eq 0 ]; then
    log "Restart your terminal (or source your shell profile) to use 'eling' in new shells."
  else
    log "Add ${INSTALL_DIR}/bin to your PATH to invoke 'eling' directly."
  fi
  if [ -n "$EMBED_PROVIDER" ]; then
    log "Run 'eling sleep --json' once your embedding server is running to backfill vectors."
  fi
}

main "$@"

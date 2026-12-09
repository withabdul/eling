[CmdletBinding()]
param(
    [string]$Version = "",
    [string]$InstallDir = "",
    [string]$Harness = "",
    [switch]$WithSkill,
    [string]$Embed = "",
    [switch]$WithEmbed,
    [string]$EmbedModel = "",
    [switch]$NoModifyPath,
    [switch]$Uninstall,
    [switch]$Yes,
    [switch]$Help
)

$ErrorActionPreference = "Stop"
$script:TopInvocationLine = $MyInvocation.Line

$Repo = if ($env:ELING_REPO) { $env:ELING_REPO } else { "withabdul/eling" }
$DefaultInstallDir = Join-Path $env:USERPROFILE ".eling"

function Write-Log {
    param([string]$Message)
    Write-Host "[eling] $Message"
}

function Write-Warn {
    param([string]$Message)
    Write-Warning "[eling] $Message"
}

function Test-Truthy {
    param([string]$Value)
    if ([string]::IsNullOrWhiteSpace($Value)) {
        return $false
    }
    switch ($Value.Trim().ToLowerInvariant()) {
        "1" { return $true }
        "true" { return $true }
        "yes" { return $true }
        "on" { return $true }
        default { return $false }
    }
}

function Resolve-EmbedMode {
    param([string]$Raw)
    if ([string]::IsNullOrWhiteSpace($Raw)) {
        return ""
    }
    switch ($Raw.Trim().ToLowerInvariant()) {
        "none" { return "" }
        "false" { return "" }
        "0" { return "" }
        "no" { return "" }
        "1" { return "ollama" }
        "true" { return "ollama" }
        "yes" { return "ollama" }
        "on" { return "ollama" }
        "ollama" { return "ollama" }
        "llama-server" { return "llama-server" }
        "llama" { return "llama-server" }
        "llama.cpp" { return "llama-server" }
        "unsloth" { return "llama-server" }
        "gguf" { return "llama-server" }
        default { throw "Unsupported -Embed provider '$Raw'. Expected 'ollama' or 'llama-server'." }
    }
}

function Show-Help {
    @"
Eling Windows PowerShell installer

Usage:
  .\install.ps1 [OPTIONS]
  irm https://raw.githubusercontent.com/withabdul/eling/main/install.ps1 | iex

Options:
  -Version <TAG|latest>       Install a specific release tag (e.g. v0.5.4) or latest
  -InstallDir <DIR>           Installation directory (default: %USERPROFILE%\.eling)
  -Harness <LIST>             Comma-separated harnesses to wire:
                              antigravity, codex, cursor, opencode, all, none
  -WithSkill                  Install the eling agent skill (npx skills@latest add withabdul/eling)
  -WithEmbed                  Configure local EmbeddingGemma 2 using Ollama
  -Embed <ollama|llama-server>
                              Configure local EmbeddingGemma 2 with chosen backend
  -EmbedModel <MODEL>         Override embedding model name or Hugging Face GGUF spec
  -NoModifyPath               Do not modify Windows User PATH or User env vars
  -Uninstall                  Remove eling binary, integrations, and PATH entry
                              (preserves memory.db, config.json, and AGENTS.md)
  -Yes                        Skip interactive prompts
  -Help                       Show this help message

Environment variables (useful with irm ... | iex):
  ELING_VERSION, ELING_INSTALL_DIR, ELING_HARNESS, ELING_WITH_SKILL=1,
  ELING_EMBED=ollama|llama-server, ELING_EMBED_MODEL, ELING_NO_MODIFY_PATH=1,
  ELING_UNINSTALL=1, ELING_YES=1
"@ | Write-Host
}

function Get-WindowsTarget {
    $arch = $env:PROCESSOR_ARCHITECTURE
    if ($arch -eq "AMD64" -or $env:PROCESSOR_ARCHITEW6432 -eq "AMD64") {
        return "x86_64-pc-windows-msvc"
    }
    if ($arch -eq "ARM64") {
        Write-Warn "Detected Windows ARM64. Installing x86_64-pc-windows-msvc binary (runs via Windows x64 emulation)."
        return "x86_64-pc-windows-msvc"
    }
    throw "Unsupported Windows architecture '$arch'. Build from source with: cargo build --release"
}

function Get-ReleaseAssetUrl {
    param(
        [string]$AssetName,
        [string]$ResolvedVersion
    )
    if (-not [string]::IsNullOrWhiteSpace($env:ELING_DOWNLOAD_BASE_URL)) {
        return "$($env:ELING_DOWNLOAD_BASE_URL.TrimEnd('/'))/$AssetName"
    }
    if ([string]::IsNullOrWhiteSpace($ResolvedVersion) -or $ResolvedVersion -eq "latest") {
        return "https://github.com/$Repo/releases/latest/download/$AssetName"
    }
    $tag = if ($ResolvedVersion.StartsWith("v")) { $ResolvedVersion } else { "v$ResolvedVersion" }
    return "https://github.com/$Repo/releases/download/$tag/$AssetName"
}

function Invoke-DownloadFile {
    param(
        [string]$Url,
        [string]$Destination
    )
    if ($Url -match '^file://') {
        $localPath = ([Uri]$Url).LocalPath
        Copy-Item -Path $localPath -Destination $Destination -Force
        return
    }
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -Uri $Url -OutFile $Destination -UseBasicParsing
}

function Normalize-PathEntry {
    param([string]$Entry)
    return $Entry.Trim().TrimEnd('\')
}

function Add-UserPathEntry {
    param([string]$BinDir)
    $normalizedTarget = Normalize-PathEntry $BinDir
    $currentUserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $entries = @()
    if (-not [string]::IsNullOrWhiteSpace($currentUserPath)) {
        $entries = $currentUserPath -split ';' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
    }

    $alreadyPresent = $false
    foreach ($entry in $entries) {
        if ((Normalize-PathEntry $entry).Equals($normalizedTarget, [System.StringComparison]::OrdinalIgnoreCase)) {
            $alreadyPresent = $true
            break
        }
    }

    if (-not $alreadyPresent) {
        $updated = if ($entries.Count -gt 0) { ($entries + $BinDir) -join ';' } else { $BinDir }
        [Environment]::SetEnvironmentVariable("Path", $updated, "User")
        Write-Log "Added $BinDir to User PATH"
    } else {
        Write-Log "$BinDir is already on User PATH"
    }

    $sessionEntries = ($env:PATH -split ';') | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
    $inSession = $false
    foreach ($entry in $sessionEntries) {
        if ((Normalize-PathEntry $entry).Equals($normalizedTarget, [System.StringComparison]::OrdinalIgnoreCase)) {
            $inSession = $true
            break
        }
    }
    if (-not $inSession) {
        $env:PATH = "$BinDir;$env:PATH"
    }
}

function Remove-UserPathEntry {
    param([string]$BinDir)
    $normalizedTarget = Normalize-PathEntry $BinDir
    $currentUserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if ([string]::IsNullOrWhiteSpace($currentUserPath)) {
        return
    }
    $entries = $currentUserPath -split ';' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
    $filtered = @()
    $removed = $false
    foreach ($entry in $entries) {
        if ((Normalize-PathEntry $entry).Equals($normalizedTarget, [System.StringComparison]::OrdinalIgnoreCase)) {
            $removed = $true
        } else {
            $filtered += $entry
        }
    }
    if ($removed) {
        [Environment]::SetEnvironmentVariable("Path", ($filtered -join ';'), "User")
        Write-Log "Removed $BinDir from User PATH"
    }
}

function Install-BinarySafely {
    param(
        [string]$SourceExe,
        [string]$DestExe
    )
    $backupExe = "$DestExe.old"
    if (Test-Path $backupExe) {
        Remove-Item -Path $backupExe -Force -ErrorAction SilentlyContinue
    }
    if (Test-Path $DestExe) {
        try {
            Move-Item -Path $DestExe -Destination $backupExe -Force
        } catch {
            throw "Could not replace $DestExe because it is in use. Stop active eling processes and retry."
        }
    }
    Copy-Item -Path $SourceExe -Destination $DestExe -Force
    if (Test-Path $backupExe) {
        Remove-Item -Path $backupExe -Force -ErrorAction SilentlyContinue
    }
}

function Expand-ZipArchive {
    param(
        [string]$ArchivePath,
        [string]$DestinationPath
    )
    if (Test-Path $DestinationPath) {
        Remove-Item -Path $DestinationPath -Recurse -Force
    }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::ExtractToDirectory($ArchivePath, $DestinationPath)
}

function Install-CliBundle {
    param(
        [string]$Target,
        [string]$ResolvedVersion,
        [string]$DestDir,
        [string]$TempRoot
    )
    $asset = "eling-cli-$Target.zip"
    $url = Get-ReleaseAssetUrl -AssetName $asset -ResolvedVersion $ResolvedVersion
    $archive = Join-Path $TempRoot $asset
    $stage = Join-Path $TempRoot "cli"

    Write-Log "Downloading $asset ($ResolvedVersion)..."
    Invoke-DownloadFile -Url $url -Destination $archive

    Expand-ZipArchive -ArchivePath $archive -DestinationPath $stage
    $sourceExe = Join-Path $stage "bin\eling.exe"
    if (-not (Test-Path $sourceExe)) {
        throw "Archive $asset does not contain bin\eling.exe"
    }

    $binDir = Join-Path $DestDir "bin"
    New-Item -ItemType Directory -Force -Path $binDir | Out-Null
    Install-BinarySafely -SourceExe $sourceExe -DestExe (Join-Path $binDir "eling.exe")

    $stageIntegrations = Join-Path $stage "integrations"
    $destIntegrations = Join-Path $DestDir "integrations"
    if (Test-Path $stageIntegrations) {
        if (Test-Path $destIntegrations) {
            Remove-Item -Path $destIntegrations -Recurse -Force
        }
        Copy-Item -Path $stageIntegrations -Destination $destIntegrations -Recurse -Force
    }

    foreach ($docFile in @("README.md", "LICENSE", "NOTICE")) {
        $srcDoc = Join-Path $stage $docFile
        if (Test-Path $srcDoc) {
            Copy-Item -Path $srcDoc -Destination (Join-Path $DestDir $docFile) -Force
        }
    }

    Write-Log "Installed eling binary to $(Join-Path $binDir 'eling.exe')"
}

function Install-AntigravityPlugin {
    param(
        [string]$Target,
        [string]$ResolvedVersion,
        [string]$TempRoot
    )
    $asset = "eling-$Target.zip"
    $url = Get-ReleaseAssetUrl -AssetName $asset -ResolvedVersion $ResolvedVersion
    $archive = Join-Path $TempRoot $asset
    $stage = Join-Path $TempRoot "plugin"
    $pluginDir = Join-Path $env:USERPROFILE ".gemini\config\plugins\eling"

    Write-Log "Downloading Antigravity plugin ($asset)..."
    Invoke-DownloadFile -Url $url -Destination $archive

    Expand-ZipArchive -ArchivePath $archive -DestinationPath $stage
    $extractedPlugin = Join-Path $stage "eling"
    if (-not (Test-Path $extractedPlugin)) {
        throw "Plugin archive $asset does not contain eling\"
    }

    New-Item -ItemType Directory -Force -Path (Join-Path $pluginDir "rules") | Out-Null
    Copy-Item -Path (Join-Path $extractedPlugin "plugin.json") -Destination (Join-Path $pluginDir "plugin.json") -Force
    Copy-Item -Path (Join-Path $extractedPlugin "hooks.json") -Destination (Join-Path $pluginDir "hooks.json") -Force

    $destRules = Join-Path $pluginDir "rules\AGENTS.md"
    $srcRules = Join-Path $extractedPlugin "rules\AGENTS.md"
    if ((-not (Test-Path $destRules)) -and (Test-Path $srcRules)) {
        Copy-Item -Path $srcRules -Destination $destRules -Force
    }

    Write-Log "Wired Antigravity plugin at $pluginDir"
}

function Install-JsonHooksSafely {
    param(
        [string]$Label,
        [string]$SourcePath,
        [string]$DestDir
    )
    if (-not (Test-Path $SourcePath)) {
        Write-Warn "Template missing: $SourcePath"
        return
    }
    New-Item -ItemType Directory -Force -Path $DestDir | Out-Null
    $destPath = Join-Path $DestDir "hooks.json"
    $sidecarPath = Join-Path $DestDir "hooks.eling.json"

    if (-not (Test-Path $destPath)) {
        Copy-Item -Path $SourcePath -Destination $destPath -Force
        Write-Log "Wired $Label hooks at $destPath"
        return
    }

    $existing = Get-Content -Path $destPath -Raw -ErrorAction SilentlyContinue
    if ($existing -and $existing.Contains("eling hook")) {
        Write-Log "$Label hooks already configured at $destPath"
    } else {
        Copy-Item -Path $SourcePath -Destination $sidecarPath -Force
        Write-Warn "$destPath already exists. Saved eling template to $sidecarPath — merge manually to preserve existing hooks."
    }
}

function Install-OpenCodePlugin {
    param([string]$DestDir)
    $src = Join-Path $DestDir "integrations\opencode\eling-plugin.ts"
    if (-not (Test-Path $src)) {
        Write-Warn "Template missing: $src"
        return
    }
    $pluginsDir = Join-Path $env:USERPROFILE ".config\opencode\plugins"
    New-Item -ItemType Directory -Force -Path $pluginsDir | Out-Null
    Copy-Item -Path $src -Destination (Join-Path $pluginsDir "eling-plugin.ts") -Force
    Write-Log "Wired OpenCode plugin at $(Join-Path $pluginsDir 'eling-plugin.ts')"
}

function Install-Harnesses {
    param(
        [string]$HarnessList,
        [string]$Target,
        [string]$ResolvedVersion,
        [string]$DestDir,
        [string]$TempRoot
    )
    if ([string]::IsNullOrWhiteSpace($HarnessList)) {
        return
    }

    $items = $HarnessList.ToLowerInvariant() -split '[,\s]+' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
    foreach ($item in $items) {
        switch ($item) {
            "none" { }
            "all" {
                Install-AntigravityPlugin -Target $Target -ResolvedVersion $ResolvedVersion -TempRoot $TempRoot
                Install-JsonHooksSafely -Label "Codex CLI" -SourcePath (Join-Path $DestDir "integrations\codex\hooks.json") -DestDir (Join-Path $env:USERPROFILE ".codex")
                Install-JsonHooksSafely -Label "Cursor" -SourcePath (Join-Path $DestDir "integrations\cursor\hooks.json") -DestDir (Join-Path $env:USERPROFILE ".cursor")
                Install-OpenCodePlugin -DestDir $DestDir
            }
            "antigravity" {
                Install-AntigravityPlugin -Target $Target -ResolvedVersion $ResolvedVersion -TempRoot $TempRoot
            }
            "codex" {
                Install-JsonHooksSafely -Label "Codex CLI" -SourcePath (Join-Path $DestDir "integrations\codex\hooks.json") -DestDir (Join-Path $env:USERPROFILE ".codex")
            }
            "cursor" {
                Install-JsonHooksSafely -Label "Cursor" -SourcePath (Join-Path $DestDir "integrations\cursor\hooks.json") -DestDir (Join-Path $env:USERPROFILE ".cursor")
            }
            "opencode" {
                Install-OpenCodePlugin -DestDir $DestDir
            }
            default {
                Write-Warn "Unknown harness '$item'. Valid options: antigravity, codex, cursor, opencode, all, none."
            }
        }
    }
}

function Install-Skill {
    Write-Log "Installing eling agent skill..."
    if (Get-Command npx -ErrorAction SilentlyContinue) {
        & npx skills@latest add withabdul/eling
        if ($LASTEXITCODE -ne 0) {
            Write-Warn "Skill install exited non-zero. Run manually: npx skills@latest add withabdul/eling"
        }
    } elseif (Get-Command bunx -ErrorAction SilentlyContinue) {
        & bunx skills@latest add withabdul/eling
        if ($LASTEXITCODE -ne 0) {
            Write-Warn "Skill install exited non-zero. Run manually: bunx skills@latest add withabdul/eling"
        }
    } else {
        Write-Warn "Neither npx nor bunx found. Install Node.js or Bun, then run: npx skills@latest add withabdul/eling"
    }
}

function Set-EmbedEnvVars {
    param(
        [string]$Provider,
        [string]$Url,
        [string]$Model,
        [string]$TimeoutMs,
        [bool]$SkipPersist
    )
    $vars = @{
        "ELING_EMBED_PROVIDER"   = $Provider
        "ELING_EMBED_URL"        = $Url
        "ELING_EMBED_MODEL"      = $Model
        "ELING_EMBED_TIMEOUT_MS" = $TimeoutMs
    }
    foreach ($key in $vars.Keys) {
        Set-Item -Path "Env:$key" -Value $vars[$key]
        if (-not $SkipPersist) {
            [Environment]::SetEnvironmentVariable($key, $vars[$key], "User")
        }
    }
    if (-not $SkipPersist) {
        Write-Log "Persisted User env vars: ELING_EMBED_PROVIDER=$Provider, ELING_EMBED_MODEL=$Model"
    }
}

function Configure-Embedding {
    param(
        [string]$Mode,
        [string]$ModelOverride,
        [string]$DestDir,
        [bool]$SkipPersist
    )
    if ([string]::IsNullOrWhiteSpace($Mode)) {
        return
    }

    if ($Mode -eq "ollama") {
        $model = if ([string]::IsNullOrWhiteSpace($ModelOverride)) { "embeddinggemma-2" } else { $ModelOverride }
        if (Get-Command ollama -ErrorAction SilentlyContinue) {
            Write-Log "Pulling EmbeddingGemma 2 via Ollama ($model)..."
            & ollama pull $model
            if ($LASTEXITCODE -ne 0) {
                Write-Warn "Failed to pull '$model'. Ensure Ollama is running and retry: ollama pull $model"
            }
        } else {
            Write-Warn "Ollama not found. Install from https://ollama.com/download (or: winget install Ollama.Ollama), then run: ollama pull $model"
        }
        Set-EmbedEnvVars -Provider "ollama" -Url "http://127.0.0.1:11434" -Model $model -TimeoutMs "250" -SkipPersist $SkipPersist
    } elseif ($Mode -eq "llama-server") {
        $hfModel = if ([string]::IsNullOrWhiteSpace($ModelOverride)) { "unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL" } else { $ModelOverride }
        $binDir = Join-Path $DestDir "bin"
        New-Item -ItemType Directory -Force -Path $binDir | Out-Null

        $psLauncher = Join-Path $binDir "eling-embed-server.ps1"
        $cmdLauncher = Join-Path $binDir "eling-embed-server.cmd"

        $psContent = "& llama-server -hf `"$hfModel`" --no-mmproj --embeddings --host 127.0.0.1 --port 8080 -c 8192 -b 8192 -ub 8192 @args`r`n"
        $cmdContent = "@echo off`r`nllama-server -hf `"$hfModel`" --no-mmproj --embeddings --host 127.0.0.1 --port 8080 -c 8192 -b 8192 -ub 8192 %*`r`n"

        Set-Content -Path $psLauncher -Value $psContent -Encoding UTF8
        Set-Content -Path $cmdLauncher -Value $cmdContent -Encoding ASCII
        Write-Log "Created llama-server launchers in $binDir (eling-embed-server)"

        if (-not (Get-Command llama-server -ErrorAction SilentlyContinue)) {
            Write-Warn "llama-server not found. Install llama.cpp (e.g. winget install ggml.llamacpp), then run: eling-embed-server"
        } else {
            Write-Log "Start the local Unsloth EmbeddingGemma 2 server anytime with: eling-embed-server"
        }
        Set-EmbedEnvVars -Provider "openai-compatible" -Url "http://127.0.0.1:8080/v1" -Model "embeddinggemma-2" -TimeoutMs "300" -SkipPersist $SkipPersist
    }
}

function Test-InteractiveConsole {
    if ($script:TopInvocationLine -match '(?i)\b(iex|Invoke-Expression)\b') {
        return $false
    }
    try {
        return (-not [Console]::IsInputRedirected) -and (-not [Console]::IsOutputRedirected)
    } catch {
        return $false
    }
}

function Invoke-Uninstall {
    param(
        [string]$DestDir,
        [bool]$SkipPath
    )
    Write-Log "Uninstalling eling from $DestDir..."
    foreach ($sub in @("bin", "integrations")) {
        $path = Join-Path $DestDir $sub
        if (Test-Path $path) {
            Remove-Item -Path $path -Recurse -Force
        }
    }
    foreach ($docFile in @("README.md", "LICENSE", "NOTICE")) {
        $path = Join-Path $DestDir $docFile
        if (Test-Path $path) {
            Remove-Item -Path $path -Force
        }
    }
    if (-not $SkipPath) {
        Remove-UserPathEntry -BinDir (Join-Path $DestDir "bin")
    }
    Write-Log "Removed eling binaries and integrations."
    Write-Log "Preserved user data (memory.db, config.json, AGENTS.md) in $DestDir."
    Write-Log "To erase all memory data permanently, remove $DestDir manually."
}

if ($Help) {
    Show-Help
    return
}

$resolvedVersion = if (-not [string]::IsNullOrWhiteSpace($Version)) { $Version } elseif ($env:ELING_VERSION) { $env:ELING_VERSION } else { "latest" }
$resolvedInstallDir = if (-not [string]::IsNullOrWhiteSpace($InstallDir)) { $InstallDir } elseif ($env:ELING_INSTALL_DIR) { $env:ELING_INSTALL_DIR } else { $DefaultInstallDir }
$resolvedHarness = if (-not [string]::IsNullOrWhiteSpace($Harness)) { $Harness } elseif ($env:ELING_HARNESS) { $env:ELING_HARNESS } else { "" }
$resolvedWithSkill = $WithSkill.IsPresent -or (Test-Truthy $env:ELING_WITH_SKILL)
$rawEmbed = if (-not [string]::IsNullOrWhiteSpace($Embed)) { $Embed } elseif ($WithEmbed.IsPresent) { "ollama" } elseif ($env:ELING_EMBED) { $env:ELING_EMBED } else { "" }
$resolvedEmbedMode = Resolve-EmbedMode $rawEmbed
$resolvedEmbedModel = if (-not [string]::IsNullOrWhiteSpace($EmbedModel)) { $EmbedModel } elseif ($env:ELING_EMBED_MODEL) { $env:ELING_EMBED_MODEL } else { "" }
$resolvedNoModifyPath = $NoModifyPath.IsPresent -or (Test-Truthy $env:ELING_NO_MODIFY_PATH)
$resolvedUninstall = $Uninstall.IsPresent -or (Test-Truthy $env:ELING_UNINSTALL)
$resolvedYes = $Yes.IsPresent -or (Test-Truthy $env:ELING_YES)

$hasExplicitOptions = (-not [string]::IsNullOrWhiteSpace($resolvedHarness)) -or $resolvedWithSkill -or (-not [string]::IsNullOrWhiteSpace($resolvedEmbedMode)) -or (-not [string]::IsNullOrWhiteSpace($resolvedEmbedModel))

if ($resolvedUninstall) {
    Invoke-Uninstall -DestDir $resolvedInstallDir -SkipPath $resolvedNoModifyPath
    return
}

if ((-not $resolvedYes) -and (-not $hasExplicitOptions) -and (Test-InteractiveConsole)) {
    Write-Host ""
    Write-Host "Optional setup (press Enter to skip any step):"
    $replyHarness = Read-Host "  1) Wire harness hooks/plugins? [antigravity/codex/cursor/opencode/all, default: skip]"
    if (-not [string]::IsNullOrWhiteSpace($replyHarness)) {
        $resolvedHarness = $replyHarness.Trim()
    }
    $replySkill = Read-Host "  2) Install eling agent skill (npx skills@latest add withabdul/eling)? [y/N]"
    if ($replySkill -match '^(?i)y(es)?$') {
        $resolvedWithSkill = $true
    }
    $replyEmbed = Read-Host "  3) Configure EmbeddingGemma 2? [ollama/llama-server, default: skip (FTS5-only)]"
    if (-not [string]::IsNullOrWhiteSpace($replyEmbed)) {
        $resolvedEmbedMode = Resolve-EmbedMode $replyEmbed
    }
}

$target = Get-WindowsTarget
$tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("eling-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tempRoot | Out-Null

try {
    Install-CliBundle -Target $target -ResolvedVersion $resolvedVersion -DestDir $resolvedInstallDir -TempRoot $tempRoot
    Install-Harnesses -HarnessList $resolvedHarness -Target $target -ResolvedVersion $resolvedVersion -DestDir $resolvedInstallDir -TempRoot $tempRoot
    Configure-Embedding -Mode $resolvedEmbedMode -ModelOverride $resolvedEmbedModel -DestDir $resolvedInstallDir -SkipPersist $resolvedNoModifyPath
    if (-not $resolvedNoModifyPath) {
        Add-UserPathEntry -BinDir (Join-Path $resolvedInstallDir "bin")
    }
    if ($resolvedWithSkill) {
        Install-Skill
    }

    $installedExe = Join-Path $resolvedInstallDir "bin\eling.exe"
    if (Test-Path $installedExe) {
        try {
            $verOut = & $installedExe --version 2>$null
            if ($LASTEXITCODE -eq 0 -and $verOut) {
                Write-Log "Verified: $verOut"
            }
        } catch {
        }
    }

    Write-Host ""
    Write-Log "Installation complete."
    if (-not $resolvedNoModifyPath) {
        Write-Log "Restart your terminal or coding agent so it picks up the updated PATH."
    } else {
        Write-Log "Add $(Join-Path $resolvedInstallDir 'bin') to your PATH to invoke 'eling' directly."
    }
    if (-not [string]::IsNullOrWhiteSpace($resolvedEmbedMode)) {
        Write-Log "Run 'eling sleep --json' once your embedding server is running to backfill vectors."
    }
} finally {
    if (Test-Path $tempRoot) {
        Remove-Item -Path $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}

[CmdletBinding()]
param(
    [Parameter(Position = 0)][string]$Version = "",
    [Parameter(Position = 1)][string]$Notes = ""
)

# Windows PowerShell equivalent of scripts/release.sh.
#
#   scripts\release.cmd 0.2.0 "Fixes and improvements"
#
# Bumps the version in tauri.conf.json / src-tauri/Cargo.toml /
# frontend/Cargo.toml, commits and pushes to main. Nothing is built locally:
# .github/workflows/release.yml detects the new version, creates the tag,
# builds and signs all platforms (desktop + Android APK), and publishes the
# GitHub Release + latest.json consumed by the in-app updater.

$ErrorActionPreference = "Stop"
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)

function Fail([string]$Message) {
    [Console]::Error.WriteLine($Message)
    exit 1
}

try {
    # scripts\release.cmd passes positional arguments through the environment
    # so notes starting with "-" are not parsed as PowerShell parameters.
    if (-not $PSBoundParameters.ContainsKey("Version")) {
        $Version = $env:SUPER_TODO_RELEASE_VERSION
    }
    if (-not $PSBoundParameters.ContainsKey("Notes")) {
        $Notes = $env:SUPER_TODO_RELEASE_NOTES
    }
    if ($null -eq $Version) { $Version = "" }
    if ($null -eq $Notes) { $Notes = "" }

    if ($Version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+$') {
        Fail "Usage: scripts\release.cmd <major.minor.patch> [release notes]"
    }

    $Root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot "..")).Path
    Set-Location -LiteralPath $Root

    $branchLines = @(& git branch --show-current)
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $Branch = ($branchLines -join "`n").Trim()
    if ($Branch -ne "main") {
        Fail ("Switch to main before releasing (currently on " + $Branch + ").")
    }

    $statusLines = @(& git status --porcelain)
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    if ($statusLines.Count -gt 0) {
        Fail "Working tree is not clean. Commit or stash your changes first."
    }

    $ConfPath = Join-Path $Root "src-tauri/tauri.conf.json"
    $confText = [System.IO.File]::ReadAllText($ConfPath, [System.Text.Encoding]::UTF8)
    try {
        $confData = $confText | ConvertFrom-Json
    } catch {
        Fail ("Could not read version from src-tauri/tauri.conf.json: " + $_.Exception.Message)
    }
    if ($null -eq $confData -or $null -eq $confData.version) {
        Fail "Could not read version from src-tauri/tauri.conf.json"
    }
    $Current = [string]$confData.version
    if ($Current -eq $Version) {
        Fail ("Version is already " + $Version + "; bump it to trigger a new release.")
    }

    $confPattern = '(?m)^([ \t]*"version"[ \t]*:[ \t]*")[^"]*(")'
    $confUpdated = $null
    if ([regex]::Matches($confText, $confPattern).Count -ge 1) {
        $candidate = [regex]::Replace($confText, $confPattern, ('${1}' + $Version + '${2}'), 1)
        try {
            $confCheck = $candidate | ConvertFrom-Json
        } catch {
            $confCheck = $null
        }
        if ($null -ne $confCheck -and [string]$confCheck.version -eq $Version) {
            $confUpdated = $candidate
        }
    }
    if ($null -eq $confUpdated) {
        # Unusual formatting (for example a minified config): fall back to a
        # JSON round-trip like release.sh's Python implementation.
        $confData.version = $Version
        $confUpdated = ($confData | ConvertTo-Json -Depth 100) + "`n"
        try {
            $confCheck = $confUpdated | ConvertFrom-Json
        } catch {
            $confCheck = $null
        }
        if ($null -eq $confCheck -or [string]$confCheck.version -ne $Version) {
            Fail "Could not bump version in src-tauri/tauri.conf.json"
        }
    }
    [System.IO.File]::WriteAllText($ConfPath, $confUpdated, $Utf8NoBom)

    foreach ($name in @("src-tauri/Cargo.toml", "frontend/Cargo.toml")) {
        $path = Join-Path $Root $name
        $text = [System.IO.File]::ReadAllText($path, [System.Text.Encoding]::UTF8)
        $cargoPattern = '(?m)^version = "[^"]+"'
        if ([regex]::Matches($text, $cargoPattern).Count -lt 1) {
            Fail ("Could not bump version in " + $name)
        }
        $updated = [regex]::Replace($text, $cargoPattern, ('version = "' + $Version + '"'), 1)
        [System.IO.File]::WriteAllText($path, $updated, $Utf8NoBom)
    }

    & git add src-tauri/tauri.conf.json src-tauri/Cargo.toml frontend/Cargo.toml
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    if ($Notes.Length -gt 0) {
        & git commit -m ("chore: release v" + $Version) -m $Notes
    } else {
        & git commit -m ("chore: release v" + $Version)
    }
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    & git push origin main
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    Write-Host ""
    Write-Host ("==> Pushed v" + $Version + " to main. The release workflow is now running:")
    Write-Host "    https://github.com/quhxuxm/super-todo/actions/workflows/release.yml"
} catch {
    Fail $_.Exception.Message
}

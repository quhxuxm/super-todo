[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [string]$Notes = ""
)

$ErrorActionPreference = "Stop"
$Utf8NoBom = [System.Text.UTF8Encoding]::new($false)
$Repo = "quhxuxm/super-todo"

function Fail([string]$Message) {
    Write-Host ""
    Write-Host ("Release failed: " + $Message) -ForegroundColor Red
    exit 1
}

function Find-Executable {
    param([Parameter(Mandatory = $true)][string]$Name)
    $cmd = Get-Command $Name -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($cmd) {
        if ($cmd.Path) { return $cmd.Path }
        if ($cmd.Source) { return $cmd.Source }
    }
    return $null
}

function Invoke-External {
    param(
        [Parameter(Mandatory = $true)][string]$FilePath,
        [string[]]$Arguments = @()
    )
    $command = "+ " + $FilePath
    if ($Arguments.Count -gt 0) { $command += " " + ($Arguments -join " ") }
    Write-Host $command
    $global:LASTEXITCODE = 0
    & $FilePath @Arguments
    $code = $LASTEXITCODE
    if ($code -ne 0) {
        throw ("Command failed with exit code " + $code)
    }
}

function Find-Bundle {
    param(
        [Parameter(Mandatory = $true)][string]$BundleDir,
        [Parameter(Mandatory = $true)][string]$Pattern,
        [string]$Contains = ""
    )
    $matches = @(
        Get-ChildItem -Path (Join-Path $BundleDir $Pattern) -File -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -notlike "*.sig" } |
            Sort-Object Name
    )
    if ($Contains) {
        $matches = @($matches | Where-Object { $_.Name -like ("*" + $Contains + "*") })
    }
    if ($matches.Count -eq 0) { return $null }
    return $matches[0]
}

function Add-Platform {
    param([Parameter(Mandatory = $true)][string]$Key, $Artifact)
    if (-not $Artifact) { return }
    $sigPath = $Artifact.FullName + ".sig"
    if (-not (Test-Path -LiteralPath $sigPath -PathType Leaf)) {
        Write-Host ("  ! missing signature for " + $Artifact.Name + ", skipping")
        return
    }
    $name = [System.Uri]::EscapeDataString($Artifact.Name)
    $script:platforms[$Key] = [ordered]@{
        signature = [System.IO.File]::ReadAllText($sigPath).Trim()
        url       = "https://github.com/$Repo/releases/download/v$Version/$name"
    }
    $script:added++
    Write-Host ("  + " + $Key + ": " + $Artifact.Name)
}

try {
    if ($Version -notmatch '^\d+\.\d+\.\d+$') {
        Fail "Usage: scripts\release.cmd <major.minor.patch> [release notes]"
    }

    $Root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot "..")).Path
    $cargoBin = Join-Path $HOME ".cargo\bin"
    if ((Test-Path -LiteralPath $cargoBin -PathType Container) -and ($env:PATH -notlike ("*" + $cargoBin + "*"))) {
        $env:PATH = $cargoBin + [System.IO.Path]::PathSeparator + $env:PATH
    }
    if (-not $env:DX_HOME) {
        $env:DX_HOME = Join-Path $Root "frontend\target\dx-tools"
    }

    $Cargo = Find-Executable "cargo"
    if (-not $Cargo) {
        Fail "Rust/Cargo was not found. Install Rust from https://rustup.rs and reopen the terminal."
    }
    try {
        Invoke-External $Cargo @("tauri", "--version") | Out-Null
    } catch {
        Fail "Tauri CLI was not found. Install it with: cargo install tauri-cli --version '^2' --locked"
    }
    if (-not (Find-Executable "dx")) {
        Fail "Dioxus CLI was not found. Install it with: cargo install dioxus-cli --version 0.7.12 --locked"
    }

    if ($env:TAURI_SIGNING_PRIVATE_KEY) {
        Write-Host "==> Using signing key from TAURI_SIGNING_PRIVATE_KEY"
    } else {
        $HomeDir = if ($HOME) { $HOME } else { $env:USERPROFILE }
        $Key = Join-Path $HomeDir ".tauri\super-todo.key"
        if (-not (Test-Path -LiteralPath $Key -PathType Leaf)) {
            Fail ("Missing signing key: set TAURI_SIGNING_PRIVATE_KEY or create " + $Key + "`n" +
                "Generate one with: cargo tauri signer generate -w " + $Key + " --ci")
        }
        $env:TAURI_SIGNING_PRIVATE_KEY = [System.IO.File]::ReadAllText($Key).Trim()
    }
    if ($env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD) {
        Write-Host "==> Using signing key password from TAURI_SIGNING_PRIVATE_KEY_PASSWORD"
    }

    Write-Host ("==> Bumping version to " + $Version)
    $ConfPath = Join-Path $Root "src-tauri\tauri.conf.json"
    $confText = [System.IO.File]::ReadAllText($ConfPath, [System.Text.Encoding]::UTF8)
    if ($confText -notmatch '(?m)^[ \t]*"version"[ \t]*:[ \t]*"' + [regex]::Escape($Version) + '"') {
        $confUpdated = [regex]::Replace($confText, '(?m)^([ \t]*"version"[ \t]*:[ \t]*")[^"]*(")', ('${1}' + $Version + '${2}'), 1)
        if ($confUpdated -eq $confText) { Fail ("Could not bump version in " + $ConfPath) }
        [System.IO.File]::WriteAllText($ConfPath, $confUpdated, $Utf8NoBom)
    }

    foreach ($name in @("src-tauri\Cargo.toml", "frontend\Cargo.toml")) {
        $path = Join-Path $Root $name
        $text = [System.IO.File]::ReadAllText($path, [System.Text.Encoding]::UTF8)
        if ($text -notmatch '(?m)^version = "' + [regex]::Escape($Version) + '"$') {
            $updated = [regex]::Replace($text, '(?m)^version = "[^"]+"', ('version = "' + $Version + '"'), 1)
            if ($updated -eq $text) { Fail ("Could not bump version in " + $name) }
            [System.IO.File]::WriteAllText($path, $updated, $Utf8NoBom)
        }
    }

    Write-Host "==> Building signed desktop bundles"
    Push-Location -LiteralPath (Join-Path $Root "src-tauri")
    try {
        Invoke-External $Cargo @("tauri", "build")
    } finally {
        Pop-Location
    }

    Write-Host "==> Generating latest.json"
    $procArch = if ($env:PROCESSOR_ARCHITECTURE) {
        $env:PROCESSOR_ARCHITECTURE
    } else {
        [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
    }
    if ($procArch -match '^(AMD64|x86_64)$') {
        $arch = "x86_64"
    } elseif ($procArch -match '^(ARM64|aarch64)$') {
        $arch = "aarch64"
    } else {
        $arch = $procArch.ToLowerInvariant()
    }
    $installerArch = if ($arch -eq "x86_64") { "x64" } elseif ($arch -eq "aarch64") { "arm64" } else { $arch }
    $currentKeys = @("windows-$arch", "windows-$arch-nsis", "windows-$arch-msi")

    $manifestPath = Join-Path $Root "src-tauri\latest.json"
    $script:platforms = [ordered]@{}
    if (Test-Path -LiteralPath $manifestPath -PathType Leaf) {
        try {
            $existing = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
            if ($existing.platforms -is [pscustomobject]) {
                foreach ($prop in $existing.platforms.PSObject.Properties) {
                    if ($currentKeys -notcontains $prop.Name) {
                        $script:platforms[$prop.Name] = $prop.Value
                    }
                }
            }
        } catch {
            Write-Host ("  ! could not read existing latest.json (" + $_.Exception.Message + "); starting fresh")
        }
    }

    $script:added = 0
    $bundleDir = Join-Path $Root "src-tauri\target\release\bundle"
    $nsis = Find-Bundle $bundleDir "nsis\*-setup.exe" $installerArch
    if (-not $nsis) { $nsis = Find-Bundle $bundleDir "nsis\*-setup.exe" }
    Add-Platform "windows-$arch" $nsis
    Add-Platform "windows-$arch-nsis" $nsis
    $msi = Find-Bundle $bundleDir "msi\*.msi" $installerArch
    if (-not $msi) { $msi = Find-Bundle $bundleDir "msi\*.msi" }
    Add-Platform "windows-$arch-msi" $msi

    if ($script:added -eq 0) {
        Fail "No updater artifacts found. Was the build signed and createUpdaterArtifacts enabled?"
    }

    $manifest = [ordered]@{
        version   = $Version
        notes     = $Notes
        pub_date  = [DateTime]::UtcNow.ToString("yyyy-MM-ddTHH:mm:ssZ")
        platforms = $script:platforms
    }
    $json = $manifest | ConvertTo-Json -Depth 6
    [System.IO.File]::WriteAllText($manifestPath, $json + "`n", $Utf8NoBom)
    Write-Host ("  wrote " + $manifestPath + " (" + $script:added + " local entries)")

    Write-Host ""
    Write-Host "==> Review, then publish:"
    Write-Host "    git add src-tauri/tauri.conf.json src-tauri/Cargo.toml frontend/Cargo.toml src-tauri/Cargo.lock frontend/Cargo.lock"
    Write-Host ("    git commit -m 'chore: release v" + $Version + "'")
    Write-Host ("    git tag v" + $Version + " && git push && git push origin v" + $Version)
    Write-Host ""
    Write-Host "To build macOS, Windows and Linux together, pushing the tag triggers"
    Write-Host ".github/workflows/release.yml, which merges all platforms into latest.json"
    Write-Host "and creates the GitHub Release."
    Write-Host ""
    Write-Host "For a single-platform release, run:"
    Write-Host ("    gh release create v" + $Version + " --title 'Super Todo v" + $Version + "' --notes `"" + $Notes + "`" \")
    Write-Host "      src-tauri/latest.json \"
    Write-Host "      <every artifact listed in latest.json and its matching .sig file>"
    Write-Host ""
    Write-Host "Note: also upload the .sig files for every platform-specific artifact listed in latest.json."
    exit 0
} catch {
    Fail $_.Exception.Message
}

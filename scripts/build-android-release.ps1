[CmdletBinding()]
param(
    [string]$Targets = "",
    [switch]$SplitPerAbi,
    [switch]$Aab,
    [string]$Keystore = "",
    [string]$KeyAlias = "",
    [Alias("v")]
    [switch]$VerboseOutput,
    [switch]$Help
)

$ErrorActionPreference = "Stop"

function Show-Usage {
    @"
Usage: scripts\build-android-release.cmd [options]

Builds a self-signed release Android APK on Windows.

Options:
  -Targets LIST       Comma-separated ABIs: aarch64,armv7,i686,x86_64 (default: all)
  -SplitPerAbi        Build separate APKs per ABI instead of one universal APK
  -Aab                Also build an Android App Bundle (.aab)
  -Keystore PATH      Use an existing JKS/PKCS12 signing keystore
  -KeyAlias ALIAS     Signing key alias inside the keystore
  -VerboseOutput      Pass verbose output to the Tauri CLI (alias: -v)
  -Help               Show this help

Environment overrides:
  ANDROID_HOME / ANDROID_SDK_ROOT, NDK_HOME / ANDROID_NDK_HOME, JAVA_HOME, DX_HOME
  ANDROID_KEYSTORE_PATH, ANDROID_KEYSTORE_PASSWORD, ANDROID_KEY_ALIAS, ANDROID_KEY_PASSWORD
"@ | Write-Host
}

if ($Help) {
    Show-Usage
    exit 0
}

$ScriptDir = $PSScriptRoot
$Root = (Resolve-Path -LiteralPath (Join-Path $ScriptDir "..")).Path
$TauriDir = Join-Path $Root "src-tauri"
$AndroidDir = Join-Path $TauriDir "gen\android"
$AndroidRes = Join-Path $AndroidDir "app\src\main\res"
$AndroidIcons = Join-Path $TauriDir "icons\android"
$KeystoreDir = Join-Path $TauriDir "android-keystore"
$DefaultKeystore = Join-Path $KeystoreDir "super-todo-release.jks"
$CredentialsFile = Join-Path $KeystoreDir "keystore.properties"
$GradleKeystoreProperties = Join-Path $AndroidDir "keystore.properties"

$SignStart = '// >>> super-todo release signing >>>'
$SignEnd = '// <<< super-todo release signing <<<'
$AllTargets = @("aarch64", "armv7", "i686", "x86_64")
$script:TargetList = @()

function Fail([string]$Message) {
    Write-Host ""
    Write-Host ("Build failed: " + $Message) -ForegroundColor Red
    exit 1
}

function Invoke-External {
    param(
        [Parameter(Mandatory = $true)][string]$FilePath,
        [string[]]$Arguments = @(),
        [switch]$Capture,
        [switch]$HideArguments
    )
    $command = "+ " + $FilePath
    if (-not $HideArguments -and $Arguments.Count -gt 0) {
        $command += " " + ($Arguments -join " ")
    }
    Write-Host $command
    if ($Capture) {
        $previousErrorAction = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        try {
            $output = & $FilePath @Arguments 2>&1
            $code = $LASTEXITCODE
        } finally {
            $ErrorActionPreference = $previousErrorAction
        }
        $text = ($output | Out-String)
        if ($code -ne 0) {
            Write-Host $text
            throw ("Command failed with exit code " + $code)
        }
        return $text
    }
    & $FilePath @Arguments
    $code = $LASTEXITCODE
    if ($code -ne 0) {
        throw ("Command failed with exit code " + $code)
    }
}

function Find-Executable {
    param(
        [Parameter(Mandatory = $true)][string]$Name,
        [string[]]$ExtraDirs = @()
    )
    $cmd = Get-Command $Name -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($cmd) {
        if ($cmd.Path) { return $cmd.Path }
        if ($cmd.Source) { return $cmd.Source }
    }
    $dirs = @()
    $dirs += $ExtraDirs
    $dirs += (Join-Path $HOME ".cargo\bin")
    foreach ($dir in $dirs) {
        if (-not $dir) { continue }
        foreach ($ext in @("", ".exe", ".cmd", ".bat")) {
            $candidate = Join-Path $dir ($Name + $ext)
            if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
        }
    }
    return $null
}

function Resolve-FullPath {
    param([Parameter(Mandatory = $true)][string]$Value)
    if ($Value.StartsWith("~/") -or $Value.StartsWith("~\")) {
        $Value = Join-Path $HOME $Value.Substring(2)
    }
    if (-not [System.IO.Path]::IsPathRooted($Value)) {
        $Value = Join-Path (Get-Location).Path $Value
    }
    return [System.IO.Path]::GetFullPath($Value)
}

function Get-AndroidSdk {
    foreach ($key in @("ANDROID_HOME", "ANDROID_SDK_ROOT")) {
        $value = [Environment]::GetEnvironmentVariable($key)
        if ($value -and (Test-Path -LiteralPath $value -PathType Container)) {
            return (Resolve-Path -LiteralPath $value).Path
        }
    }
    $candidates = @()
    if ($env:LOCALAPPDATA) {
        $candidates += (Join-Path $env:LOCALAPPDATA "Android\Sdk")
    }
    $candidates += (Join-Path $HOME "Library\Android\sdk")
    $candidates += (Join-Path $HOME "Android\Sdk")
    $localProps = Join-Path $AndroidDir "local.properties"
    if (Test-Path -LiteralPath $localProps -PathType Leaf) {
        foreach ($line in Get-Content -LiteralPath $localProps -Encoding UTF8) {
            if ($line -match '^sdk\.dir=(.*)$') {
                $raw = $Matches[1].Trim()
                $raw = $raw -replace '\\\\', '\' -replace '\\:', ':'
                $candidates = @($raw) + $candidates
            }
        }
    }
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Container)) {
            return (Resolve-Path -LiteralPath $candidate).Path
        }
    }
    return $null
}

function Get-VersionSortKey([string]$Name) {
    $parts = @($Name -split '[^0-9]+' | Where-Object { $_ -ne "" } | ForEach-Object { [int]$_ })
    while ($parts.Count -lt 4) { $parts += 0 }
    return ([long]1000000 * [long]$parts[0] + [long]100000 * [long]$parts[1] + [long]1000 * [long]$parts[2] + [long]$parts[3])
}

function Get-AndroidNdk([string]$Sdk) {
    foreach ($key in @("NDK_HOME", "ANDROID_NDK_HOME")) {
        $value = [Environment]::GetEnvironmentVariable($key)
        if ($value -and (Test-Path -LiteralPath $value -PathType Container)) {
            return (Resolve-Path -LiteralPath $value).Path
        }
    }
    if (-not $Sdk) { return $null }
    $ndkRoot = Join-Path $Sdk "ndk"
    if (Test-Path -LiteralPath $ndkRoot -PathType Container) {
        $versions = @(Get-ChildItem -LiteralPath $ndkRoot -Directory -ErrorAction SilentlyContinue | Sort-Object { Get-VersionSortKey $_.Name })
        if ($versions.Count -gt 0) { return $versions[-1].FullName }
    }
    $bundle = Join-Path $Sdk "ndk-bundle"
    if (Test-Path -LiteralPath $bundle -PathType Container) { return $bundle }
    return $null
}

function Get-JavaHomePath {
    if ($env:JAVA_HOME -and (Test-Path -LiteralPath $env:JAVA_HOME -PathType Container)) {
        return $env:JAVA_HOME
    }
    $candidates = @()
    if ($env:ProgramFiles) {
        $candidates += (Join-Path $env:ProgramFiles "Android\Android Studio\jbr")
    }
    if ($env:LOCALAPPDATA) {
        $candidates += (Join-Path $env:LOCALAPPDATA "Programs\Android\Android Studio\jbr")
    }
    $candidates += "/Applications/Android Studio.app/Contents/jbr/Contents/Home"
    $candidates += (Join-Path $HOME "android-studio/jbr")
    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath (Join-Path $candidate "bin") -PathType Container) {
            return $candidate
        }
    }
    $java = Find-Executable "java"
    if ($java) {
        $candidate = Split-Path -Parent (Split-Path -Parent $java)
        if (Find-Executable "keytool" @((Join-Path $candidate "bin"))) {
            return $candidate
        }
    }
    return $null
}

function Parse-Targets {
    if (-not $Targets) {
        return $AllTargets
    }
    $result = @()
    foreach ($raw in ($Targets -split ",")) {
        $item = $raw.Trim()
        if (-not $item) { continue }
        if ($AllTargets -notcontains $item) {
            Fail ("Unknown target '" + $item + "'. Valid targets: aarch64, armv7, i686, x86_64")
        }
        if ($result -notcontains $item) { $result += $item }
    }
    if ($result.Count -eq 0) { Fail "No targets specified" }
    return $result
}

function Get-RustTargetName([string]$Target) {
    switch ($Target) {
        "aarch64" { return "aarch64-linux-android" }
        "armv7" { return "armv7-linux-androideabi" }
        "i686" { return "i686-linux-android" }
        "x86_64" { return "x86_64-linux-android" }
    }
    return $Target
}

function Ensure-AndroidProject {
    if (-not (Test-Path -LiteralPath $AndroidDir -PathType Container)) {
        Write-Host "Android project is missing; generating src-tauri/gen/android ..."
        Invoke-External $Cargo @("tauri", "android", "init", "--ci")
    }
    if (-not (Test-Path -LiteralPath $AndroidDir -PathType Container)) {
        throw "Failed to locate src-tauri/gen/android after initialization."
    }
}

function Ensure-RustTargets {
    $rustup = Find-Executable "rustup"
    if (-not $rustup) {
        Write-Host "Warning: rustup was not found; skipping Rust Android target check."
        return
    }
    $installed = @((Invoke-External $rustup @("target", "list", "--installed") -Capture) -split "`r?`n" | ForEach-Object { $_.Trim() })
    $missing = @()
    foreach ($target in $script:TargetList) {
        $rustName = Get-RustTargetName $target
        if ($installed -notcontains $rustName) { $missing += $rustName }
    }
    if ($missing.Count -gt 0) {
        Write-Host ("Installing missing Rust targets: " + ($missing -join ", "))
        Invoke-External $rustup (@("target", "add") + $missing)
    }
}

function Sync-AndroidIcons {
    if (-not (Test-Path -LiteralPath $AndroidIcons -PathType Container)) {
        throw ("Missing Android icon resources at " + $AndroidIcons)
    }
    if (-not (Test-Path -LiteralPath $AndroidRes -PathType Container)) {
        throw ("Missing Android resource directory at " + $AndroidRes)
    }
    $count = 0
    $iconRoot = (Resolve-Path -LiteralPath $AndroidIcons).Path
    $files = @(Get-ChildItem -LiteralPath $AndroidIcons -Recurse -File)
    foreach ($file in $files) {
        $relative = $file.FullName.Substring($iconRoot.Length).TrimStart([char[]]@('\', '/'))
        $destination = Join-Path $AndroidRes $relative
        $destinationDir = Split-Path -Parent $destination
        if (-not (Test-Path -LiteralPath $destinationDir -PathType Container)) {
            New-Item -ItemType Directory -Path $destinationDir -Force | Out-Null
        }
        $needsCopy = $true
        if (Test-Path -LiteralPath $destination -PathType Leaf) {
            $sourceHash = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
            $destinationHash = (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash
            if ($sourceHash -eq $destinationHash) { $needsCopy = $false }
        }
        if ($needsCopy) {
            Copy-Item -LiteralPath $file.FullName -Destination $destination -Force
            $count++
        }
    }
    Write-Host ("Synced Android launcher icons (" + $count + " updated).")
}

function Read-PropertiesFile([string]$Path) {
    $data = @{}
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $data }
    foreach ($line in Get-Content -LiteralPath $Path -Encoding UTF8) {
        $trimmed = $line.Trim()
        if (-not $trimmed -or $trimmed.StartsWith("#") -or $trimmed.StartsWith("!")) { continue }
        $index = $trimmed.IndexOf("=")
        if ($index -lt 1) { continue }
        $key = $trimmed.Substring(0, $index).Trim()
        $value = $trimmed.Substring($index + 1).Trim()
        $data[$key] = $value
    }
    return $data
}

function Write-PropertiesFile([string]$Path, [string[]]$Lines) {
    $parent = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $parent -PathType Container)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    $content = ($Lines -join "`n") + "`n"
    [System.IO.File]::WriteAllText($Path, $content, ([System.Text.UTF8Encoding]::new($false)))
}

function Ensure-Keystore {
    $keystoreDirFull = [System.IO.Path]::GetFullPath($KeystoreDir)
    if (-not (Test-Path -LiteralPath $keystoreDirFull -PathType Container)) {
        New-Item -ItemType Directory -Path $keystoreDirFull -Force | Out-Null
    }
    $existing = Read-PropertiesFile $CredentialsFile

    $keystorePath = $null
    if ($Keystore) {
        $keystorePath = Resolve-FullPath $Keystore
    } elseif ($env:ANDROID_KEYSTORE_PATH) {
        $keystorePath = Resolve-FullPath $env:ANDROID_KEYSTORE_PATH
    } elseif ($existing.ContainsKey("keystoreFile") -and $existing["keystoreFile"]) {
        $recorded = $existing["keystoreFile"]
        if ([System.IO.Path]::IsPathRooted($recorded)) {
            $keystorePath = $recorded
        } else {
            $keystorePath = Join-Path $Root ($recorded -replace '/', '\')
        }
        if (-not (Test-Path -LiteralPath $keystorePath -PathType Leaf) -and (Test-Path -LiteralPath $DefaultKeystore -PathType Leaf)) {
            $keystorePath = $DefaultKeystore
        }
    } else {
        $keystorePath = $DefaultKeystore
    }

    $alias = ""
    if ($KeyAlias) { $alias = $KeyAlias }
    elseif ($env:ANDROID_KEY_ALIAS) { $alias = $env:ANDROID_KEY_ALIAS }
    elseif ($existing.ContainsKey("keyAlias") -and $existing["keyAlias"]) { $alias = $existing["keyAlias"] }
    else { $alias = "supertodo" }

    $password = ""
    if ($env:ANDROID_KEYSTORE_PASSWORD) { $password = $env:ANDROID_KEYSTORE_PASSWORD }
    elseif ($existing.ContainsKey("password")) { $password = $existing["password"] }

    $keyPassword = ""
    if ($env:ANDROID_KEY_PASSWORD) { $keyPassword = $env:ANDROID_KEY_PASSWORD }
    elseif ($existing.ContainsKey("keyPassword") -and $existing["keyPassword"]) { $keyPassword = $existing["keyPassword"] }
    else { $keyPassword = $password }

    if (Test-Path -LiteralPath $keystorePath -PathType Leaf) {
        if (-not $password) {
            Fail ("A signing keystore already exists at " + $keystorePath + ", but its password is unknown.`n" +
                "Set ANDROID_KEYSTORE_PASSWORD (and optionally ANDROID_KEY_ALIAS / ANDROID_KEY_PASSWORD).")
        }
        if (-not $keyPassword) { $keyPassword = $password }
    } else {
        if (-not $password) {
            $password = ([Guid]::NewGuid().ToString("N") + [Guid]::NewGuid().ToString("N"))
        }
        $keyPassword = $password
        $keytool = Find-Executable "keytool"
        if (-not $keytool -and $env:JAVA_HOME) {
            $candidate = Join-Path $env:JAVA_HOME "bin\keytool.exe"
            if (Test-Path -LiteralPath $candidate -PathType Leaf) { $keytool = $candidate }
        }
        if (-not $keytool) {
            Fail "keytool was not found. Install a JDK (17+) and make sure JAVA_HOME or keytool is on PATH."
        }
        $keytoolDir = Split-Path -Parent $keystorePath
        if (-not (Test-Path -LiteralPath $keytoolDir -PathType Container)) {
            New-Item -ItemType Directory -Path $keytoolDir -Force | Out-Null
        }
        Invoke-External $keytool @(
            "-genkeypair", "-v",
            "-keystore", $keystorePath,
            "-storetype", "PKCS12",
            "-alias", $alias,
            "-keyalg", "RSA",
            "-keysize", "2048",
            "-validity", "10000",
            "-storepass", $password,
            "-keypass", $password,
            "-dname", "CN=Super Todo, OU=Super Todo, O=Super Todo, L=Local, ST=Local, C=US",
            "-noprompt"
        ) -HideArguments
    }

    $rootFull = [System.IO.Path]::GetFullPath($Root)
    $keystoreFull = [System.IO.Path]::GetFullPath($keystorePath)
    $keystoreRecord = $keystoreFull
    $rootPrefix = $rootFull.TrimEnd([char[]]@('\', '/')) + [string][System.IO.Path]::DirectorySeparatorChar
    if ($keystoreFull.StartsWith($rootPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
        $keystoreRecord = $keystoreFull.Substring($rootPrefix.Length) -replace '\\', '/'
    }
    Write-PropertiesFile $CredentialsFile @(
        "# Generated by scripts/build-android-release.ps1; do not commit.",
        ("keystoreFile=" + $keystoreRecord),
        ("keyAlias=" + $alias),
        ("password=" + $password),
        ("keyPassword=" + $keyPassword)
    )

    $storeFileValue = $keystoreFull -replace '\\', '/'
    if ($keystoreFull.Equals([System.IO.Path]::GetFullPath($DefaultKeystore), [System.StringComparison]::OrdinalIgnoreCase)) {
        $storeFileValue = "../../android-keystore/super-todo-release.jks"
    }
    Write-PropertiesFile $GradleKeystoreProperties @(
        "# Generated by scripts/build-android-release.ps1; do not commit.",
        ("storeFile=" + $storeFileValue),
        ("keyAlias=" + $alias),
        ("password=" + $password),
        ("keyPassword=" + $keyPassword)
    )
    Write-Host ("Using signing keystore: " + $keystorePath)
}

function Patch-GradleSigning {
    $gradleFile = Join-Path $AndroidDir "app\build.gradle.kts"
    if (-not (Test-Path -LiteralPath $gradleFile -PathType Leaf)) {
        throw ("Missing Gradle script at " + $gradleFile)
    }
    $text = [System.IO.File]::ReadAllText($gradleFile, [System.Text.Encoding]::UTF8)
    $text = $text -replace "`r`n", "`n"
    $markerPattern = '(?ms)^[ \t]*' + [regex]::Escape($SignStart) + '.*?' + [regex]::Escape($SignEnd) + '[ \t]*\n?'
    $text = [regex]::Replace($text, $markerPattern, '')

    if ($text -notmatch '(?m)^android \{$') { throw "Unexpected build.gradle.kts: android block not found" }
    if ($text -notmatch '(?m)^    buildTypes \{$') { throw "Unexpected build.gradle.kts: buildTypes block not found" }
    if ([regex]::Matches($text, '(?m)^\s*getByName\("release"\) \{').Count -ne 1) {
        throw "Unexpected build.gradle.kts: release buildType not found uniquely"
    }

    $topBlock = @(
        $SignStart,
        'val superTodoKeystorePropertiesFile = rootProject.file("keystore.properties")',
        'val superTodoKeystoreProperties = Properties().apply {',
        '    if (superTodoKeystorePropertiesFile.exists()) {',
        '        superTodoKeystorePropertiesFile.inputStream().use { load(it) }',
        '    }',
        '}',
        'val hasSuperTodoReleaseKeystore = superTodoKeystorePropertiesFile.exists()',
        $SignEnd
    ) -join "`n"

    $signingBlock = @(
        ("    " + $SignStart),
        '    signingConfigs {',
        '        if (hasSuperTodoReleaseKeystore) {',
        '            create("release") {',
        '                keyAlias = superTodoKeystoreProperties.getProperty("keyAlias")',
        '                keyPassword = superTodoKeystoreProperties.getProperty("keyPassword")',
        '                    ?: superTodoKeystoreProperties.getProperty("password")',
        '                storeFile = rootProject.file(superTodoKeystoreProperties.getProperty("storeFile"))',
        '                storePassword = superTodoKeystoreProperties.getProperty("password")',
        '                // Keep v1+v2+v3 signatures: some OEM installers and older',
        '                // Android versions reject v2-only APKs with a missing packageInfo error.',
        '                enableV1Signing = true',
        '                enableV2Signing = true',
        '                enableV3Signing = true',
        '            }',
        '        }',
        '    }',
        ("    " + $SignEnd)
    ) -join "`n"

    $releaseBlock = @(
        ("            " + $SignStart),
        '            if (hasSuperTodoReleaseKeystore) {',
        '                signingConfig = signingConfigs.getByName("release")',
        '            }',
        ("            " + $SignEnd)
    ) -join "`n"

    $androidRegex = New-Object -TypeName System.Text.RegularExpressions.Regex -ArgumentList '(?m)^android \{$'
    $text = $androidRegex.Replace($text, ($topBlock + "`nandroid {"), 1)
    $buildTypesRegex = New-Object -TypeName System.Text.RegularExpressions.Regex -ArgumentList '(?m)^    buildTypes \{$'
    $text = $buildTypesRegex.Replace($text, ($signingBlock + "`n    buildTypes {"), 1)
    $releaseRegex = New-Object -TypeName System.Text.RegularExpressions.Regex -ArgumentList '(?m)^(\s*getByName\("release"\) \{)\n'
    $text = $releaseRegex.Replace($text, ('$1' + "`n" + $releaseBlock + "`n"), 1)
    [System.IO.File]::WriteAllText($gradleFile, $text, ([System.Text.UTF8Encoding]::new($false)))
}

function Build-Apk {
    # Keep Dioxus helper executables in the workspace on Windows.
    if (-not $env:DX_HOME) {
        $env:DX_HOME = Join-Path $Root "frontend\target\dx-tools"
    }
    Write-Host ("Dioxus tool cache: " + $env:DX_HOME)

    $buildArguments = @("tauri", "android", "build", "--apk")
    if ($Aab) { $buildArguments += "--aab" }
    if ($SplitPerAbi) { $buildArguments += "--split-per-abi" }
    if ($script:TargetList.Count -lt $AllTargets.Count) {
        $buildArguments += "--target"
        $buildArguments += $script:TargetList
    }
    if ($VerboseOutput) { $buildArguments += "-v" }
    Invoke-External $Cargo $buildArguments
}

function Find-ApkSigner([string]$Sdk) {
    if (-not $Sdk) { return $null }
    $buildTools = Join-Path $Sdk "build-tools"
    if (-not (Test-Path -LiteralPath $buildTools -PathType Container)) { return $null }
    $dirs = @(Get-ChildItem -LiteralPath $buildTools -Directory -ErrorAction SilentlyContinue | Sort-Object { Get-VersionSortKey $_.Name } -Descending)
    foreach ($dir in $dirs) {
        foreach ($name in @("apksigner.bat", "apksigner")) {
            $candidate = Join-Path $dir.FullName $name
            if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
        }
    }
    return $null
}

function Report-Apks([string]$Sdk) {
    $apkRoot = Join-Path $AndroidDir "app\build\outputs\apk"
    if (-not (Test-Path -LiteralPath $apkRoot -PathType Container)) {
        Write-Host ("Build finished, but no APK output directory was found at " + $apkRoot)
        return
    }
    $apks = @(Get-ChildItem -LiteralPath $apkRoot -Recurse -File -Filter "*.apk" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '[\\/]release[\\/]' } |
        Sort-Object LastWriteTime -Descending)
    if ($apks.Count -eq 0) {
        $apks = @(Get-ChildItem -LiteralPath $apkRoot -Recurse -File -Filter "*.apk" -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending)
    }
    if ($apks.Count -eq 0) {
        Write-Host "Build finished, but no APK was produced."
        return
    }
    Write-Host ""
    Write-Host "Release APK output:"
    foreach ($apk in $apks) {
        Write-Host ("  " + $apk.FullName + " (" + [Math]::Round($apk.Length / 1MB, 1) + " MB)")
    }

    $apksigner = Find-ApkSigner $Sdk
    if (-not $apksigner) {
        Write-Host "apksigner was not found; skipping signature verification."
        return
    }
    try {
        Invoke-External $apksigner @("verify", "--print-certs", $apks[0].FullName)
    } catch {
        Write-Host ("Warning: apksigner verification failed: " + $_.Exception.Message)
    }
}

try {
    $script:TargetList = @(Parse-Targets)

    $Cargo = Find-Executable "cargo"
    if (-not $Cargo) {
        Fail "Rust/Cargo was not found. Install Rust from https://rustup.rs and reopen the terminal."
    }

    $cargoBin = Join-Path $HOME ".cargo\bin"
    if ((Test-Path -LiteralPath $cargoBin -PathType Container) -and ($env:PATH -notlike ("*" + $cargoBin + "*"))) {
        $env:PATH = $cargoBin + [System.IO.Path]::PathSeparator + $env:PATH
    }

    try {
        Invoke-External $Cargo @("tauri", "--version") -Capture | Out-Null
    } catch {
        Fail ("Tauri CLI was not found. Install it with:`n  cargo install tauri-cli --version '^2' --locked")
    }

    $sdk = Get-AndroidSdk
    if (-not $sdk) {
        Fail "Android SDK was not found. Set ANDROID_HOME (or ANDROID_SDK_ROOT) to your Android SDK directory."
    }
    $ndk = Get-AndroidNdk $sdk
    $javaHome = Get-JavaHomePath

    Write-Host ("Android SDK: " + $sdk)
    if ($ndk) {
        Write-Host ("Android NDK: " + $ndk)
    } else {
        Write-Host "Warning: Android NDK was not found under the SDK; Tauri may fail to compile Rust targets."
    }
    if ($javaHome) {
        Write-Host ("Java home: " + $javaHome)
    }

    $env:ANDROID_HOME = $sdk
    $env:ANDROID_SDK_ROOT = $sdk
    if ($ndk) {
        $env:NDK_HOME = $ndk
        $env:ANDROID_NDK_HOME = $ndk
    }
    if ($javaHome) {
        $env:JAVA_HOME = $javaHome
        $env:PATH = (Join-Path $javaHome "bin") + [System.IO.Path]::PathSeparator + $env:PATH
    }

    Ensure-AndroidProject
    Ensure-RustTargets
    Sync-AndroidIcons
    Ensure-Keystore
    Patch-GradleSigning
    Build-Apk
    Report-Apks $sdk
    exit 0
} catch {
    Fail $_.Exception.Message
}

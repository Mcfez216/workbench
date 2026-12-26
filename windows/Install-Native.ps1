# MHDE (McFez's HomeBrew Development Environment) on Windows, WITHOUT WSL: the Windows version.
#
# Run it by double-clicking "Install on Windows (no WSL).cmd" in the app's
# folder, or from PowerShell:
#
#   powershell -ExecutionPolicy Bypass -File windows\Install-Native.ps1 [options]
#
#   -Proxy <url>        the company proxy, e.g. http://proxy.example.com:8080
#                       (normally found by itself, from Windows' own settings)
#   -NoProxy            don't use a proxy even if Windows has one set
#   -Downloads <folder> where the downloads are kept; put files there by hand
#                       if the network blocks a download, and run this again
#   -NoDesktop          no desktop shortcut
#   -NoRust             skip Rust (rustup, rustc, cargo, rust-analyzer);
#                       only with the ready-made download
#   -NoPath             don't add the tools to your user PATH (they're still
#                       on MHDE's own PATH; other programs won't find them)
#   -Update             what Help -> Check for updates runs: waits for MHDE to
#                       close, keeps your choices from last time, asks nothing
#                       and starts MHDE again
#   -Uninstall          removes the app, its tools, the shortcuts and the PATH
#                       entries it added
#                       (your settings, notes and code stay)
#
# No administrator rights, nothing outside your own user folders. Everything
# goes in %LOCALAPPDATA%\CppPathWorkbenchNative:
#   tools\node        Node.js, to make the app's page (not needed, and not
#                     installed, with the ready-made download)
#   tools\llvm-mingw  clang and clang++ with AddressSanitizer and UBSan, lldb
#   tools\w64devkit   gcc, gdb (debugging, the memory view), make, and a small
#                     Unix shell with ls, grep, cat... so the guides' commands work
#   tools\cmake, tools\ninja, tools\mingit   CMake, Ninja and Git
#   tools\rustup, tools\cargo   Rust through rustup (rustc, cargo, clippy,
#                     rustfmt, rust-analyzer), the GNU toolchain, which
#                     brings its own linker
#   app               the app itself. Its window is built here with Rust and
#                     drawn by WebView2 (Edge's engine, part of Windows)
# In the ready-made download (MHDE-Windows.zip) the app comes built, as
# app.zip next to the windows folder: nothing is compiled, and there's no Node.js.
# Each download is a pinned version, checked against the SHA-256 its project
# publishes (Node.js's SHASUMS256.txt, GitHub's release digests).
#
# Different from the WSL version: no Valgrind (the sanitizers find the same
# bugs), no LeakSanitizer, and the binary inspector in the security lab
# reads Linux programs only.

[CmdletBinding()]
param(
    [string]$Proxy = '',
    [switch]$NoProxy,
    [string]$Downloads = '',
    [switch]$NoDesktop,
    [switch]$NoRust,
    [switch]$NoPath,
    [switch]$Update,
    [switch]$Uninstall
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'      # Invoke-WebRequest is many times faster without its progress bar
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
# A proxy that wants your Windows sign-in gets it, as your browser's does
[Net.WebRequest]::DefaultWebProxy.Credentials = [Net.CredentialCache]::DefaultNetworkCredentials

$AppName = 'McFez''s HomeBrew Development Environment (MHDE)'
$OldAppName = 'C++ Path Workbench'                  # the name before; its shortcuts are removed
$Root = Join-Path $env:LOCALAPPDATA 'CppPathWorkbenchNative'
$Tools = Join-Path $Root 'tools'
$App = Join-Path $Root 'app'
$Cache = if ($Downloads) { $Downloads } else { Join-Path $Root 'downloads' }
$CertFile = Join-Path $Root 'windows-roots.pem'
$StartMenu = Join-Path ([Environment]::GetFolderPath('Programs')) "$AppName (Windows)"
$DesktopLink = Join-Path ([Environment]::GetFolderPath('Desktop')) "$AppName (Windows).lnk"
$OldLinks = @((Join-Path ([Environment]::GetFolderPath('Programs')) "$OldAppName (Windows)"), (Join-Path ([Environment]::GetFolderPath('Desktop')) "$OldAppName (Windows).lnk"))
$Source = Split-Path -Parent $PSScriptRoot
$ReadyMade = Join-Path $Source 'app.zip'            # only in the ready-made download
$Built = Test-Path -LiteralPath $ReadyMade

function Say([string]$text) { Write-Host ''; Write-Host "==> $text" -ForegroundColor Green }
function Warn([string]$text) { Write-Host "!!! $text" -ForegroundColor Yellow }
function Fail([string]$text) { Write-Host ''; Write-Host "XXX $text" -ForegroundColor Red
    if ($Update) { Write-Host ''; Read-Host 'MHDE wasn''t updated; the one you had is still in the Start menu. Press Enter to close this' | Out-Null }
    exit 1
}
function Ask([string]$question) {
    $a = Read-Host "$question [Y/n]"
    return ($a -eq '' -or $a -match '^(y|yes)$')
}

# The pinned versions. To update one: change its version here (the checksum
# is looked up, not written down).
$Pins = @(
    @{ Name = 'node'; File = 'node-v26.13.1-win-x64.zip'; Top = 'node-v26.13.1-win-x64'
       Url = 'https://nodejs.org/dist/v26.13.1/node-v26.13.1-win-x64.zip'; Sums = 'https://nodejs.org/dist/v26.13.1/SHASUMS256.txt' },
    @{ Name = 'llvm-mingw'; File = 'llvm-mingw-20261117-ucrt-x86_64.zip'; Top = 'llvm-mingw-20261117-ucrt-x86_64'
       Url = 'https://github.com/mstorsjo/llvm-mingw/releases/download/20261117/llvm-mingw-20261117-ucrt-x86_64.zip'; Repo = 'mstorsjo/llvm-mingw'; Tag = '20261117' },
    @{ Name = 'w64devkit'; File = 'w64devkit-x64-2.9.1.7z.exe'; Top = 'w64devkit'; Sfx = $true
       Url = 'https://github.com/skeeto/w64devkit/releases/download/v2.9.1/w64devkit-x64-2.9.1.7z.exe'; Repo = 'skeeto/w64devkit'; Tag = 'v2.9.1' },
    @{ Name = 'cmake'; File = 'cmake-4.5.1-windows-x86_64.zip'; Top = 'cmake-4.5.1-windows-x86_64'
       Url = 'https://github.com/Kitware/CMake/releases/download/v4.5.1/cmake-4.5.1-windows-x86_64.zip'; Repo = 'Kitware/CMake'; Tag = 'v4.5.1' },
    @{ Name = 'ninja'; File = 'ninja-win.zip'; Saved = 'ninja-1.13.2-win.zip'; Top = ''
       Url = 'https://github.com/ninja-build/ninja/releases/download/v1.13.2/ninja-win.zip'; Repo = 'ninja-build/ninja'; Tag = 'v1.13.2' },
    @{ Name = 'mingit'; File = 'MinGit-2.56.1-64-bit.zip'; Top = ''
       Url = 'https://github.com/git-for-windows/git/releases/download/v2.56.1.windows.1/MinGit-2.56.1-64-bit.zip'; Repo = 'git-for-windows/git'; Tag = 'v2.56.1.windows.1' }
)
if ($Built) { $Pins = @($Pins | Where-Object { $_.Name -ne 'node' }) }

# ------------------------------------------------------------------ your PATH
# So clang++, gcc, gdb, cmake, git, cargo... work in any Command Prompt,
# PowerShell or editor, not only in MHDE: the tool folders go at the END of
# your user PATH (HKCU\Environment, no administrator rights). Windows puts
# the system PATH before the user one, so Windows' own find.exe and sort.exe
# still win over the Unix ones in w64devkit, and anything you already had
# (your own Node.js, Git or Python) still comes first.
$PathDirs = @('llvm-mingw\bin', 'llvm-mingw\x86_64-w64-mingw32\bin', 'w64devkit\bin', 'cmake\bin', 'ninja', 'mingit\cmd', 'node', 'cargo\bin', 'mybin')
function UserPath {
    $k = Get-Item -Path 'HKCU:\Environment'
    # unexpanded, so entries like %USERPROFILE%\bin stay as they were
    return [string]$k.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
}
function SetUserPath([string]$value) {
    $k = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    $k.SetValue('Path', $value, [Microsoft.Win32.RegistryValueKind]::ExpandString)
    $k.Close()
}
function IsOurs([string]$entry) {
    $e = [Environment]::ExpandEnvironmentVariables($entry).TrimEnd('\')
    return $e.StartsWith($Tools.TrimEnd('\'), [StringComparison]::OrdinalIgnoreCase)
}
# Setting a user variable through .NET tells open programs (Explorer, new
# terminals) that the environment changed; the registry write alone doesn't.
function AnnounceEnvironment([string]$name, $value) {
    [Environment]::SetEnvironmentVariable($name, $value, 'User')
}
function AddToUserPath {
    # mybin: the programs you build and install from MHDE (Build a real thing)
    New-Item -ItemType Directory -Force -Path (Join-Path $Tools 'mybin') | Out-Null
    $old = @((UserPath) -split ';' | Where-Object { $_ -ne '' })
    $keep = @($old | Where-Object { -not (IsOurs $_) })   # ours from an older install go
    $ours = @($PathDirs | ForEach-Object { Join-Path $Tools $_ } | Where-Object { Test-Path $_ })
    SetUserPath (($keep + $ours) -join ';')
    foreach ($d in $ours) { Write-Host "on PATH   $d" }
    # rustup's programs find their toolchains through these, from any terminal
    foreach ($v in @(@('RUSTUP_HOME', (Join-Path $Tools 'rustup')), @('CARGO_HOME', (Join-Path $Tools 'cargo')))) {
        $now = [Environment]::GetEnvironmentVariable($v[0], 'User')
        if ((Test-Path $v[1]) -and (-not $now -or $now -eq $v[1])) { [Environment]::SetEnvironmentVariable($v[0], $v[1], 'User'); Write-Host "set       $($v[0])=$($v[1])" }
        elseif ($now -and $now -ne $v[1]) { Warn "$($v[0]) is already set to $now; left alone (MHDE uses its own)" }
    }
    AnnounceEnvironment 'MHDE_TOOLS' $Tools
}
function RemoveFromUserPath {
    $old = @((UserPath) -split ';' | Where-Object { $_ -ne '' })
    $keep = @($old | Where-Object { -not (IsOurs $_) })
    if ($keep.Count -ne $old.Count) { SetUserPath ($keep -join ';'); Write-Host "removed   $($old.Count - $keep.Count) folder(s) from your PATH" }
    foreach ($n in @('RUSTUP_HOME', 'CARGO_HOME')) {
        $now = [Environment]::GetEnvironmentVariable($n, 'User')
        if ($now -and (IsOurs $now)) { [Environment]::SetEnvironmentVariable($n, $null, 'User') }
    }
    AnnounceEnvironment 'MHDE_TOOLS' $null
}

# ------------------------------------------------------------------ uninstall
if ($Uninstall) {
    Say "Removing $AppName (Windows version)"
    RemoveFromUserPath
    foreach ($p in (@($StartMenu, $DesktopLink, $Root) + $OldLinks)) {
        if (Test-Path -LiteralPath $p) { Remove-Item -Recurse -Force -LiteralPath $p; Write-Host "removed $p" }
    }
    Write-Host ''
    Write-Host 'Your settings, notes and code are still where they were:'
    Write-Host "  $env:USERPROFILE\.config\cpp-path-workbench   $env:USERPROFILE\.local\share\cpp-path-workbench   $env:USERPROFILE\cpp-path"
    exit 0
}

Write-Host "$AppName for Windows (no WSL)" -ForegroundColor Cyan
Write-Host "Everything goes in $Root; no administrator rights needed."
if ([Environment]::Is64BitOperatingSystem -eq $false -or $env:PROCESSOR_ARCHITECTURE -eq 'ARM64') {
    Warn 'This needs 64-bit Windows on an Intel or AMD processor (x64). On ARM, use the WSL version.'
}

# ------------------------------------------------------------------ an update
if ($Update) {
    # what happened, if it goes wrong and the window is gone
    try { Start-Transcript -Force -Path (Join-Path $Root 'update.log') | Out-Null } catch { }
    if (-not (Test-Path -LiteralPath $DesktopLink)) { $NoDesktop = $true }
    if (-not (Test-Path (Join-Path $Tools 'cargo\bin\rustup.exe'))) { $NoRust = $true }
    if (-not @((UserPath) -split ';' | Where-Object { $_ -ne '' -and (IsOurs $_) })) { $NoPath = $true }
    Say 'Waiting for MHDE to close'
    $until = (Get-Date).AddMinutes(2)
    while (@(Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -ne $PID -and "$($_.ExecutablePath) $($_.CommandLine)" -like "*$App\*" }) -and (Get-Date) -lt $until) { Start-Sleep -Milliseconds 500 }
}

# ------------------------------------------------------------------ the network
# The proxy Windows uses (Settings -> Network -> Proxy, a PAC script, or
# WinHTTP's). PowerShell's own downloads use it by themselves; Node.js and
# npm are told about it.
function FindProxy {
    if ($NoProxy) { return '' }
    if ($Proxy) { return $Proxy }
    foreach ($v in @($env:HTTPS_PROXY, $env:https_proxy, $env:HTTP_PROXY, $env:http_proxy)) { if ($v) { return $v } }
    try {
        $target = [Uri]'https://registry.npmjs.org/'
        $p = [System.Net.WebRequest]::GetSystemWebProxy().GetProxy($target)
        if ($p -and $p.Host -ne $target.Host) { return "http://$($p.Host):$($p.Port)" }
    } catch { }
    try {
        $w = (& netsh.exe winhttp show proxy 2>$null) -join "`n"
        if ($w -match 'Proxy Server\(s\)\s*:\s*(\S+)') {
            $s = $Matches[1]
            if ($s -match 'https=([^;]+)') { $s = $Matches[1] } elseif ($s -match '=') { $s = (($s -split ';')[0] -replace '^[a-z]+=', '') }
            return "http://$s"
        }
    } catch { }
    return ''
}
function ProxyBypass {
    try {
        $o = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings' -ErrorAction Stop).ProxyOverride
        if (-not $o) { return '' }
        return ((($o -split ';') | Where-Object { $_ -and $_ -ne '<local>' } | ForEach-Object { $_ -replace '^\*', '' }) -join ',')
    } catch { return '' }
}
# The certificates Windows trusts, for Node.js: a proxy that inspects HTTPS
# re-signs sites with the company's root certificate, which Windows has and
# Node.js doesn't.
function ExportWindowsCerts([string]$file) {
    $now = Get-Date
    $seen = @{}
    $sb = New-Object System.Text.StringBuilder
    foreach ($store in @('Cert:\LocalMachine\Root', 'Cert:\CurrentUser\Root')) {
        foreach ($c in @(Get-ChildItem $store -ErrorAction SilentlyContinue)) {
            if ($c.NotAfter -lt $now -or $seen.ContainsKey($c.Thumbprint)) { continue }
            $seen[$c.Thumbprint] = 1
            [void]$sb.Append("-----BEGIN CERTIFICATE-----`n")
            [void]$sb.Append([Convert]::ToBase64String($c.RawData, 'InsertLineBreaks').Replace("`r", ''))
            [void]$sb.Append("`n-----END CERTIFICATE-----`n")
        }
    }
    [IO.File]::WriteAllText($file, $sb.ToString(), (New-Object System.Text.UTF8Encoding($false)))
    return $seen.Count
}

Say 'The network'
New-Item -ItemType Directory -Force -Path $Root, $Tools, $Cache | Out-Null
$ProxyUrl = FindProxy
if ($ProxyUrl) { Write-Host "Company proxy: $($ProxyUrl -replace '//[^@/]*@', '//***@') (-Proxy <url> to choose another, -NoProxy for none)" }
else { Write-Host 'No proxy.' }
$n = ExportWindowsCerts $CertFile
Write-Host "$n certificates Windows trusts, for Node.js: $CertFile"

function Web([string]$url, [string]$outFile) {
    $a = @{ Uri = $url; UseBasicParsing = $true; Headers = @{ 'User-Agent' = 'cpp-path-workbench-installer' } }
    if ($Proxy -and -not $NoProxy) { $a.Proxy = $Proxy; $a.ProxyUseDefaultCredentials = $true }
    if ($outFile) { $a.OutFile = $outFile; Invoke-WebRequest @a | Out-Null; return $null }
    # a file it doesn't know as text comes as bytes
    $c = (Invoke-WebRequest @a).Content
    if ($c -is [byte[]]) { return [Text.Encoding]::ASCII.GetString($c) }
    return $c
}

# The SHA-256 the project publishes for a download, or '' if it can't be had
function ExpectedHash($pin) {
    try {
        if ($pin.Sums) {
            $sums = Web $pin.Sums
            foreach ($line in ($sums -split "`n")) {
                if ($line -match ('^([0-9a-f]{64})\s+' + [regex]::Escape($pin.File) + '\s*$')) { return $Matches[1] }
            }
        } elseif ($pin.Repo) {
            $rel = (Web "https://api.github.com/repos/$($pin.Repo)/releases/tags/$($pin.Tag)") | ConvertFrom-Json
            $asset = @($rel.assets | Where-Object { $_.name -eq $pin.File })[0]
            if ($asset -and $asset.digest -match '^sha256:([0-9a-f]{64})$') { return $Matches[1] }
        }
    } catch { Warn "Couldn't look up the checksum for $($pin.File): $($_.Exception.Message)" }
    return ''
}

# ------------------------------------------------------------------ the tools
Say 'The compilers and tools'
$tar = Join-Path $env:WINDIR 'System32\tar.exe'
foreach ($pin in $Pins) {
    $dest = Join-Path $Tools $pin.Name
    $stamp = Join-Path $dest '.cpw-version'
    if ((Test-Path $stamp) -and ((Get-Content $stamp -Raw).Trim() -eq $pin.File)) { Write-Host "ok        $($pin.Name) ($($pin.File))"; continue }
    $saved = if ($pin.Saved) { $pin.Saved } else { $pin.File }
    $file = Join-Path $Cache $saved
    $want = ExpectedHash $pin
    if ((Test-Path $file) -and $want -and ((Get-FileHash -Algorithm SHA256 $file).Hash.ToLower() -ne $want)) { Remove-Item -Force $file }
    if (-not (Test-Path $file)) {
        Write-Host "download  $($pin.File)"
        try { Web $pin.Url "$file.part"; Move-Item -Force "$file.part" $file }
        catch {
            Remove-Item -Force -ErrorAction SilentlyContinue "$file.part"
            Fail ("Couldn't download $($pin.File): $($_.Exception.Message)`n" +
                "If the network blocks it, download it in your browser from`n  $($pin.Url)`n" +
                "save it as $file, and run this again.")
        }
    }
    $got = (Get-FileHash -Algorithm SHA256 $file).Hash.ToLower()
    if ($want) {
        if ($got -ne $want) { Remove-Item -Force $file; Fail "$($pin.File) isn't the file its project published (SHA-256 $got, expected $want). It was deleted: run this again." }
        Write-Host "checked   $($pin.File) (SHA-256 matches)"
    } else {
        Warn "$($pin.File): no published checksum could be fetched to compare with (SHA-256 $got). Carrying on."
    }
    Write-Host "unpack    $($pin.Name)"
    $tmp = Join-Path $Tools ".unpack-$($pin.Name)"
    if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null
    if ($pin.Sfx) {
        # a self-extracting 7-Zip archive: -y (no questions) -o<folder>
        $p = Start-Process -FilePath $file -ArgumentList @('-y', ('-o"' + $tmp + '"')) -Wait -PassThru -WindowStyle Hidden
        if ($p.ExitCode -ne 0) { Fail "Unpacking $($pin.File) failed (exit $($p.ExitCode))." }
    } elseif (Test-Path $tar) {
        & $tar -xf $file -C $tmp
        if ($LASTEXITCODE -ne 0) { Fail "Unpacking $($pin.File) failed (tar exit $LASTEXITCODE)." }
    } else {
        Expand-Archive -Path $file -DestinationPath $tmp -Force
    }
    $inner = if ($pin.Top) { Join-Path $tmp $pin.Top } else { $tmp }
    if (-not (Test-Path $inner)) { Fail "$($pin.File) didn't contain $($pin.Top)." }
    if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
    Move-Item $inner $dest
    if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
    Set-Content -Encoding ASCII -Path $stamp -Value $pin.File
}
# Rust looks for two of its helpers on PATH before using the ones that come
# with it, and llvm-mingw has its own under the same names. Its gcc is really
# clang ("unable to find library -lgcc_eh"), and with its dlltool Rust programs
# that call Windows directly build but crash as they start (0xC0000005).
# llvm-mingw itself doesn't need them; llvm-dlltool.exe stays.
foreach ($f in @('llvm-mingw\bin\x86_64-w64-mingw32-gcc.exe', 'w64devkit\bin\x86_64-w64-mingw32-gcc.exe',
        'llvm-mingw\bin\x86_64-w64-mingw32-dlltool.exe', 'llvm-mingw\bin\dlltool.exe')) {
    Remove-Item -Force -ErrorAction SilentlyContinue (Join-Path $Tools $f)
}

# ------------------------------------------------------------------ Rust
# rustup-init.exe, checked against the .sha256 rust-lang.org publishes next
# to it, installs into tools\rustup and tools\cargo (not your profile, and
# PATH isn't changed: the app puts tools\cargo\bin on its own PATH). Rust is
# optional with the ready-made download: without it, C and C++ work all the same.
# From the source code it's needed, to compile MHDE.
$env:RUSTUP_HOME = Join-Path $Tools 'rustup'
$env:CARGO_HOME = Join-Path $Tools 'cargo'
$rustupExe = Join-Path $env:CARGO_HOME 'bin\rustup.exe'
if ($NoRust) {
    Write-Host '(Rust skipped: -NoRust)'
} elseif ($Update) {
    Write-Host '(Rust left as it is: "rustup update" in a terminal updates it)'
} elseif (Test-Path $rustupExe) {
    Say 'Rust (already here: updating)'
    & $rustupExe update stable
    & $rustupExe component add rust-analyzer clippy rustfmt
    if ($LASTEXITCODE -ne 0) { Warn 'rustup update had a problem (see above); the Rust that was there is still there.' }
} else {
    Say 'Rust (rustup: rustc, cargo, clippy, rustfmt, rust-analyzer)'
    $rustupFrom = 'https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-gnu/rustup-init.exe'
    $rFile = Join-Path $Cache 'rustup-init.exe'
    try {
        $want = ''
        try {
            $sum = Web "$rustupFrom.sha256"
            $want = ([string]$sum).Trim().Split(' ')[0].ToLower()
        } catch { $want = '' }
        if (-not (Test-Path $rFile)) {
            Write-Host 'download  rustup-init.exe'
            Web $rustupFrom "$rFile.part"; Move-Item -Force "$rFile.part" $rFile
        }
        $got = (Get-FileHash -Algorithm SHA256 $rFile).Hash.ToLower()
        if ($want -match '^[0-9a-f]{64}$') {
            if ($got -ne $want) { Remove-Item -Force $rFile; throw "rustup-init.exe isn't the file rust-lang.org published (SHA-256 $got, expected $want); it was deleted" }
            Write-Host 'checked   rustup-init.exe (SHA-256 matches)'
        } else {
            Warn "rustup-init.exe: no published checksum could be fetched to compare with (SHA-256 $got). Carrying on."
        }
        # rustup downloads the toolchain itself; it uses the same proxy
        if ($Proxy -and -not $NoProxy) { $env:HTTPS_PROXY = $Proxy; $env:HTTP_PROXY = $Proxy }
        & $rFile -y --no-modify-path --profile default --default-host x86_64-pc-windows-gnu --default-toolchain stable --component rust-analyzer
        if ($LASTEXITCODE -ne 0) { throw "rustup-init exited with $LASTEXITCODE" }
    } catch {
        Remove-Item -Force -ErrorAction SilentlyContinue "$rFile.part"
        Warn ("Rust didn't install: $($_.Exception.Message)`n" +
            "    The C and C++ parts work without it. To try again: run this again.`n" +
            "    If the network blocks it, download $rustupFrom`n    in your browser, save it as $rFile, and run this again.")
    }
}

# The tools first on PATH for the rest of this script (the app does the same for itself)
$dirs = @('llvm-mingw\bin', 'llvm-mingw\x86_64-w64-mingw32\bin', 'w64devkit\bin', 'cmake\bin', 'ninja', 'mingit\cmd', 'node', 'cargo\bin') |
    ForEach-Object { Join-Path $Tools $_ } | Where-Object { Test-Path $_ }
$env:Path = (($dirs + @($env:Path)) -join ';')
foreach ($t in @(if (-not $Built) { 'node' }) + @('clang++', 'gdb', 'cmake', 'ninja', 'git', 'sh') + $(if ($NoRust) { @() } else { @('rustc', 'cargo') })) {
    $c = Get-Command $t -ErrorAction SilentlyContinue
    if ($c) { Write-Host ("found     {0,-8} {1}" -f $t, $c.Source) } else { Warn "$t is missing" }
}
foreach ($t in @('clangd', 'clang-tidy', 'clang-format')) {
    if (-not (Get-Command $t -ErrorAction SilentlyContinue)) { Write-Host "($t isn't in this llvm-mingw: the editor works without it, with less help as you type)" }
}

if ($NoPath) {
    Write-Host '(your PATH left alone: -NoPath. The tools are on MHDE''s own PATH only.)'
} else {
    Say 'Your PATH (so the tools work in any terminal, not only in MHDE)'
    try { AddToUserPath } catch { Warn "Couldn't change your PATH: $($_.Exception.Message). MHDE works anyway; only other programs won't find the tools." }
}

# ------------------------------------------------------------------ the app
Say "The app, into $App"
$RustWindow = Join-Path $App 'window\target\release\mhde.exe'
$HaveWindow = $false
if ($Built) {
# Unpacked next to the old one, then swapped with it: if something goes wrong,
# the MHDE you had is still there.
$fresh = Join-Path $Root 'app.new'
$old = Join-Path $Root 'app.old'
foreach ($p in @($fresh, $old)) { if (Test-Path -LiteralPath $p) { Remove-Item -Recurse -Force -LiteralPath $p } }
New-Item -ItemType Directory -Force -Path $fresh | Out-Null
Write-Host 'unpack    the app, ready-made'
try {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::ExtractToDirectory($ReadyMade, $fresh)
} catch { Fail "Unpacking the app failed: $($_.Exception.Message)`n    Download MHDE-Windows.zip again, and check there's 2 GB free." }
foreach ($f in @('package.json', 'web\dist\app.js', 'web\dist\page\page_bg.wasm', 'window\target\release\mhde.exe', 'window\target\release\WebView2Loader.dll', 'backend\target\release\mhde-backend.exe', 'node_modules\ws\package.json')) {
    if (-not (Test-Path (Join-Path $fresh $f))) { Fail "$f is missing from the download. An antivirus may have taken it; otherwise download MHDE-Windows.zip again." }
}
if (Test-Path -LiteralPath $App) {
    try { [IO.Directory]::Move($App, $old) }
    catch { Fail "The MHDE that's there now is in use. Close it (and any terminal in $App), then run this again.`n    ($($_.Exception.Message))" }
}
try { [IO.Directory]::Move($fresh, $App) }
catch {
    $why = $_.Exception.Message
    if (Test-Path -LiteralPath $old) { [IO.Directory]::Move($old, $App) }
    Fail "Couldn't put the app in place: $why"
}
if (Test-Path -LiteralPath $old) { Remove-Item -Recurse -Force -ErrorAction SilentlyContinue -LiteralPath $old }
$HaveWindow = $true
Write-Host "Copied to $App"
} else {
if (-not (Test-Path (Join-Path $Source 'package.json'))) { Fail "Can't find the app next to this script ($Source)." }
New-Item -ItemType Directory -Force -Path $App | Out-Null
# /MIR: the same files as the download; node_modules and the built page are
# kept (they're made here), and so are your settings, which live elsewhere
& robocopy.exe $Source $App /MIR /XD node_modules .git dist (Join-Path $Source 'backend\target') (Join-Path $Source 'window\target') (Join-Path $Source 'page\target') (Join-Path $Source 'make\target') (Join-Path $App 'backend\target') (Join-Path $App 'window\target') (Join-Path $App 'page\target') (Join-Path $App 'make\target') /XF '*.log' /NFL /NDL /NJH /NJS /NP | Out-Null
if ($LASTEXITCODE -ge 8) { Fail "Copying the app failed (robocopy exit $LASTEXITCODE)." }
Write-Host "Copied to $App"

Say "The app's packages"
$env:NODE_EXTRA_CA_CERTS = $CertFile
if ($ProxyUrl) {
    $env:HTTPS_PROXY = $ProxyUrl; $env:HTTP_PROXY = $ProxyUrl
    $bypass = ProxyBypass
    if ($bypass) { $env:NO_PROXY = $bypass }
}
Push-Location $App
try {
    $npm = Join-Path $Tools 'node\npm.cmd'
    & $npm install --no-audit --no-fund
    if ($LASTEXITCODE -ne 0) {
        Write-Host ''
        Write-Host 'npm install failed. If the messages above mention 407 or "proxy authentication", the proxy wants a login'
        Write-Host 'that Node.js can''t give it: run px (github.com/genotrance/px), which signs in with your Windows account,'
        Write-Host 'then run this again with -Proxy http://localhost:3128.'
        Fail "npm install failed (exit $LASTEXITCODE)."
    }
    # MHDE itself, compiled here. If only its window doesn't work out, the app
    # still starts, in an Edge window.
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { Fail 'MHDE is made with Rust, and Rust isn''t here. Run this again without -NoRust; or use the ready-made download (README).' }
    Say 'Compiling the app, in Rust (a few minutes the first time)'
    & (Join-Path $Tools 'node\node.exe') scripts\build-web.js
    if ($LASTEXITCODE -ne 0) { Fail 'Building the app''s page failed (see above).' }
    & (Join-Path $Tools 'node\node.exe') scripts\rust.js build
    if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne 3) { Fail 'MHDE didn''t compile (see above). If it''s open, close it and run this again; or use the ready-made download (README).' }
    else {
        $HaveWindow = ($LASTEXITCODE -eq 0) -and (Test-Path $RustWindow)
        if (-not $HaveWindow) { Warn 'The Rust window didn''t build (see above), so the shortcut opens MHDE in an Edge window. If MHDE is open, close it and run this again; or use the ready-made download (README).' }
    }
} finally { Pop-Location }
}

# ------------------------------------------------------------------ the shortcuts
Say 'Start menu and desktop'
Copy-Item -Force (Join-Path $PSScriptRoot 'icon.ico') $Root
Copy-Item -Force $PSCommandPath (Join-Path $Root 'Install-Native.ps1')
$shell = New-Object -ComObject WScript.Shell
# The shortcuts start the app's own program directly: no script
# in between, since many work laptops block Windows Script Host (.vbs) by
# group policy. The app finds its tools and certificates by itself.
# "MHDE in an Edge window" runs the backend minimised: the same app in a browser
# window without tabs, for when MHDE's own isn't there or has a problem.
$Backend = Join-Path $App 'backend\target\release\mhde-backend.exe'
$oldVbs = Join-Path $Root 'Launch-Native.vbs'
if (Test-Path $oldVbs) { Remove-Item -Force $oldVbs }
function MakeLink([string]$path, [string]$target, [string]$arguments, [string]$description, [string]$dir = $App, [int]$style = 1) {
    $l = $shell.CreateShortcut($path)
    $l.TargetPath = $target
    $l.Arguments = $arguments
    $l.WorkingDirectory = $dir
    $l.IconLocation = "$(Join-Path $Root 'icon.ico'),0"
    $l.Description = $description
    $l.WindowStyle = $style      # 1 normal, 7 minimised
    $l.Save()
}
# the shortcuts from before the app was renamed
foreach ($p in $OldLinks) { if (Test-Path -LiteralPath $p) { Remove-Item -Recurse -Force -LiteralPath $p } }
New-Item -ItemType Directory -Force -Path $StartMenu | Out-Null
function MakeAppLink([string]$path) {
    $about = 'C, C++ and Rust: editor, build, run, debug, tests, sandbox, guides'
    if ($HaveWindow) { MakeLink $path $RustWindow '' $about } else { MakeLink $path $Backend '--window' $about $App 7 }
}
MakeAppLink (Join-Path $StartMenu "$AppName.lnk")
$gone = Join-Path $StartMenu 'MHDE with the old window (Electron).lnk'
if (Test-Path -LiteralPath $gone) { Remove-Item -Force -LiteralPath $gone }
MakeLink (Join-Path $StartMenu 'MHDE in an Edge window.lnk') $Backend '--window' 'The same app in a browser window without tabs, if its own window has a problem' $App 7
MakeLink (Join-Path $StartMenu "Uninstall $AppName.lnk") (Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe') "-NoProfile -ExecutionPolicy Bypass -File `"$(Join-Path $Root 'Install-Native.ps1')`" -Uninstall" 'Removes the Windows version (your notes and code stay)' $Root
Write-Host "Start menu: $StartMenu"
if (-not $NoDesktop) {
    MakeAppLink $DesktopLink
    Write-Host "Desktop:    $DesktopLink"
}

Write-Host ''
Write-Host "Done. Start $AppName (Windows) from the Start menu or your desktop." -ForegroundColor Cyan
Write-Host 'Your notes vault can stay in Documents or OneDrive: add it in Guides -> Add a vault.'
if (-not $NoPath) { Write-Host 'clang++, gcc, gdb, cmake, git and cargo now work in any NEW terminal window (ones already open keep the old PATH).' }
if ($Built) { Write-Host "To update later: download MHDE-Windows.zip again, extract it, and run 'Install on Windows (no WSL).cmd'; or Help -> Check for updates in MHDE." }
else { Write-Host "To update later: download the new version and run 'Install on Windows (no WSL).cmd' again." }
if ($HaveWindow) { Write-Host 'If its window has a problem, "MHDE in an Edge window" is in the Start menu too.' }
if ($Update -and $Built) { Remove-Item -Force -ErrorAction SilentlyContinue -LiteralPath $ReadyMade }
if ($Update -or (Ask 'Start it now?')) {
    if ($HaveWindow) { Start-Process -FilePath $RustWindow -WorkingDirectory $App }
    else { Start-Process -FilePath $Backend -ArgumentList '--window' -WorkingDirectory $App -WindowStyle Minimized }
}

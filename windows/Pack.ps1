# Makes the ready-made download, MHDE-Windows.zip, from an installed MHDE:
#
#   pwsh -File windows\Pack.ps1 -Out <folder>      (PowerShell 7)
#
# .github\workflows\windows.yml runs it at GitHub, on the copy it has just
# installed and tested. The compilers aren't in it: the installer fetches them
# from their own projects. In the ZIP:
#   Install on Windows (no WSL).cmd   what you double-click
#   windows\                          the installer and the icon
#   app.zip                           the app, built, with its source. A ZIP in
#                                     the ZIP: Explorer takes many minutes over
#                                     this many files and trips on long paths
#requires -Version 7
param([Parameter(Mandatory = $true)][string]$Out)
$ErrorActionPreference = 'Stop'
# GitHub shows this beside the run
trap {
    Write-Host "::error title=Packing the download::$($_.Exception.Message -replace '\r?\n', '%0A') (Pack.ps1 line $($_.InvocationInfo.ScriptLineNumber))"
    exit 1
}

$Repo = Split-Path -Parent $PSScriptRoot
$Root = Join-Path $env:LOCALAPPDATA 'CppPathWorkbenchNative'
$App = Join-Path $Root 'app'
$Tools = Join-Path $Root 'tools'
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$stage = Join-Path $Out 'stage'
if (Test-Path $stage) { throw "$stage is there already" }
$copy = Join-Path $stage 'app'
$top = Join-Path $stage 'top'
New-Item -ItemType Directory -Force -Path $copy, (Join-Path $top 'windows') | Out-Null

& robocopy.exe $App $copy /E /XD (Join-Path $App 'backend\target') (Join-Path $App 'window\target') (Join-Path $App 'page\target') (Join-Path $App 'make\target') /NFL /NDL /NJH /NJS /NP | Out-Null
if ($LASTEXITCODE -ge 8) { throw "robocopy exit $LASTEXITCODE" }
foreach ($f in @('backend\target\release\mhde-backend.exe', 'window\target\release\mhde.exe', 'window\target\release\WebView2Loader.dll')) {
    $to = Join-Path $copy $f
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $to) | Out-Null
    Copy-Item (Join-Path $App $f) $to
}

# What this was made from, for Help -> Check for updates
$commit, $date = (& git.exe -C $Repo log -1 '--format=%H %ct') -split ' '
if ($commit -notmatch '^[0-9a-f]{40}$') { throw 'not a git checkout' }
[IO.File]::WriteAllText((Join-Path $copy 'build.json'), "{`"commit`":`"$commit`",`"date`":$date}`n")

# The licences of the Rust crates inside the programs
$env:RUSTUP_HOME = Join-Path $Tools 'rustup'
$env:CARGO_HOME = Join-Path $Tools 'cargo'
$env:Path = "$(Join-Path $Tools 'cargo\bin');$env:Path"
# (its messages kept for the error; cmd joins the two outputs, in order)
$node = Join-Path $Tools 'node\node.exe'
$said = & cmd.exe /c "`"`"$node`" `"$(Join-Path $Repo 'scripts\rust-licenses.js')`" `"$(Join-Path $copy 'THIRD-PARTY-RUST.txt')`" x86_64-pc-windows-gnu 2>&1`""
if ($LASTEXITCODE -ne 0) { throw "collecting the licences failed (exit $LASTEXITCODE): $($said | Select-Object -Last 15 | Out-String)" }
Write-Host $said

# .NET's ZIPs: Windows' tar crashes making this one (0xC0000005)
[IO.Compression.ZipFile]::CreateFromDirectory($copy, (Join-Path $top 'app.zip'))
Copy-Item (Join-Path $Repo 'Install on Windows (no WSL).cmd') $top
Copy-Item (Join-Path $Repo 'windows\Install-Native.ps1'), (Join-Path $Repo 'windows\icon.ico') (Join-Path $top 'windows')
$zip = Join-Path $Out 'MHDE-Windows.zip'
[IO.Compression.ZipFile]::CreateFromDirectory($top, $zip)
& cmd.exe /c rd /s /q $stage      # Remove-Item gives up on long paths
Write-Host "$zip ($([math]::Round((Get-Item $zip).Length / 1MB)) MB)"

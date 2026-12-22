# Finds, fetches and installs a newer ready-made MHDE. The app runs this for
# Help -> Check for updates (backend/src/update.rs):
#   -Check     prints latest.json, from the release's page on GitHub
#   -Get       downloads MHDE-Windows.zip, checks its SHA-256 and unpacks it
#   -Install   starts its installer in a window of its own. That one waits for
#              MHDE to close, swaps the app and starts it again
# Errors go to stderr, for the app to show.
param([switch]$Check, [switch]$Get, [switch]$Install)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
trap { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }

$From = 'https://github.com/mcfez216/workbench/releases/download/windows-build'
if ($env:MHDE_UPDATE_URL) { $From = $env:MHDE_UPDATE_URL.TrimEnd('/') }      # for the tests
$Root = Join-Path $env:LOCALAPPDATA 'CppPathWorkbenchNative'
$New = Join-Path $Root 'update'

[Console]::OutputEncoding = New-Object Text.UTF8Encoding($false)
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
[Net.WebRequest]::DefaultWebProxy.Credentials = [Net.CredentialCache]::DefaultNetworkCredentials
function Web([string]$name, [string]$to) {
    try { Invoke-WebRequest -UseBasicParsing -Uri "$From/$name" -OutFile $to -Headers @{ 'User-Agent' = 'mhde-updater' } }
    catch { throw "Couldn't download ${name}: $($_.Exception.Message)" }
}
function Latest {
    $f = [IO.Path]::GetTempFileName()
    try { Web 'latest.json' $f; return [IO.File]::ReadAllText($f) } finally { Remove-Item -Force $f }
}

if ($Check) { Latest }
if ($Get) {
    $latest = Latest | ConvertFrom-Json
    if ($latest.sha256 -notmatch '^[0-9a-f]{64}$') { throw 'latest.json has no SHA-256 in it' }
    if (Test-Path -LiteralPath $New) { Remove-Item -Recurse -Force -LiteralPath $New }
    New-Item -ItemType Directory -Force -Path $New | Out-Null
    $zip = Join-Path $New 'MHDE-Windows.zip'
    Web 'MHDE-Windows.zip' $zip
    if ((Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower() -ne $latest.sha256) {
        Remove-Item -Force $zip
        throw 'The download arrived damaged, or a newer version was published just now. Try again in a minute.'
    }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::ExtractToDirectory($zip, (Join-Path $New 'MHDE'))
    Remove-Item -Force $zip
}
if ($Install) {
    $script = Join-Path $New 'MHDE\windows\Install-Native.ps1'
    if (-not (Test-Path -LiteralPath $script)) { throw 'The update hasn''t been downloaded yet' }
    Start-Process powershell.exe -WorkingDirectory $Root -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$script`"", '-Update')
}

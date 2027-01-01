param(
  [string]$Electron,
  [string]$Previous,
  [switch]$CheckLibrary,
  [Parameter(Mandatory)][string]$Native,
  [Parameter(Mandatory)][string]$Binary,
  [switch]$CheckRestart,
  [string]$TestClient,
  [switch]$Island,
  [switch]$CheckRemoval
)

$ErrorActionPreference = 'Stop'
if ($Previous -and $Electron) { throw 'Use one original installer per clean runner' }
if ($CheckRemoval -and ($env:GITHUB_ACTIONS -ne 'true' -or $env:LUMA_RUNNER -ne 'github-hosted')) {
  throw 'Only exercise interactive removal on a disposable GitHub runner'
}
if ($TestClient -and (!$Previous -or !$CheckRestart -or !$CheckLibrary)) {
  throw 'In-app testing requires the previous Rust installer, restart and library checks'
}
$profilePath = Join-Path $env:APPDATA 'Luma'
$target = Join-Path (Get-Item -LiteralPath $env:TEMP).FullName "Luma Test $([guid]::NewGuid())"
$exe = Join-Path $target 'Luma.exe'
$uninstall = Join-Path $target 'Uninstall Luma.exe'
$asar = Join-Path $target 'resources\app.asar'
$installKey = 'HKCU:\Software\ac17f462-0e10-5c7e-9f2b-558f1cc0aa62'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\ac17f462-0e10-5c7e-9f2b-558f1cc0aa62'
if ((Test-Path $profilePath) -or (Test-Path $key) -or (Test-Path $installKey)) {
  throw 'Run this test in a clean Windows account'
}

function Run-Installer([string]$file, [string]$flags) {
  $p = Start-Process -FilePath $file -ArgumentList $flags -WindowStyle Hidden -PassThru
  if (!$p.WaitForExit(90000) -or $p.ExitCode) { throw "Setup failed for $file ($($p.ExitCode))" }
}

function Snapshot {
  $files = Get-ChildItem $profilePath -Recurse -File -Force | Sort-Object FullName | ForEach-Object {
    $_.FullName.Substring($profilePath.Length) + ' ' + (Get-FileHash -LiteralPath $_.FullName).Hash
  }
  $files -join [Environment]::NewLine
}

function Verify([string]$stage) {
  if ($CheckRemoval -and ![Removal]::HasKey()) { throw "Credential lost during $stage" }
  $current = Snapshot
  if ($current -cne $baseline -or (Get-FileHash $gameFile).Hash -ne $gameHash) {
    Compare-Object ($baseline -split "\r?\n") ($current -split "\r?\n") | Format-Table | Out-Host
    throw "Profile or external game changed during $stage"
  }
  if ((Get-Content $extra -Raw) -ne 'unrelated') { throw 'Unrelated file changed' }
  Write-Output "PASS $stage - all profile hashes and external files match"
  if ($env:GITHUB_STEP_SUMMARY) {
    "- PASS $stage — unchanged profile and external files" | Add-Content $env:GITHUB_STEP_SUMMARY
  }
}

function ConfirmNative {
  if ((Get-ItemPropertyValue $installKey InitialSetup -ErrorAction SilentlyContinue) -eq 1) {
    throw 'Upgrade incorrectly scheduled first-run setup'
  }
  $entry = Get-ItemProperty $key
  if ($entry.DisplayVersion -ne (Get-Item $Binary).VersionInfo.ProductVersion -or
      (Get-ItemProperty $installKey).InstallLocation -ne $target -or
      $entry.InstallLocation -ne $target -or $entry.UninstallString -ne ('"' + $uninstall + '"') -or
      !(Test-Path $uninstall) -or (Test-Path $asar) -or
      (Get-FileHash $exe).Hash -ne (Get-FileHash $Binary).Hash) {
    throw 'Native installation or registration mismatch'
  }
  $entries = @(Get-ChildItem (Split-Path $key) | Where-Object { $_.GetValue('UninstallString') -like "*$uninstall*" })
  if ($entries.Count -ne 1) { throw 'Duplicate registration' }
  foreach ($file in $legacyFiles) {
    if (Test-Path -LiteralPath $file) { throw "Legacy file remains $file" }
  }
}

function Remove-Luma {
  Run-Installer $uninstall '/S'
  $deadline = (Get-Date).AddSeconds(20)
  while ((Test-Path $exe) -or (Test-Path $uninstall) -or (Test-Path $key) -or (Test-Path $installKey)) {
    if ((Get-Date) -gt $deadline) { throw 'Uninstall did not finish' }
    Start-Sleep -Milliseconds 250
  }
}

$legacyFiles = @(
  $asar, "$target\uninstallerIcon.ico", "$target\resources\app-update.yml", "$target\resources\elevate.exe",
  "$target\locales\en-US.pak", "$target\locales\vi.pak", "$target\ffmpeg.dll",
  "$target\resources.pak", "$target\icudtl.dat", "$target\v8_context_snapshot.bin"
)
if ($Previous) {
  Run-Installer $Previous "/S /D=$target"
  $oldVersion = (Get-ItemProperty $key).DisplayVersion
  $nextVersion = (Get-Item $Binary).VersionInfo.ProductVersion
  if (!(Test-Path $exe) -or [semver]$oldVersion -ge [semver]$nextVersion -or
      $oldVersion -ne (Get-Item $Previous).VersionInfo.ProductVersion -or
      (Get-Item $exe).VersionInfo.ProductVersion -ne $oldVersion) {
    throw 'Expected a clean install of an earlier Rust release'
  }
  Write-Output "PASS clean Rust install $oldVersion"
} elseif ($Electron) {
  Run-Installer $Electron "/S /D=$target"
  if (!(Test-Path $asar) -or (Get-ItemProperty $key).DisplayVersion -ne '0.1.6') {
    throw 'Expected an Electron 0.1.6 installation'
  }
  $legacyFiles = @(Get-ChildItem -LiteralPath $target -Recurse -File |
    Where-Object { $_.FullName -notin @($exe, $uninstall) } | ForEach-Object FullName)
  Write-Output 'Installed Electron 0.1.6'
} else {
  # Reproduce the per-user registration and file layout without shipping the old runtime.
  New-Item -ItemType Directory -Path "$target\resources", "$target\locales" | Out-Null
  foreach ($file in $legacyFiles + @($exe, $uninstall)) {
    [IO.File]::WriteAllText($file, '0.1.6 fixture')
  }
  New-Item -Path $installKey -Force | Out-Null
  New-Item -Path $key -Force | Out-Null
  Set-ItemProperty $installKey InstallLocation $target
  Set-ItemProperty $key DisplayVersion '0.1.6'
  Set-ItemProperty $key UninstallString ('"' + $uninstall + '" /currentuser')
  Write-Output 'Created 0.1.6 migration fixture'
}
$extra = Join-Path $target 'user.txt'
[IO.File]::WriteAllText($extra, 'unrelated')
$gameFile = "$target.game.exe"
[IO.File]::WriteAllText($gameFile, 'External game fixture')
$gameHash = (Get-FileHash $gameFile).Hash
$art = Join-Path $profilePath 'art\custom'
New-Item -ItemType Directory -Path $art -Force | Out-Null
$cover = Join-Path $art 'cover.png'
[IO.File]::WriteAllBytes($cover, [Convert]::FromBase64String('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII='))
Copy-Item $cover "$art\hero.png"
Copy-Item $cover "$art\logo.png"
$game = @{
  id='game-1'; title='Trò chơi thử'; file=$gameFile; favorite=$true; playMs=12345678; lastPlayed=1740000000000
  cover=([uri]$cover).AbsoluteUri; hero=([uri]"$art\hero.png").AbsoluteUri; logo=([uri]"$art\logo.png").AbsoluteUri
  extra=@{source='legacy'}
}
$hidden = @{id='game-2'; title='Hidden'; file=$gameFile; hidden=$true; playMs=987654}
$settings = @{
  language='vi'; auto=$false; liveDiscovery=$false; welcome=$false; sound=$true; motion=$false
  closeMode='exit'; roots=@('D:\Games'); ignored=@('c:\games\old.exe')
  excludedFolders=@('D:\Games\Skip'); unknown=@{keep=$true}; autoArtwork=$false
}
$utf8 = New-Object Text.UTF8Encoding($false)
[IO.File]::WriteAllText("$profilePath\games.json", (ConvertTo-Json -InputObject @($game, $hidden) -Depth 5), $utf8)
[IO.File]::WriteAllText("$profilePath\settings.json", (ConvertTo-Json $settings -Depth 5), $utf8)
$updates = Join-Path $profilePath 'updates'
New-Item -ItemType Directory -Path $updates | Out-Null
[IO.File]::WriteAllText("$updates\keep.txt", 'unrelated')
if ($CheckRemoval) {
  . "$PSScriptRoot/removal.ps1"
  Initialize-RemovalFixture
}
$baseline = Snapshot
if ($CheckLibrary) { Write-Output "Baseline SHA-256 hashes of the synthetic profile$([Environment]::NewLine)$baseline" }
$flags = '/S --updated'
$setup = $Native
if ($CheckRestart) {
  $flags += ' --force-run'
  $setup = Join-Path $updates 'Luma-Setup.exe'
  if (!$TestClient) { Copy-Item $Native $setup }
}
if ($TestClient) {
  if ($oldVersion -notin '0.1.7','1.0.0-rc.1' -or (Get-Item $TestClient).VersionInfo.ProductVersion -ne $oldVersion) {
    throw 'Expected a matching test-channel client'
  }
  # The standard client only supports stable releases. Keep its NSIS registration.
  Copy-Item -LiteralPath $TestClient -Destination $exe -Force
  & "$PSScriptRoot/in-app-update.ps1" -Exe $exe -Setup $setup -ExpectedHash (Get-FileHash $Native).Hash -Island:$Island
} else {
  Run-Installer $setup $flags
}
if ($CheckRestart) {
  Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class RestartWindow {
  [DllImport("user32.dll")] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, int msg, int wp, int lp);
  public static IntPtr Find(int id) {
    IntPtr hwnd = IntPtr.Zero;
    while ((hwnd=FindWindowEx(IntPtr.Zero,hwnd,"LumaNativeLibrary",null))!=IntPtr.Zero) {
      uint pid;
      GetWindowThreadProcessId(hwnd,out pid);
      if(pid==id && IsWindowVisible(hwnd)) return hwnd;
    }
    return IntPtr.Zero;
  }
}
'@
  $deadline = (Get-Date).AddSeconds(40)
  do {
    Start-Sleep -Milliseconds 250
    $app = Get-Process Luma -ErrorAction SilentlyContinue | Where-Object Path -eq $exe
    $hwnd = if (@($app).Count -eq 1) { [RestartWindow]::Find($app.Id) } else { [IntPtr]::Zero }
  } until (($hwnd -ne [IntPtr]::Zero -and !(Test-Path $setup)) -or (Get-Date) -gt $deadline)
  if (Test-Path $setup) { throw 'Cached installer remains after restart' }
  if ($hwnd -eq [IntPtr]::Zero) { throw 'Expected one restarted Luma library window' }
  if ($TestClient) {
    $command = (Get-CimInstance Win32_Process -Filter "ProcessId=$($app.Id)").CommandLine
    if ($command -notmatch '(?:^|\s)--updated(?:\s|$)') { throw 'Missing --updated on restarted process' }
    Write-Output "PASS restarted PID $($app.Id) with --updated"
  }
  # Get-Process attaches by PID. Retain the process handle before the window exits.
  $handle = $app.Handle
  Start-Sleep -Seconds 2
  if (!$handle -or [RestartWindow]::Find($app.Id) -ne $hwnd -or
      ![RestartWindow]::PostMessage($hwnd,16,0,0) -or !$app.WaitForExit(20000)) {
    throw 'Native restart or close failed'
  }
  if ($app.ExitCode -ne 0) { throw "Restarted app exited with code $($app.ExitCode)" }
  Verify 'automatic restart, cached setup cleanup and clean exit'
}
ConfirmNative
if ($Previous) { Verify "Rust $oldVersion to Rust $((Get-ItemProperty $key).DisplayVersion)" }
else { Verify 'Electron to Rust' }
if ($CheckLibrary) {
  $preview = "$target.png"
  Run-Installer $exe "--detail game-1 --snapshot ""$preview"""
  if (!(Test-Path $preview) -or (Get-Item $preview).Length -lt 1024) {
    throw 'The installed launcher could not render the migrated game'
  }
  Verify 'first read of the installed library and artwork'
}
$lock = [IO.File]::Open($exe, 'Open', 'Read', 'Read')
try {
  $blocked = Start-Process $Native -ArgumentList '/S --updated' -PassThru -Wait -WindowStyle Hidden
  if ($blocked.ExitCode -ne 2) { throw 'Setup should reject a locked executable' }
} finally {
  $lock.Dispose()
}
ConfirmNative
Verify 'locked executable'
Run-Installer $Native '/S --updated'
ConfirmNative
Verify 'Rust in-place update'
Remove-Luma
Verify 'Rust uninstall'
Run-Installer $Native "/S /D=$target"
ConfirmNative
Verify 'Rust reinstall'
Remove-Luma
Verify 'final uninstall'
if ($CheckRemoval) { Test-RemovalOptions }

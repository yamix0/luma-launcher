# Drive an installed test-feed client on a disposable Windows runner.
param(
  [switch]$Island,
  [Parameter(Mandatory)][string]$Exe,
  [Parameter(Mandatory)][string]$Setup,
  [Parameter(Mandatory)][string]$ExpectedHash
)
$ErrorActionPreference = 'Stop'
$version = (Get-Item $Exe).VersionInfo.ProductVersion
if ((Test-Path $Setup) -or (Test-Path "$Setup.part")) { throw 'Expected an empty update cache' }

Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;

public static class UpdateClient {
  public static void Key(int pid, IntPtr window, int key) {
    if (Window(pid,"LumaNativeLibrary") != window || !PostMessage(window,0x100,key,0))
      throw new Exception("Missing test window");
  }
  [DllImport("user32.dll", CharSet=CharSet.Unicode)]
  static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint id);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, [Out] int[] rect);
  [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, int msg, int w, int l);
  [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr h, int id);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)]
  static extern int GetDlgItemText(IntPtr h, int id, StringBuilder text, int len);

  public static IntPtr Window(int pid, string cls) {
    IntPtr h = IntPtr.Zero;
    while ((h = FindWindowEx(IntPtr.Zero, h, cls, null)) != IntPtr.Zero) {
      uint owner;
      GetWindowThreadProcessId(h, out owner);
      if (pid == owner && IsWindowVisible(h)) return h;
    }
    return IntPtr.Zero;
  }

  public static void ClickUpdate(int pid, IntPtr h) {
    int[] r = new int[4];
    if (h == IntPtr.Zero || Window(pid,"LumaNativeLibrary") != h || !GetClientRect(h,r))
      throw new Exception("Missing client window");
    // Center of View.update in the header, in device pixels.
    double scale = GetDpiForWindow(h) / 96.0;
    int x = (int)(r[2] - Math.Clamp(r[2]*0.05,24*scale,96*scale) - 95*scale);
    int y = (int)(Math.Clamp(r[3]*0.046,18*scale,44*scale) + 58*scale);
    if (scale <= 0 || x <= 0 || y >= r[3] ||
        !PostMessage(h,0x201,1,x | (y<<16)) || !PostMessage(h,0x202,0,x | (y<<16)))
      throw new Exception("Cannot activate update control");
  }

  public static void ConfirmIsland(int pid, IntPtr owner) {
    // The install panel starts with no selection. Up selects its last row.
    if (Window(pid,"LumaNativeLibrary") != owner || Window(pid,"#32770") != IntPtr.Zero ||
        !PostMessage(owner,0x100,0x26,0) || !PostMessage(owner,0x100,0x20,0))
      throw new Exception("Cannot confirm install in the RC library");
  }
  public static bool Confirm(int pid, IntPtr owner) {
    IntPtr dialog = Window(pid,"#32770");
    if (dialog == IntPtr.Zero) return false;
    var text = new StringBuilder(256);
    GetDlgItemText(dialog,65535,text,text.Capacity);
    if (GetWindow(dialog,4) != owner || text.ToString() != "Install the update and restart Luma?" ||
        GetDlgItem(dialog,6) == IntPtr.Zero || GetDlgItem(dialog,7) == IntPtr.Zero)
      throw new Exception("Unexpected dialog: " + text);
    if (!PostMessage(dialog,0x111,6,0)) throw new Exception("Cannot confirm install");
    return true;
  }
}
'@

$client = Start-Process -FilePath $Exe -PassThru -WindowStyle Normal
$timer = [Diagnostics.Stopwatch]::StartNew()
do {
  Start-Sleep -Milliseconds 200
  if ($client.HasExited -or $timer.Elapsed.TotalSeconds -gt 30) { throw "$version library unavailable" }
  $window = [UpdateClient]::Window($client.Id, 'LumaNativeLibrary')
} until ($window -ne [IntPtr]::Zero)
Write-Output "Started test-channel $version PID $($client.Id) with empty cache"
# Allow the startup check to complete. Never repeat a click during a transfer.
if ($Island) {
  function Wait-UpdateSignal([string]$name) {
    $file = Join-Path $env:LUMA_FIXTURE $name
    $until = (Get-Date).AddSeconds(30)
    do {
      Start-Sleep -Milliseconds 120
      if ($client.HasExited -or (Get-Date) -gt $until) { throw "Missing Island state $name" }
    } until ((Test-Path $file) -and (Get-Item $file).Length)
    return [IO.File]::ReadAllText($file)
  }
  $targetVersion = Wait-UpdateSignal offer
  [UpdateClient]::Key($client.Id,$window,39)
  [UpdateClient]::Key($client.Id,$window,13)
  if ((Wait-UpdateSignal notes) -ne "https://github.com/yamix0/luma-launcher/releases/tag/v$targetVersion") {throw 'Incorrect release notes'}
  [UpdateClient]::Key($client.Id,$window,39)
  [UpdateClient]::Key($client.Id,$window,13)
} else {
  Start-Sleep -Seconds 7
  [UpdateClient]::ClickUpdate($client.Id, $window)
}
$timer.Restart()
while (!(Test-Path $Setup)) {
  if ($client.HasExited -or $timer.Elapsed.TotalSeconds -gt 60) {
    throw "$version did not stage the download. Partial file present = $(Test-Path "$Setup.part")"
  }
  Start-Sleep -Milliseconds 200
}
if ((Test-Path "$Setup.part") -or (Get-FileHash $Setup).Hash -ne $ExpectedHash) {
  throw 'Unexpected download or leftover partial file'
}
$pass = "PASS $version staged $((Get-Item $Setup).Length) bytes with SHA-256 $ExpectedHash"
Write-Output $pass
if ($env:GITHUB_STEP_SUMMARY) { "- $pass" | Add-Content $env:GITHUB_STEP_SUMMARY }
if ($Island) {
  if ((Wait-UpdateSignal ready) -ne $targetVersion) {throw 'Version changed during transfer'}
  [UpdateClient]::Key($client.Id,$window,37)
  [UpdateClient]::Key($client.Id,$window,13)
} else {
Start-Sleep -Milliseconds 750
[UpdateClient]::ClickUpdate($client.Id, $window)
$timer.Restart()
if ($version -eq '1.0.0-rc.1') {
  Start-Sleep -Milliseconds 800
  [UpdateClient]::ConfirmIsland($client.Id, $window)
} else {
  while (![UpdateClient]::Confirm($client.Id, $window)) {
    if ($client.HasExited -or $timer.Elapsed.TotalSeconds -gt 12) { throw 'Missing install confirmation' }
    Start-Sleep -Milliseconds 200
  }
}
}
if (!$client.WaitForExit(30000) -or $client.ExitCode -ne 0) { throw "$version did not exit cleanly" }
Write-Output 'PASS confirmed install and old client exited cleanly'

param(
  [int]$Runs = 3,
  [string]$Output = (Join-Path $env:TEMP ('luma-bench-'+[guid]::NewGuid())),
  [ValidateSet('off','press','flight','scroll','all')][string[]]$Effects = @('off','press','flight','scroll','all'),
  [string]$Fixture
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..\..").Path
$native = Join-Path $root 'native\target\release\luma-native.exe'
$Output = (New-Item -ItemType Directory -Path $Output).FullName
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class BenchWindow {
  [DllImport("user32.dll", SetLastError=true)]
  public static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
}
'@
function Wait-File($file, $process) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  while (!(Test-Path -LiteralPath $file)) {
    if ($process.HasExited -or $clock.Elapsed.TotalSeconds -gt 25) {
      if (Test-Path "$dir\error") { Get-Content "$dir\error" | Write-Host }
      throw "Missing $file"
    }
    Start-Sleep -Milliseconds 1
  }
}
function Read-Json($file) {
  for ($retry=0; $retry -lt 10; $retry++) {
    $data = Get-Content -LiteralPath $file -Raw
    if ($data) { return $data | ConvertFrom-Json }
    Start-Sleep -Milliseconds 5
  }
  throw "No data in $file"
}
function Resources($process) {
  $process.Refresh()
  return @{
    workingMiB=$process.WorkingSet64/1MB
    privateMiB=$process.PrivateMemorySize64/1MB
    cpuMs=$process.TotalProcessorTime.TotalMilliseconds
  }
}
function Measure-Grid($round, $mode) {
  $dir = (New-Item -ItemType Directory "$Output\$mode-$round").FullName
  Set-Content "$dir\effects.txt" $mode -Encoding ascii
  Copy-Item "$Output\games.json","$Output\settings.json" -Destination $dir
  $arguments = "--library `"$dir\games.json`" --benchmark `"$dir`""
  $watch = [Diagnostics.Stopwatch]::StartNew()
  $p = Start-Process $native -ArgumentList $arguments -PassThru
  try {
    Wait-File "$dir\first" $p
    $first = $watch.Elapsed.TotalMilliseconds
    Wait-File "$dir\ready" $p
    $ready = $watch.Elapsed.TotalMilliseconds
    $grid = Read-Json "$dir\ready"
    foreach ($effect in 'press','flight','scroll') {
      if ($grid.$effect -ne ($mode -eq 'all' -or $mode -eq $effect)) {
        throw "Unexpected $effect state for $mode. Check Windows animation settings."
      }
    }
    if ($grid.count -ne 1000 -or $grid.width -ne 1280 -or $grid.height -ne 800) {
      throw "Unexpected grid $($grid | ConvertTo-Json -Compress)"
    }
    Start-Sleep -Milliseconds 1200
    $idle = Resources $p
    $idleTimer = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Milliseconds 2000
    $after = Resources $p
    $idleCpu = ($after.cpuMs-$idle.cpuMs)/$idleTimer.Elapsed.TotalMilliseconds*100
    $elapsed = @()
    $p.Refresh()
    $handle = $p.MainWindowHandle
    for ($i=0; $i -lt 32; $i++) {
      $step = [Diagnostics.Stopwatch]::StartNew()
      if (![BenchWindow]::PostMessage($handle,0x8002,0,0)) { throw "No native window" }
      Wait-File "$dir\done$i" $p
      $elapsed += $step.Elapsed.TotalMilliseconds
      if ($i -ge 19) { Start-Sleep -Milliseconds 350 }
      else { Start-Sleep -Milliseconds 55 }
    }
    [void][BenchWindow]::PostMessage($handle,0x8002,0,0)
    Wait-File "$dir\result.json" $p
    if (!$p.WaitForExit(10000) -or $p.ExitCode -ne 0) { throw "Unexpected exit native" }
    $result = Read-Json "$dir\result.json"
    $record = [ordered]@{
      mode=$mode;round=$round;firstMs=$first;readyMs=$ready;visible=$grid.visible
      idle=$after;idlePercentOfOneCore=$idleCpu;searchMs=$elapsed[0..3];scrollMs=$elapsed[4..19]
      appTimings=$result;active=@{press=$grid.press;flight=$grid.flight;scroll=$grid.scroll}
    }
    $record | ConvertTo-Json -Depth 5 | Set-Content "$dir\metrics.json"
    Write-Host "$mode $round | grid $([math]::Round($first)) ms | ready $([math]::Round($ready)) ms | private $([math]::Round($after.privateMiB,1)) MiB | $($grid.visible) visible"
    return $record
  } finally {
    if (!$p.HasExited) { [void]$p.CloseMainWindow() }
  }
}
if ($Fixture) {
  Copy-Item -LiteralPath (Join-Path $Fixture 'games.json') -Destination $Output
} else {
  Add-Type -AssemblyName System.Drawing
  $bitmap = [Drawing.Bitmap]::new(640, 360)
  $canvas = [Drawing.Graphics]::FromImage($bitmap)
  try {
    $games = foreach ($i in 0..999) {
      $file = Join-Path $Output "$i.jpg"
      $canvas.Clear([Drawing.Color]::FromArgb(70, 80 + $i % 150, 145))
      $canvas.FillEllipse([Drawing.Brushes]::White, $i % 500, 90, 90, 90)
      $bitmap.Save($file, [Drawing.Imaging.ImageFormat]::Jpeg)
      $title = if ($i % 3 -eq 0) { "Starfall $i" } else { "Game $i" }
      @{ id="$i"; title=$title; file="$Output\demo.exe"; cover=([uri]$file).AbsoluteUri }
    }
  } finally {
    $canvas.Dispose()
    $bitmap.Dispose()
  }
  ConvertTo-Json -InputObject $games -Compress | Set-Content "$Output\games.json" -Encoding utf8
}
'{"auto":false,"liveDiscovery":false,"motion":true}' | Set-Content "$Output\settings.json" -Encoding ascii
$records = foreach ($round in 1..$Runs) {
  for ($i = 0; $i -lt $Effects.Count; $i++) {
    $mode = $Effects[($i + $round - 1) % $Effects.Count]
    Measure-Grid $round $mode
  }
}
ConvertTo-Json -InputObject @($records) -Depth 6 | Set-Content "$Output\results.json"
Write-Host $Output

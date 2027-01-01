param(
  [Parameter(Mandatory)][string]$Binary,
  [string]$Output = (Join-Path $env:TEMP "LumaScreens-$([guid]::NewGuid())")
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$work = New-Item -ItemType Directory -Path (Join-Path $env:TEMP "LumaDisplay-$([guid]::NewGuid())")
New-Item -ItemType Directory -Force -Path $Output | Out-Null
$library = Join-Path $work.FullName 'games.json'
$games = foreach ($i in 1..10000) {
  @{ id="g$i"; title="Game $i"; file="$work\Example$i.exe"; playMs=987654; hidden=($i % 10 -eq 0) }
}
[IO.File]::WriteAllText($library,(ConvertTo-Json -InputObject $games -Compress),[Text.UTF8Encoding]::new($false))
$initial = (Get-FileHash $library).Hash
foreach ($case in '1280x720x96 --welcome-preview','1366x768x120 --grid','1920x1080x144 --about-preview','2560x1440x192 --more','3840x2160x192 --detail g9999') {
  $display,$mode = $case.Split(' ',2)
  $png = Join-Path $Output "$display.png"
  $flags = "--library ""$library"" --display $display $mode --snapshot ""$png"""
  $process = Start-Process -FilePath $Binary -ArgumentList $flags -WindowStyle Hidden -PassThru
  if (!$process.WaitForExit(45000) -or $process.ExitCode -or !(Test-Path $png)) { throw "Snapshot failed for $case" }
  $image = [Drawing.Bitmap]::new($png)
  try {
    if ($display -notlike "$($image.Width)x$($image.Height)x*") { throw "Wrong dimensions for $case" }
    $samples = foreach ($x in 1..30) {
      foreach ($y in 1..20) { $image.GetPixel([int]($x*$image.Width/31),[int]($y*$image.Height/21)).ToArgb() }
    }
    if (($samples | Sort-Object -Unique).Count -lt 8) { throw "Blank snapshot for $case" }
  } finally { $image.Dispose() }
  if ((Get-FileHash $library).Hash -ne $initial) { throw "Library changed during $case" }
  Write-Output "PASS $case 10000 records, unchanged"
}
Write-Output "Snapshots in $Output"

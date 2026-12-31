param([string]$MakeNsis = 'makensis.exe')

$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
  $metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
  if ($LASTEXITCODE) { throw 'Could not read Cargo metadata' }
  $version = ($metadata.packages | Where-Object name -eq 'luma-native').version
  if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Expected a stable version' }
  cargo build --locked --release -p luma-native --target x86_64-pc-windows-msvc
  if ($LASTEXITCODE) { throw 'Rust build failed' }
  $binary = Join-Path $metadata.target_directory 'x86_64-pc-windows-msvc\release\luma-native.exe'
  $dist = New-Item -ItemType Directory -Force -Path ..\dist
  $setup = Join-Path $dist.FullName "Luma-Setup-$version-x64.exe"
  & $MakeNsis /V3 /WX "/DVERSION=$version" "/DBINARY=$binary" "/DOUTPUT=$setup" installer.nsi
  if ($LASTEXITCODE) { throw 'NSIS build failed' }
  $hash = (Get-FileHash -Algorithm SHA256 $setup).Hash.ToLowerInvariant()
  "$hash  $([IO.Path]::GetFileName($setup))" | Set-Content "$setup.sha256" -Encoding ascii
} finally {
  Pop-Location
}

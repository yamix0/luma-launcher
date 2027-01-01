# Build a disposable RC client from the current UI. Never modify the packaged source.
param([Parameter(Mandatory)][string]$Setup, [Parameter(Mandatory)][string]$Previous)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Requires a disposable GitHub-hosted runner'
}
$Setup = (Resolve-Path $Setup).Path
$Previous = (Resolve-Path $Previous).Path
$root = Join-Path $env:RUNNER_TEMP ("island-" + [guid]::NewGuid())
New-Item -ItemType Directory "$root/native" | Out-Null
Copy-Item assets $root -Recurse
Copy-Item native/src,native/build.rs,native/Cargo.toml,native/Cargo.lock "$root/native" -Recurse
$version = (Get-Item $Setup).VersionInfo.ProductVersion
$name = "Luma-Setup-$version-x64.exe"
$hash = (Get-FileHash $Setup).Hash.ToLowerInvariant()
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Expected a stable test target' }
$feed = @{tag_name="v$version";draft=$false;prerelease=$false;assets=@(@{
    name=$name;state='uploaded';size=(Get-Item $Setup).Length;digest="sha256:$hash"
})}
$env:LUMA_FIXTURE = $root
Copy-Item $Setup "$root/setup.bin"
$feed | ConvertTo-Json -Depth 5 | Set-Content "$root/release.json" -Encoding utf8NoBOM
function Edit-Fixture([string]$name,[string]$before,[string]$after) {
    $path=Join-Path "$root/native" $name
    $src=[IO.File]::ReadAllText($path).Replace("`r`n","`n")
    if (!$src.Contains($before)) {throw "Missing fixture hook in $name"}
    [IO.File]::WriteAllText($path,$src.Replace($before,$after))
}
Edit-Fixture Cargo.toml "version = `"$version`"" 'version = "1.0.0-rc.1"'
Edit-Fixture Cargo.lock "name = `"luma-native`"`nversion = `"$version`"" "name = `"luma-native`"`nversion = `"1.0.0-rc.1`""
Edit-Fixture src/downloads.rs '    receive_response(host, path, max, update, None, receive)' @'
    if update {
        let root=std::path::PathBuf::from(std::env::var_os("LUMA_FIXTURE")?);
        let name=match (host,path) {
            ("api.github.com","/repos/yamix0/luma-launcher/releases/latest")=>"release.json",
            ("github.com",p) if p.starts_with("/yamix0/luma-launcher/releases/download/")=>"setup.bin",
            _=>return None,
        };
        let bytes=std::fs::read(root.join(name)).ok()?;
        return (bytes.len()<=max && bytes.chunks(16384).all(receive)).then_some(200);
    }
    receive_response(host, path, max, update, None, receive)
'@
Edit-Fixture src/window.rs 'v.close_prompt.show_update(version, size, ready);' @'
v.close_prompt.show_update(version, size, ready);
        let root=std::path::PathBuf::from(std::env::var_os("LUMA_FIXTURE").unwrap());
        std::fs::write(root.join(if ready {"ready"} else {"offer"}),version).unwrap();
'@
Edit-Fixture src/window.rs 'if let Some(url) = updater.release_notes() {' @'
if let Some(url) = updater.release_notes() {
                if let Some(root)=std::env::var_os("LUMA_FIXTURE"){
                    std::fs::write(std::path::PathBuf::from(root).join("notes"),url).unwrap();
                    return;
                }
'@
cargo build --release --locked --target x86_64-pc-windows-msvc --manifest-path "$root/native/Cargo.toml" --bin luma-native
if ($LASTEXITCODE) {throw 'Could not build isolated test client'}
$client = "$root/native/target/x86_64-pc-windows-msvc/release/luma-native.exe"
& "$PSScriptRoot/upgrade.ps1" -Native $Setup -Binary "$env:RUNNER_TEMP/Luma.exe.new" -Previous $Previous -CheckLibrary -CheckRestart -TestClient $client -Island

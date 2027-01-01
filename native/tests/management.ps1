param([switch]$Welcome, [switch]$WelcomeSkip, [switch]$SessionStop, [switch]$SettingsIsland, [switch]$LaunchChoice, [switch]$ClosePrompt, [switch]$ArtworkMenu, [switch]$Variants, [switch]$Portable, [switch]$Deep, [switch]$Scan, [string]$Binary = "$PSScriptRoot\..\target\release\luma-native.exe")
if ($WelcomeSkip) { $Welcome = $true }
$ErrorActionPreference = 'Stop'
if ($Variants) { $Portable = $true }
if ($Portable) { $Deep = $true }
# Only address the window owned by our isolated process. No system input injection.
if (-not ('LumaManagement' -as [type])) {
    Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class LumaManagement {
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, [Out] int[] rect);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, int msg, int wp, int lp);
    [DllImport("user32.dll")] static extern IntPtr GetLastActivePopup(IntPtr h);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr h,int msg,IntPtr wp,string text);
    [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr h);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr h, Child cb, IntPtr data);
    [DllImport("user32.dll")] static extern int GetClassName(IntPtr h,System.Text.StringBuilder name,int length);
    delegate bool Child(IntPtr h,IntPtr data);
    public static void Pick(IntPtr owner,int id,string path) {
        IntPtr picker=GetLastActivePopup(owner);
        uint pid;
        GetWindowThreadProcessId(picker,out pid);
        if(picker==owner || pid!=id) throw new Exception("No isolated picker");
        IntPtr edit=IntPtr.Zero;
        EnumChildWindows(picker,delegate(IntPtr h,IntPtr unused){
            var name=new System.Text.StringBuilder(128);
            GetClassName(h,name,128);
            if(name.ToString()=="Edit" && GetDlgCtrlID(h)==1152) edit=h;
            return true;
        }, IntPtr.Zero);
        if(edit==IntPtr.Zero) throw new Exception("Missing folder field");
        SendMessage(edit,12,IntPtr.Zero,path);
        PostMessage(picker,0x111,1,0);
        System.Threading.Thread.Sleep(600);
        if(GetLastActivePopup(owner)==picker) PostMessage(picker,0x111,1,0);
    }
    public static IntPtr Window(int id) {
        IntPtr h = IntPtr.Zero;
        while ((h = FindWindowEx(IntPtr.Zero, h, "LumaNativeLibrary", null)) != IntPtr.Zero) {
            uint pid;
            GetWindowThreadProcessId(h, out pid);
            if (pid == id) return h;
        }
        return IntPtr.Zero;
    }
}
'@
}
$dir = Join-Path ([IO.Path]::GetTempPath()) ("luma-management-" + [guid]::NewGuid())
$null = New-Item -ItemType Directory -Path $dir
$library = Join-Path $dir 'games.json'
$settings = Join-Path $dir 'settings.json'
$prefs = '{"motion":true,"auto":false,"liveDiscovery":false,"closeMode":"exit","unknown":42}'
if ($Scan -or $Deep) {
    $dir = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) ('Temp\' + (Split-Path $dir -Leaf))
    $library = Join-Path $dir 'games.json'
    $settings = Join-Path $dir 'settings.json'
    if ($Variants) {
        $fixture = Join-Path $dir 'Night Run'
        foreach ($sub in 'bin\x64','bin\x86','Content\Paks') {
            $null = New-Item -ItemType Directory -Path (Join-Path $fixture $sub) -Force
        }
        $target = Join-Path $fixture 'bin\x64\NightRun_x64.exe'
        Copy-Item -LiteralPath $Binary -Destination "$fixture\bin\x86\NightRun_x86.exe"
        Copy-Item -LiteralPath $Binary -Destination "$fixture\Settings.exe"
        [IO.File]::WriteAllText("$fixture\bin\x64\steam_api64.dll", 'fixture')
        [IO.File]::WriteAllText("$fixture\Content\Paks\world.pak", 'fixture')
    } elseif ($Portable) {
        $fixture = Join-Path $dir 'MudRunner'
        $null = New-Item -ItemType Directory -Path $fixture
        $target = Join-Path $fixture 'MudRunner.exe'
        foreach ($pack in 'Media.zip','MeshCache.zip','TextureCache.zip') {
            [IO.File]::WriteAllText((Join-Path $fixture $pack), 'fixture')
        }
    } else {
        $fixture = Join-Path $dir 'Bayonetta'
        $null = New-Item -ItemType Directory -Path "$fixture\data" -Force
        $target = Join-Path $fixture 'Bayonetta.exe'
        [IO.File]::WriteAllText("$fixture\data\data01.cpk", "fixture")
    }
    Copy-Item -LiteralPath $Binary -Destination $target
    if ($Scan) { $prefs = @{motion=$true;auto=$true;liveDiscovery=$false;closeMode='exit';roots=@($fixture);ignored=@($target)} | ConvertTo-Json }
}
if ($ClosePrompt) { $prefs = $prefs.Replace('"exit"', '"ask"') }
if (!$Welcome) {
    [IO.File]::WriteAllText($settings, $prefs)
    [IO.File]::WriteAllText($library, '[{"id":"a","title":"Demo","file":"fixture.exe","playMs":12345,"legacy":true}]')
}
if ($SessionStop) {
    $target=Join-Path $dir 'SessionFixture.exe'
    $marker=Join-Path $dir 'close.txt'
    [IO.File]::WriteAllText("$dir\SessionFixture.cs", @'
using System.IO;
using System.Windows.Forms;
class SessionFixture : Form {
    protected override bool ShowWithoutActivation { get {return true;} }
    static void Main(string[] args) {
        var dir = System.AppDomain.CurrentDomain.BaseDirectory;
        var form = new SessionFixture {Text="Test game",Width=480,Height=320,ShowInTaskbar=false,
            StartPosition=FormStartPosition.Manual,Left=-4000,Top=-4000};
        if(args.Length==0) {
            File.WriteAllText(Path.Combine(dir,"pid.txt"),System.Diagnostics.Process.GetCurrentProcess().Id.ToString());
            form.FormClosing += delegate(object sender, FormClosingEventArgs e) {
                File.AppendAllText(Path.Combine(dir,"close.txt"),"C");
                e.Cancel=!File.Exists(Path.Combine(dir,"allow.txt"));
            };
        }
        var timer = new Timer {Interval=args.Length>0 && args[0]=="duplicate" ? 3500 : 90000};
        timer.Tick += delegate { System.Environment.Exit(0); };
        timer.Start();
        Application.Run(form);
    }
}
'@)
    & "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe "/out:$target" "$dir\SessionFixture.cs"
    if ($LASTEXITCODE) { throw 'Cannot build session fixture' }
    $null=New-Item -ItemType Directory "$dir\other"
    Copy-Item -LiteralPath $target -Destination "$dir\other\SessionFixture.exe"
    $record=@{id='a';title='Test game';file=$target;direct=$true;playMs=12000}
    [IO.File]::WriteAllText($library,(ConvertTo-Json -InputObject @($record)))
}
if ($LaunchChoice) {
    $target = Join-Path $dir 'Fixture.exe'
    $marker = Join-Path $dir 'started.txt'
    [IO.File]::WriteAllText("$dir\Fixture.cs", @'
using System.IO;
using System.Windows.Forms;
class Fixture : Form {
    protected override bool ShowWithoutActivation { get {return true;} }
    static void Main(string[] args) {
        string dir = System.AppDomain.CurrentDomain.BaseDirectory;
        string log = Path.Combine(dir,"started.txt");
        if (Path.GetFileName(Application.ExecutablePath) == "Launcher.exe") {
            File.AppendAllText(log, "L");
            System.Diagnostics.Process.Start(Path.Combine(dir,"Fixture.exe"),"via-launcher");
            return;
        }
        if (args.Length == 0) {
            File.AppendAllText(log,"D");
            File.Copy(Application.ExecutablePath,Path.Combine(dir,"Launcher.exe"));
            System.Threading.Thread.Sleep(2100);
            return;
        }
        File.AppendAllText(log,"G");
        var form = new Fixture {Text="Luma launch test", Width=480, Height=320, ShowInTaskbar=false,
            StartPosition=FormStartPosition.Manual,Left=-4000,Top=-4000};
        var timer = new Timer {Interval=File.ReadAllText(log)=="DLG" ? 19500 : 2200};
        timer.Tick += delegate { form.Close(); };
        timer.Start();
        Application.Run(form);
    }
}
'@)
    & "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe "/out:$target" "$dir\Fixture.cs"
    if ($LASTEXITCODE) { throw 'Cannot build launch fixture' }
    $record = @{id='a';title='Demo';file=$target;legacy=$true;playMs=12345}
    [IO.File]::WriteAllText($library,(ConvertTo-Json -InputObject @($record)))
}
function Send-LumaClick([double]$X, [double]$Y) {
    $coords = ([int]($Y * $scale) -shl 16) -bor [int]($X * $scale)
    if (![LumaManagement]::PostMessage($hwnd, 0x201, 1, $coords)) { throw 'Click failed' }
    Start-Sleep -Milliseconds 420
}
function Invoke-LumaRow([int]$Row) {
    Send-LumaClick ($pad + 254) $center
    Send-LumaClick ($pad + 414) ($top + 26 + 40 * $Row)
}
function Set-LumaText([string]$Text) {
    foreach ($letter in $Text.ToCharArray()) {
        [void][LumaManagement]::PostMessage($hwnd, 0x102, [int]$letter, 0)
    }
    [void][LumaManagement]::PostMessage($hwnd, 0x100, 13, 0)
    Start-Sleep -Milliseconds 450
}
$options = '--library "' + $library + '"'
if ($Welcome) { $options += ' --setup-test' }
$proc = Start-Process $Binary -ArgumentList $options -PassThru -WindowStyle Hidden
try {
    for ($i = 0; $i -lt 100; $i++) {
        $hwnd = [LumaManagement]::Window($proc.Id)
        if ($hwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 100
    }
    if ($hwnd -eq [IntPtr]::Zero) { throw 'No isolated Luma window' }
    Start-Sleep -Milliseconds 700
    $oldDpi = [LumaManagement]::SetThreadDpiAwarenessContext([IntPtr](-4))
    $rect = [int[]]::new(4)
    [void][LumaManagement]::GetClientRect($hwnd, $rect)
    $scale = [LumaManagement]::GetDpiForWindow($hwnd) / 96.0
    $width = $rect[2] / $scale
    $height = $rect[3] / $scale
    $pad = $width * 0.05
    if ($Welcome) {
        if ((Test-Path $library) -or (Test-Path $settings)) { throw 'First run wrote before setup' }
        function Send-GuideKeys([int[]]$keys) {
            foreach ($key in $keys) {
                if (![LumaManagement]::PostMessage($hwnd,0x100,$key,0)) { throw 'Key failed' }
            }
            Start-Sleep -Milliseconds 500
        }
        function Read-GuideSettings {
            # The writer commits on a background thread, including on slower CI machines.
            for ($i = 0; $i -lt 50; $i++) {
                if (Test-Path -LiteralPath $settings) {
                    return (Get-Content -LiteralPath $settings -Raw | ConvertFrom-Json)
                }
                Start-Sleep -Milliseconds 100
            }
            throw "Setup did not save preferences in $dir"
        }
        if ($WelcomeSkip) {
            Send-GuideKeys @(27)
            $value = Read-GuideSettings
            if ($value.welcome -ne $false -or $value.auto -ne $false -or $value.liveDiscovery -ne $false -or (Test-Path $library)) {
                throw 'Skip changed the library or enabled discovery'
            }
            $before = (Get-FileHash $settings).Hash
            $proc.Kill()
            $proc.WaitForExit()
            # Simulate even a stale installer marker. Existing settings must win.
            $proc = Start-Process $Binary -ArgumentList $options -PassThru -WindowStyle Hidden
            for ($i = 0; $i -lt 100; $i++) {
                $hwnd = [LumaManagement]::Window($proc.Id)
                if ($hwnd -ne [IntPtr]::Zero) { break }
                Start-Sleep -Milliseconds 100
            }
            if ($hwnd -eq [IntPtr]::Zero) { throw 'No restarted window' }
            Start-Sleep -Milliseconds 650
            if ((Get-FileHash $settings).Hash -ne $before) { throw 'Restart rewrote settings' }
            Send-GuideKeys @(122)
            if (!(Get-Content $settings -Raw | ConvertFrom-Json).fullscreen) { throw 'Setup still intercepts F11' }
            Write-Output 'PASS skip, restart, unchanged profile and direct library access'
            return
        }
        Send-GuideKeys @(13)
        # Select Grid and disable motion, then continue.
        Send-GuideKeys @(9,9,32,9,32,38,38,38,13)
        # Not now, disable online artwork, then finish.
        Send-GuideKeys @(38,38,38,13)
        Send-GuideKeys @(9,32,38,13)
        Send-GuideKeys @(13)
        $value = Read-GuideSettings
        if (!$value.gridOnStart -or $value.motion -or $value.welcome -or $value.auto -or $value.liveDiscovery -or (Test-Path $library)) { throw "Unexpected first-run settings in $dir" }
        if ($value.autoArtwork -or $value.guideTips -ne 63) { throw 'Artwork or tip setting was lost' }
        function Test-GuideTip([int]$offset, [int]$button, [int]$expected) {
            $y = [Math]::Min(44,[Math]::Max(18,$height*0.046))+21
            $coords = ([int]($y*$scale) -shl 16) -bor [int](($width-$pad-$offset)*$scale)
            [void][LumaManagement]::PostMessage($hwnd,0x200,0,$coords)
            Start-Sleep -Milliseconds 350
            Send-LumaClick ($width/2+$button) ($height-42)
            if ((Get-Content $settings -Raw | ConvertFrom-Json).guideTips -ne $expected) {
                throw "Guide tip acknowledgement failed, expected $expected"
            }
        }
        Test-GuideTip 21 110 59
        Test-GuideTip 100 210 0
        $before = (Get-FileHash $settings).Hash
        Send-GuideKeys @(121,38,38,13,38,13)
        Send-GuideKeys @(13,9,32,27)
        if ((Get-FileHash $settings).Hash -ne $before) { throw 'Skipping replay changed settings' }
        Write-Output 'PASS first launch, grid, reduced motion, offline artwork, manual setup and replay'
        return
    }
    if ($SessionStop) {
        function Send-SessionKey([int]$code=13) {
            [void][LumaManagement]::PostMessage($hwnd,0x100,$code,0)
            Start-Sleep -Milliseconds 500
        }
        $decoy=Start-Process -FilePath "$dir\other\SessionFixture.exe" -ArgumentList 'decoy' -PassThru -WindowStyle Hidden
        try {
            Send-SessionKey
            Start-Sleep -Seconds 19
            $game=Get-Process -Id ([int][IO.File]::ReadAllText("$dir\pid.txt"))
            # Retain a process handle to read the exit code even after Windows releases the PID.
            $null=$game.Handle
            if ($game.ProcessName -ne 'SessionFixture') { throw 'Unexpected fixture process' }
            $duplicate=Start-Process -FilePath $target -ArgumentList 'duplicate' -PassThru -WindowStyle Hidden
            Start-Sleep -Milliseconds 600
            Send-SessionKey
            if ($duplicate.HasExited -or $game.HasExited -or (Test-Path $marker)) { throw "Ambiguous session was closed in $dir" }
            if (!$duplicate.WaitForExit(6000)) {throw 'Duplicate did not exit'}
            Send-SessionKey
            if ([IO.File]::ReadAllText($marker) -ne 'C') {throw "Missing normal close request in $dir"}
            Send-SessionKey
            Start-Sleep -Seconds 6
            Send-SessionKey
            Send-SessionKey
            if ($game.HasExited -or $decoy.HasExited) {throw 'Force confirmation did not default to cancel'}
            Send-SessionKey
            Send-SessionKey 39
            Send-SessionKey
            if (!$game.WaitForExit(4000) -or $game.ExitCode -ne 1 -or $decoy.HasExited) { throw "Force quit exited=$($game.HasExited) code=$($game.ExitCode) decoyExited=$($decoy.HasExited) in $dir" }
            Start-Sleep -Seconds 2
            $first=(Get-Content $library -Raw|ConvertFrom-Json)[0].playMs
            if ($first -lt 30000) {throw 'First session did not commit'}
            [IO.File]::WriteAllText("$dir\allow.txt","yes")
            Send-SessionKey
            Start-Sleep -Seconds 19
            $next=Get-Process -Id ([int][IO.File]::ReadAllText("$dir\pid.txt"))
            $null=$next.Handle
            Send-SessionKey
            if (!$next.WaitForExit(4000) -or $next.ExitCode -ne 0 -or $decoy.HasExited) {throw "Wrong graceful close result in $dir"}
            Start-Sleep -Seconds 2
            if ((Get-Content $library -Raw|ConvertFrom-Json)[0].playMs -le $first -or [IO.File]::ReadAllText($marker) -ne 'CC') {throw 'Wrong time or repeated WM_CLOSE'}
            Write-Output 'Passed ambiguous instance refusal, cancel, confirmed force quit, same-name decoy, graceful exit and playtime'
        } finally {
            if (!$decoy.HasExited) {$decoy.Kill()}
        }
        return
    }
    if ($SettingsIsland) {
        $before=[IO.File]::ReadAllText($library)
        function Send-SettingsKeys([int[]]$Keys) {
            foreach($key in $Keys) {
                [void][LumaManagement]::PostMessage($hwnd,0x100,$key,0)
                Start-Sleep -Milliseconds 100
            }
            Start-Sleep -Milliseconds 400
        }
        $y=[Math]::Min(44,[Math]::Max(18,$height*0.046))
        $x=$width-$pad-80
        Send-LumaClick ($width-$pad-21) ($y+21)
        Send-LumaClick $x ($y+116)
        Send-LumaClick $x ($y+116)
        $value=Get-Content -LiteralPath $settings -Raw | ConvertFrom-Json
        if ($value.motion -ne $false) { throw "Motion switch failed in $dir" }
        Send-SettingsKeys @(27,40,13,40,40,40,13)
        $value=Get-Content -LiteralPath $settings -Raw | ConvertFrom-Json
        if ($value.returnAfterGame -ne $false) { throw "Keyboard navigation failed in $dir" }
        Send-SettingsKeys @(27,27,122)
        $value=Get-Content -LiteralPath $settings -Raw | ConvertFrom-Json
        if (!$value.fullscreen) { throw "F11 failed in $dir" }
        Send-SettingsKeys @(122)
        $value=Get-Content -LiteralPath $settings -Raw | ConvertFrom-Json
        if ($value.fullscreen -or $value.motion -or $value.unknown -ne 42 -or $value.closeMode -ne 'exit' -or [IO.File]::ReadAllText($library) -cne $before -or [IO.File]::ReadAllText("$dir\settings.json.before-s9.bak") -cne $prefs) { throw "Preservation failed in $dir" }
        Write-Output 'Verified Settings Island, keyboard, fullscreen, original backup and library preservation'
        return
    }
    if ($LaunchChoice) {
        $original = [IO.File]::ReadAllText($library)
        [void][LumaManagement]::PostMessage($hwnd,0x100,13,0)
        Start-Sleep -Seconds 8
        if ([IO.File]::ReadAllText($library) -cne $original) { throw "Failed launch wrote playtime, Recent or preferences in $dir" }
        $game = (Get-Content -Raw -LiteralPath $library | ConvertFrom-Json)[0]
        if ($game.direct -or $game.launcher -or [IO.File]::ReadAllText($marker) -cne 'D') { throw "Direct trial failed in $dir" }
        [void][LumaManagement]::PostMessage($hwnd,0x102,108,0)
        Start-Sleep -Seconds 3
        $game = (Get-Content -Raw -LiteralPath $library | ConvertFrom-Json)[0]
        if ([IO.File]::ReadAllText($library) -cne $original -or [IO.File]::ReadAllText($marker) -cne 'DLG') { throw "Launcher trial failed or committed too soon in $dir" }
        Start-Sleep -Seconds 19
        $game = (Get-Content -Raw -LiteralPath $library | ConvertFrom-Json)[0]
        if ($game.launcher -ne (Join-Path $dir 'Launcher.exe') -or !$game.legacy -or !$game.lastPlayed -or $game.playMs -lt 27345) { throw "Choice or playtime failed in $dir" }
        $confirmed = [IO.File]::ReadAllText($library)
        [void][LumaManagement]::PostMessage($hwnd,0x100,13,0)
        Start-Sleep -Seconds 8
        if ([IO.File]::ReadAllText($marker) -cne 'DLGLG') { throw "Second Play did not reuse the saved choice in $dir" }
        if ([IO.File]::ReadAllText($library) -cne $confirmed) { throw "Failed repeat launch changed confirmed session in $dir" }
        Write-Output 'Passed direct trial, early exit, launcher recovery, delayed save and repeat Play'
        return
    }
    if ($ClosePrompt) {
        $before = [IO.File]::ReadAllText($library)
        function Send-LumaPromptEvent([int]$Message, [int]$Key, [int]$Data) {
            if (![LumaManagement]::PostMessage($hwnd, $Message, $Key, $Data)) { throw "Could not send prompt event" }
            Start-Sleep -Milliseconds 510
        }
        # Start-Process suppresses the initial ShowWindow call. Restore our fixture first.
        Send-LumaPromptEvent 0x8004 0 0x202
        if (![LumaManagement]::IsWindowVisible($hwnd)) { throw 'Fixture not visible before test' }
        Send-LumaPromptEvent 16 0 0
        Send-LumaPromptEvent 0x100 27 0
        if ($proc.HasExited -or ![LumaManagement]::IsWindowVisible($hwnd)) { throw 'Esc did not cancel' }
        Send-LumaPromptEvent 16 0 0
        Send-LumaClick ($width / 2 - 174) ($height / 2 + 50)
        if ($proc.HasExited -or ![LumaManagement]::IsWindowVisible($hwnd)) { throw 'Cancel failed' }
        Send-LumaPromptEvent 16 0 0
        Send-LumaClick ($width / 2 + 133) ($height / 2 + 50)
        if ($proc.HasExited -or [LumaManagement]::IsWindowVisible($hwnd)) { throw 'Tray failed' }
        Send-LumaPromptEvent 0x8004 0 0x202
        if (![LumaManagement]::IsWindowVisible($hwnd)) { throw 'Tray restore failed' }
        Send-LumaPromptEvent 16 0 0
        Send-LumaPromptEvent 0x100 37 0
        Send-LumaPromptEvent 0x100 13 0
        if (!$proc.WaitForExit(3000) -or $proc.ExitCode -ne 0) { throw 'Exit failed' }
        if ([IO.File]::ReadAllText($library) -cne $before -or [IO.File]::ReadAllText($settings) -cne $prefs) { throw 'Unexpected changes to isolated profile' }
        Write-Output 'Verified Esc, Cancel, tray, restore, keyboard exit and unchanged profile'
        return
    }
    $columns = if ($width -lt 940) { 2 } else { 3 }
    $card = (($width - 2 * $pad + 20) / $columns - 20) / 2
    $grid = $height * 0.95 - [Math]::Min($card, $height * 0.258)
    $center = [Math]::Min([Math]::Max(220.0, $grid * 0.62), $grid - 112) + 26
    $top = [Math]::Max(8.0, [Math]::Min($center - 146, $height - 300))
    if ($Deep) {
        $original = [IO.File]::ReadAllText($library)
        $y = [Math]::Min(44.0,[Math]::Max(18.0,$height * 0.046))
        $right = $width - $pad - 54
        Send-LumaClick ($right - 20) ($y + 21)
        Send-LumaClick ($right - 80) ($y + 196)
        Start-Sleep -Milliseconds 500
        [LumaManagement]::Pick($hwnd,$proc.Id,$fixture)
        Start-Sleep -Milliseconds 1400
        if ([IO.File]::ReadAllText($library) -cne $original) { throw 'Deep scan wrote before confirmation' }
        $panelRight = $width / 2 + [Math]::Min(780.0, $width - 48) / 2
        if ($Portable) {
            Send-LumaClick ($panelRight - 104) ($height / 2 + 122)
            if ([IO.File]::ReadAllText($library) -cne $original) { throw 'Portable match was preselected' }
            Send-LumaClick ($width / 2) ($height / 2 - 34)
            if ([IO.File]::ReadAllText($library) -cne $original) { throw 'Selecting a row imported it' }
        }
        Send-LumaClick ($panelRight - 104) ($height / 2 + 122)
        Start-Sleep -Milliseconds 700
        $saved = Get-Content -Raw -LiteralPath $library | ConvertFrom-Json
        if ($saved.Count -ne 2 -or $saved[1].file -ne $target -or $saved[0].playMs -ne 12345 -or !$saved[0].legacy -or [IO.File]::ReadAllText($settings) -cne $prefs) { throw "Deep confirmation failed in $dir" }
        Write-Output "Verified Deep scan folder selection and confirmation in $dir"
        return
    }
    if ($Scan) {
        $original = '[{"id":"a","title":"Demo","file":"fixture.exe","playMs":12345,"legacy":true}]'
        Start-Sleep -Milliseconds 1100
        [void][LumaManagement]::PostMessage($hwnd, 0x100, 116, 0)
        Start-Sleep -Milliseconds 1200
        [void][LumaManagement]::PostMessage($hwnd, 0x100, 27, 0)
        Start-Sleep -Milliseconds 500
        if ([IO.File]::ReadAllText($library) -cne $original) { throw 'Startup or canceled scan wrote to disk' }
        $y = [Math]::Min(44.0,[Math]::Max(18.0,$height * 0.046))
        $right = $width - $pad - 54
        Send-LumaClick ($right - 20) ($y + 21)
        Send-LumaClick ($right - 80) ($y + 156)
        Start-Sleep -Milliseconds 1400
        if ([IO.File]::ReadAllText($library) -cne $original) { throw 'Review wrote before confirmation' }
        $panelRight = $width / 2 + [Math]::Min(780.0, $width - 48) / 2
        Send-LumaClick ($panelRight - 104) ($height / 2 + 122)
        Start-Sleep -Milliseconds 700
        $saved = Get-Content -Raw -LiteralPath $library | ConvertFrom-Json
        if ($saved.Count -ne 2 -or !$saved[1].lumaRemoved -or $saved[1].title -ne 'Bayonetta' -or $saved[0].playMs -ne 12345 -or !$saved[0].legacy -or [IO.File]::ReadAllText($settings) -cne $prefs) { throw "Confirmation failed in $dir" }
        Write-Output "Verified startup, cancellation and explicit confirmation in $dir"
        return
    }
    if ($ArtworkMenu) {
        $before = [IO.File]::ReadAllText($library)
        $y = [Math]::Min(44.0,[Math]::Max(18.0,$height * 0.046))
        Send-LumaClick ($width - $pad - 21) ($y + 21)
        Send-LumaClick ($width - $pad - 90) ($y + 196)
        Send-LumaClick ($width - $pad - 90) ($y + 156)
        foreach ($letter in 'fixture'.ToCharArray()) {
            [void][LumaManagement]::PostMessage($hwnd, 0x102, [int]$letter, 0)
        }
        [void][LumaManagement]::PostMessage($hwnd, 0x100, 27, 0)
        Start-Sleep -Milliseconds 450
        Invoke-LumaRow 2
        $artTop = [Math]::Max(8.0, [Math]::Min($center - 146, $height - 300))
        Send-LumaClick ($pad + 414) ($artTop + 226)
        [void][LumaManagement]::PostMessage($hwnd, 0x100, 27, 0)
        Start-Sleep -Milliseconds 450
        if ([IO.File]::ReadAllText($library) -cne $before -or [IO.File]::ReadAllText($settings) -cne $prefs) {
            throw "Canceling the artwork dialogs changed the profile"
        }
        Write-Output "Artwork menu cancellation preserved the isolated profile"
    }
    Invoke-LumaRow 0
    Set-LumaText 'New title'
    Invoke-LumaRow 1
    Set-LumaText 'Action'
    Invoke-LumaRow 5
    $game = (Get-Content -Raw -LiteralPath $library | ConvertFrom-Json)[0]
    if (!$game.hidden -or $game.title -ne 'New title' -or $game.collection -ne 'Action') {
        throw "Failed More edits in $library"
    }
    $filterX = $width - $pad - 300
    $anchor = $grid - 52
    $rowHeight = [Math]::Min(40.0, ($anchor - 20) / 8)
    Send-LumaClick $filterX ($anchor + 18)
    Send-LumaClick $filterX ($anchor - 10 - 2.5 * $rowHeight)
    Invoke-LumaRow 5
    $game = (Get-Content -Raw -LiteralPath $library | ConvertFrom-Json)[0]
    if ($game.hidden -or !$game.legacy -or $game.playMs -ne 12345 -or [IO.File]::ReadAllText($settings) -cne $prefs) {
        throw "Restore or preservation failed in $library"
    }
    Write-Output "Passed More edits, Hidden filter, restore and profile preservation in $dir"
} finally {
    if ($oldDpi) { [void][LumaManagement]::SetThreadDpiAwarenessContext($oldDpi) }
    if (!$proc.HasExited -and $hwnd -ne [IntPtr]::Zero) { [void][LumaManagement]::PostMessage($hwnd, 16, 0, 0) }
    if (!$proc.WaitForExit(5000)) { $proc.Kill() }
}

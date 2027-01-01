# Only dot-source this after upgrade.ps1 verified an empty Windows account.
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:LUMA_RUNNER -ne 'github-hosted') {
  throw 'Requires a disposable GitHub runner'
}
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;

public static class Removal {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)]
  static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr h, Callback callback, IntPtr data);
  delegate bool Callback(IntPtr h, IntPtr data);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)]
  static extern int GetWindowText(IntPtr h, StringBuilder text, int size);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr h, int id);
  [DllImport("user32.dll")] static extern IntPtr GetLastActivePopup(IntPtr h);
  [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr h, int m, int w, int l);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, int m, int w, int l);

  static IntPtr Child(IntPtr dialog, string label) {
    IntPtr result = IntPtr.Zero;
    EnumChildWindows(dialog, (h,_) => {
      var text = new StringBuilder(512);
      GetWindowText(h,text,text.Capacity);
      if (text.ToString()==label && IsWindowVisible(h)) result=h;
      return result==IntPtr.Zero;
    },IntPtr.Zero);
    return result;
  }
  public static IntPtr Options(bool remove) {
    IntPtr h=IntPtr.Zero;
    while ((h=FindWindowEx(IntPtr.Zero,h,"#32770",null))!=IntPtr.Zero) {
      var box=Child(h,"Also delete my Luma data");
      if(box==IntPtr.Zero) continue;
      if(SendMessage(box,0xf0,0,0)!=IntPtr.Zero) throw new Exception("Removal enabled by default");
      if(remove) {
        SendMessage(box,0xf5,0,0);
        if(SendMessage(box,0xf0,0,0).ToInt32()!=1) throw new Exception("Cannot select removal");
      }
      Submit(h);
      return h;
    }
    return IntPtr.Zero;
  }
  public static void Submit(IntPtr h) {
    if(GetDlgItem(h,1)==IntPtr.Zero || !PostMessage(h,0x111,1,0))
      throw new Exception("Cannot submit uninstall page");
  }
  public static bool Answer(IntPtr h, int id) {
    var dialog=GetLastActivePopup(h);
    if(dialog==h || dialog==IntPtr.Zero) return false;
    if(Child(dialog,"Permanently delete your Luma data and saved API key? This cannot be undone.")==IntPtr.Zero)
      return false;
    if(GetDlgItem(dialog,id)==IntPtr.Zero || !PostMessage(dialog,0x111,id,0))
      throw new Exception("Cannot answer removal prompt");
    return true;
  }
  [DllImport("advapi32.dll",CharSet=CharSet.Unicode,SetLastError=true)]
  static extern bool CredRead(string target,int type,int flags,out IntPtr cred);
  [DllImport("advapi32.dll")] static extern void CredFree(IntPtr cred);
  [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)]
  struct Credential {
    public uint Flags,Type;
    public string Target,Comment;
    public System.Runtime.InteropServices.ComTypes.FILETIME Time;
    public int Size;
    public IntPtr Blob;
    public uint Persist,Count;
    public IntPtr Attributes,Alias,User;
  }
  [DllImport("advapi32.dll",CharSet=CharSet.Unicode,SetLastError=true)]
  static extern bool CredWrite(ref Credential cred,int flags);
  public static void Seed() {
    const string sample = "synthetic-runner-fixture";
    var c=new Credential { Type=1, Target="Luma Launcher/SteamGridDB", Persist=2,
      Size=sample.Length, Blob=Marshal.StringToHGlobalAnsi(sample) };
    try {
      if(!CredWrite(ref c,0)) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
    } finally { Marshal.FreeHGlobal(c.Blob); }
  }
  public static bool HasKey() {
    IntPtr cred;
    if (CredRead("Luma Launcher/SteamGridDB",1,0,out cred)) { CredFree(cred); return true; }
    if (Marshal.GetLastWin32Error()!=1168) throw new Exception("Credential lookup failed");
    return false;
  }
}
'@

function Initialize-RemovalFixture {
  if ([Removal]::HasKey()) { throw 'Refusing to replace existing key' }
  [Removal]::Seed()
  if (![Removal]::HasKey()) { throw 'Could not create test key' }
  Copy-Item "$profilePath/games.json" "$profilePath/games.json.before-native-1.bak"
  Copy-Item "$profilePath/settings.json" "$profilePath/settings.json.before-s9.bak"
  $null = New-Item -ItemType Directory -Path "$profilePath/art/native","$profilePath/cache"
  Copy-Item $cover "$profilePath/art/native/cover.img"
  'synthetic artwork cache' | Set-Content "$profilePath/art/native/steamgrid.db"
  'synthetic journal' | Set-Content "$profilePath/art/native/steamgrid.db-wal"
  'fixture' | Set-Content "$profilePath/cache/discovery.db"
}

function Test-RemovalOptions {
  foreach ($delete in $false,$true) {
    Run-Installer $Native "/S /D=$target"
    ConfirmNative
    if (![Removal]::HasKey()) { throw 'Silent uninstall removed test key' }
    Start-Process -FilePath $uninstall -WindowStyle Normal
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
      Start-Sleep -Milliseconds 250
      if ($timer.Elapsed.TotalSeconds -gt 25) { throw 'Missing uninstall options' }
      $page = [Removal]::Options($delete)
    } until ($page -ne [IntPtr]::Zero)
    if ($delete) {
      foreach ($answer in 7,6) {
        while (![Removal]::Answer($page,$answer)) {
          Start-Sleep -Milliseconds 200
          if ($timer.Elapsed.TotalSeconds -gt 40) { throw 'Missing second confirmation' }
        }
        if ($answer -eq 7) {
          Start-Sleep -Milliseconds 700
          ConfirmNative
          Verify 'declined profile removal'
          if (![Removal]::HasKey()) { throw 'Declining removed the credential' }
          [Removal]::Submit($page)
        }
      }
    }
    while ((Test-Path $key) -or (Test-Path $exe) -or (Test-Path $uninstall) -or
           ($delete -and [Removal]::HasKey())) {
      Start-Sleep -Milliseconds 250
      if ($timer.Elapsed.TotalSeconds -gt 55) { throw 'Uninstall or credential removal timed out' }
    }
    if (!$delete) {
      Verify 'interactive uninstall with default keep'
      if (![Removal]::HasKey()) { throw 'Default uninstall removed the credential' }
    }
  }
  $remaining = @(Get-ChildItem $profilePath -File -Recurse -Force)
  if ($remaining.Count -ne 1 -or $remaining[0].FullName -ne "$updates\keep.txt" -or
      (Get-Content "$updates\keep.txt" -Raw) -ne 'unrelated' -or
      (Get-FileHash $gameFile).Hash -ne $gameHash -or (Get-Content $extra -Raw) -ne 'unrelated') {
    throw "Incorrect removal scope. Remaining profile files $($remaining.Name)"
  }
  Write-Output 'PASS confirmed removal of profile and saved credential, unrelated files intact'
}

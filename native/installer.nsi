Unicode true
RequestExecutionLevel user
!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh
!include nsDialogs.nsh

; electron-builder UUID v5 for io.github.eve2k.luma
!define GUID "ac17f462-0e10-5c7e-9f2b-558f1cc0aa62"
!define INSTALL "Software\${GUID}"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\${GUID}"
Name "Luma"
Caption "Luma ${VERSION} Setup"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\Luma"
InstallDirRegKey HKCU "${INSTALL}" "InstallLocation"
VIProductVersion "${NUMERIC_VERSION}.0"
VIAddVersionKey "ProductName" "Luma"
VIAddVersionKey "FileDescription" "Luma Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Luma contributors"
!define MUI_ICON "..\assets\branding\icon.ico"
!define MUI_UNICON "..\assets\branding\icon.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\Luma.exe"
UninstallCaption "Uninstall Luma"
Var DataCheckbox
Var DeleteProfile
Var CleanupError

Var Previous
Var ForceRun
Var Legacy
!define MUI_PAGE_CUSTOMFUNCTION_PRE ChooseDirectory
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
UninstPage custom un.Options un.ConfirmOptions
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function un.Options
  SetShellVarContext current
  StrCpy $DeleteProfile 0
  !insertmacro MUI_HEADER_TEXT "Uninstall Luma" "Choose what to keep on this PC."
  nsDialogs::Create 1018
  Pop $0
  StrCmp $0 error 0 +2
  Abort
  ${NSD_CreateLabel} 0 0 100% 26u "Luma will be removed from $INSTDIR. Your profile will be kept unless you select the option below."
  Pop $0
  ${NSD_CreateCheckbox} 0 34u 100% 14u "Also delete my Luma data"
  Pop $DataCheckbox
  ${NSD_Uncheck} $DataCheckbox
  ${NSD_CreateLabel} 10u 54u 95% 42u "Permanently remove your library, playtime, settings, backups, saved artwork, cache and SteamGridDB key for this Windows account."
  Pop $0
  ${NSD_CreateLabel} 10u 101u 95% 24u "Installed games and original artwork outside Luma will stay on this PC."
  Pop $0
  nsDialogs::Show
FunctionEnd

Function un.ConfirmOptions
  StrCpy $DeleteProfile 0
  ${NSD_GetState} $DataCheckbox $0
  ${If} $0 == ${BST_CHECKED}
    MessageBox MB_YESNO|MB_DEFBUTTON2|MB_ICONEXCLAMATION "Permanently delete your Luma data and saved API key? This cannot be undone." /SD IDNO IDYES confirmed
    Abort
    confirmed:
    StrCpy $DeleteProfile 1
  ${EndIf}
FunctionEnd

; Check every parent before deleting files. Never recurse through user directories.
!macro CheckProfileDir suffix
  System::Call 'kernel32::GetFileAttributesW(w "$APPDATA\Luma${suffix}") i.r0 ?e'
  Pop $1
  ${If} $0 == -1
    ${If} $1 != 2
    ${AndIf} $1 != 3
      Goto unsafeProfile
    ${EndIf}
  ${Else}
    IntOp $0 $0 & 0x410
    IntCmp $0 0x10 +1 unsafeProfile unsafeProfile
  ${EndIf}
!macroend

!macro DeleteArt folder
  Delete "$APPDATA\Luma\art\${folder}\*.img"
  Delete "$APPDATA\Luma\art\${folder}\*.png"
  Delete "$APPDATA\Luma\art\${folder}\*.jpg"
  Delete "$APPDATA\Luma\art\${folder}\*.jpeg"
  Delete "$APPDATA\Luma\art\${folder}\*.webp"
!macroend

Function un.RemoveProfile
  StrCmp $APPDATA "" unsafeProfile
  !insertmacro CheckProfileDir ""
  !insertmacro CheckProfileDir "\art"
  !insertmacro CheckProfileDir "\art\custom"
  !insertmacro CheckProfileDir "\art\native"
  !insertmacro CheckProfileDir "\cache"
  !insertmacro CheckProfileDir "\updates"
  ClearErrors
  Delete "$APPDATA\Luma\games.json"
  Delete "$APPDATA\Luma\games.json.before-native-*.bak"
  Delete "$APPDATA\Luma\games.json.native-*.tmp"
  Delete "$APPDATA\Luma\settings.json"
  Delete "$APPDATA\Luma\settings.json.before-s9.bak"
  Delete "$APPDATA\Luma\settings-*.tmp"
  Delete "$APPDATA\Luma\cache\discovery.db"
  Delete "$APPDATA\Luma\cache\discovery.db-*"
  Delete "$APPDATA\Luma\updates\Luma-Setup.exe"
  Delete "$APPDATA\Luma\updates\Luma-Setup.exe.part"
  Delete "$APPDATA\Luma\art\native\*.part"
  Delete "$APPDATA\Luma\art\native\steamgrid.db"
  Delete "$APPDATA\Luma\art\native\steamgrid.db-*"
  !insertmacro DeleteArt custom
  !insertmacro DeleteArt native
  IfErrors 0 +2
  StrCpy $CleanupError 1
  System::Call 'advapi32::CredDeleteW(w "Luma Launcher/SteamGridDB", i 1, i 0) i.r0 ?e'
  Pop $1
  ${If} $0 == 0
  ${AndIf} $1 != 1168
    StrCpy $CleanupError 1
  ${EndIf}
  RMDir "$APPDATA\Luma\art\custom"
  RMDir "$APPDATA\Luma\art\native"
  RMDir "$APPDATA\Luma\art"
  RMDir "$APPDATA\Luma\cache"
  RMDir "$APPDATA\Luma\updates"
  RMDir "$APPDATA\Luma"
  ClearErrors
  StrCmp $CleanupError 1 unsafeProfile
  Return
  unsafeProfile:
  SetErrorLevel 3
  MessageBox MB_OK|MB_ICONEXCLAMATION "Luma was uninstalled, but some data could not be removed. Check your Luma profile and Windows Credential Manager." /SD IDOK
FunctionEnd

Function .onInit
  SetShellVarContext current
  ReadRegStr $Previous HKCU "${INSTALL}" "InstallLocation"
  ${GetParameters} $0
  ${GetOptions} $0 "--force-run" $1
  ${IfNot} ${Errors}
    StrCpy $ForceRun 1
  ${EndIf}
  ${GetOptions} $0 "--updated" $1
  ${IfNot} ${Errors}
    ${If} $Previous == ""
      SetErrorLevel 2
      Abort
    ${EndIf}
    SetSilent silent
  ${EndIf}
  ${If} $Previous != ""
    StrCpy $INSTDIR $Previous
  ${EndIf}
FunctionEnd

Function ChooseDirectory
  ${If} $Previous != ""
    Abort
  ${EndIf}
FunctionEnd

!macro RemoveElectron
  Delete "$INSTDIR\uninstallerIcon.ico"
  Delete "$INSTDIR\resources\app.asar"
  Delete "$INSTDIR\resources\app-update.yml"
  Delete "$INSTDIR\resources\elevate.exe"
  Delete "$INSTDIR\locales\en-US.pak"
  Delete "$INSTDIR\locales\vi.pak"
  RMDir "$INSTDIR\resources"
  RMDir "$INSTDIR\locales"
  Delete "$INSTDIR\chrome_100_percent.pak"
  Delete "$INSTDIR\chrome_200_percent.pak"
  Delete "$INSTDIR\d3dcompiler_47.dll"
  Delete "$INSTDIR\dxcompiler.dll"
  Delete "$INSTDIR\electron_wer.dll"
  Delete "$INSTDIR\ffmpeg.dll"
  Delete "$INSTDIR\icudtl.dat"
  Delete "$INSTDIR\LICENSE.electron.txt"
  Delete "$INSTDIR\LICENSES.chromium.html"
  Delete "$INSTDIR\resources.pak"
  Delete "$INSTDIR\snapshot_blob.bin"
  Delete "$INSTDIR\v8_context_snapshot.bin"
  Delete "$INSTDIR\vk_swiftshader_icd.json"
  Delete "$INSTDIR\vk_swiftshader.dll"
  Delete "$INSTDIR\vulkan-1.dll"
!macroend

Section "Luma"
  SetOutPath "$INSTDIR"
  ${If} $Previous == ""
    IfFileExists "$INSTDIR\Luma.exe" failed
    IfFileExists "$INSTDIR\Uninstall Luma.exe" failed
  ${Else}
    IfFileExists "$INSTDIR\resources\app.asar" 0 +2
    StrCpy $Legacy 1
  ${EndIf}
  ; Stage both files on the same volume before replacing the existing install.
  IfFileExists "$INSTDIR\Luma.exe.old" failed
  IfFileExists "$INSTDIR\Uninstall Luma.exe.old" failed
  IfFileExists "$INSTDIR\Luma.exe.new" failed
  IfFileExists "$INSTDIR\Uninstall Luma.exe.new" failed
  ClearErrors
  File /oname=Luma.exe.new "${BINARY}"
  IfErrors cleanup
  WriteUninstaller "$INSTDIR\Uninstall Luma.exe.new"
  IfErrors cleanup
  IfFileExists "$INSTDIR\Luma.exe" 0 appReady
  ; The updater exits after spawning Setup. Wait for Windows to release its image.
  StrCpy $0 50
  waitForExit:
    ClearErrors
    ; A running image can be renamed on Windows. Require exclusive access first.
    System::Call 'kernel32::CreateFileW(w "$INSTDIR\Luma.exe", i 0xC0000000, i 0, p 0, i 3, i 0, p 0) p.r1'
    StrCmp $1 -1 retry
    System::Call 'kernel32::CloseHandle(p r1)'
    Rename "$INSTDIR\Luma.exe" "$INSTDIR\Luma.exe.old"
    IfErrors 0 appReady
  retry:
    Sleep 100
    IntOp $0 $0 - 1
    IntCmp $0 0 cleanup waitForExit waitForExit
  appReady:
  IfFileExists "$INSTDIR\Uninstall Luma.exe" 0 uninstallerReady
  Rename "$INSTDIR\Uninstall Luma.exe" "$INSTDIR\Uninstall Luma.exe.old"
  IfErrors restoreApp
  uninstallerReady:
  Rename "$INSTDIR\Luma.exe.new" "$INSTDIR\Luma.exe"
  IfErrors restoreUninstaller
  Rename "$INSTDIR\Uninstall Luma.exe.new" "$INSTDIR\Uninstall Luma.exe"
  IfErrors rollback
  Delete "$INSTDIR\Luma.exe.old"
  Delete "$INSTDIR\Uninstall Luma.exe.old"
  ${If} $Legacy == 1
    !insertmacro RemoveElectron
  ${EndIf}

  WriteRegStr HKCU "${INSTALL}" "InstallLocation" "$INSTDIR"
  ; Only a fresh installation with no profile can offer automatic onboarding.
  DeleteRegValue HKCU "${INSTALL}" "InitialSetup"
  ${If} $Previous == ""
  ${AndIfNot} ${FileExists} "$APPDATA\Luma\games.json"
  ${AndIfNot} ${FileExists} "$APPDATA\Luma\settings.json"
    WriteRegDWORD HKCU "${INSTALL}" "InitialSetup" 1
  ${EndIf}
  WriteRegStr HKCU "${INSTALL}" "ShortcutName" "Luma"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Luma ${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\Luma.exe,0"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall Luma.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\Uninstall Luma.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  CreateShortCut "$SMPROGRAMS\Luma.lnk" "$INSTDIR\Luma.exe"
  ${If} $Previous == ""
  ${OrIf} ${FileExists} "$DESKTOP\Luma.lnk"
    CreateShortCut "$DESKTOP\Luma.lnk" "$INSTDIR\Luma.exe"
  ${EndIf}
  ${If} $ForceRun == 1
    Exec '"$INSTDIR\Luma.exe" --updated'
  ${EndIf}
  Return

  rollback:
    Delete "$INSTDIR\Luma.exe"
  restoreUninstaller:
    Rename "$INSTDIR\Uninstall Luma.exe.old" "$INSTDIR\Uninstall Luma.exe"
  restoreApp:
    Rename "$INSTDIR\Luma.exe.old" "$INSTDIR\Luma.exe"
  cleanup:
    Delete "$INSTDIR\Luma.exe.new"
    Delete "$INSTDIR\Uninstall Luma.exe.new"
  failed:
    SetErrorLevel 2
    MessageBox MB_OK|MB_ICONSTOP "Setup could not replace Luma. Close Luma and try again." /SD IDOK
    Abort
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  ClearErrors
  Delete "$INSTDIR\Luma.exe"
  ${If} ${Errors}
    SetErrorLevel 2
    MessageBox MB_OK|MB_ICONSTOP "Close Luma before uninstalling." /SD IDOK
    Abort
  ${EndIf}
  Delete "$INSTDIR\Uninstall Luma.exe"
  Delete "$SMPROGRAMS\Luma.lnk"
  Delete "$DESKTOP\Luma.lnk"
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Luma"
  ${If} $0 == '"$INSTDIR\Luma.exe"'
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Luma"
  ${EndIf}
  DeleteRegKey HKCU "${UNINSTALL}"
  DeleteRegKey HKCU "${INSTALL}"
  RMDir "$INSTDIR"
  IfSilent done
  StrCmp $DeleteProfile 1 0 done
  Call un.RemoveProfile
  done:
SectionEnd

Unicode true
RequestExecutionLevel user
!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh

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
!define MUI_UNCONFIRMPAGE_TEXT_TOP "Your library, settings, artwork and playtime will stay in your Luma profile."

Var Previous
Var ForceRun
Var Legacy
!define MUI_PAGE_CUSTOMFUNCTION_PRE ChooseDirectory
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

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
SectionEnd

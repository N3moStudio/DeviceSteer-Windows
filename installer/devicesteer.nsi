; Build with scripts/build-installer.py. The NSIS wizard runs through Windows
; emulation. The installed viewer and decoder are native ARM64 binaries.
Unicode true
RequestExecutionLevel user
ManifestDPIAware true
CRCCheck force
AllowSkipFiles off
SetCompressor zlib
!include "MUI2.nsh"
!include "x64.nsh"

!define APP "devicesteer-native.exe"
!define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\DeviceSteerNative"
!define VERSION "Preview ${PREVIEW}"
Name "DeviceSteer ${VERSION}"
OutFile "DeviceSteer-Preview${PREVIEW}-Setup-${ARCH}.exe"
BrandingText "DeviceSteer   /   Windows ${ARCH}"
VIProductVersion "1.0.${PREVIEW}.0"
VIAddVersionKey "ProductName" "DeviceSteer"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "DeviceSteer ${VERSION} Setup"
VIAddVersionKey "FileVersion" "1.0.${PREVIEW}.0"
VIAddVersionKey "LegalCopyright" "DeviceSteer contributors"

!define MUI_ICON "DeviceSteer.ico"
!define MUI_UNICON "DeviceSteer.ico"
!define MUI_WELCOMEPAGE_TITLE "DeviceSteer ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "Close DeviceSteer before continuing.$\r$\n$\r$\nSetup installs or updates DeviceSteer for your Windows account and adds it to Start.$\r$\n$\r$\nYour phone pairings and settings stay on this PC."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP}"
!define MUI_FINISHPAGE_RUN_TEXT "Open DeviceSteer"
!define MUI_FINISHPAGE_TEXT "You can open DeviceSteer from Start.$\r$\n$\r$\nTo update it, close the app and run the next version of Setup."
!insertmacro MUI_PAGE_FINISH
!define MUI_UNCONFIRMPAGE_TEXT_TOP "Close DeviceSteer first. Uninstall removes the app and its Start shortcut. Your phone pairings and settings stay on this PC."
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

!macro CurrentUser
  SetShellVarContext current
  SetRegView 64
  ; Keep the location stable across updates, independent of command-line
  ; directory overrides. Never install into the viewer's state directory.
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\DeviceSteer"
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\DeviceSteerNativeSetup") p.r0 ?e'
  Pop $1
  ${If} $1 = 183
    MessageBox MB_OK|MB_ICONINFORMATION "Another DeviceSteer setup is running. Finish it first." /SD IDOK
    Abort
  ${EndIf}
!macroend

Function .onInit
  !if "${ARCH}" == "ARM64"
    ${IfNot} ${IsNativeARM64}
  !else if "${ARCH}" == "x64"
    ${IfNot} ${IsNativeAMD64}
  !else
    !error "Unsupported Windows architecture"
  !endif
    MessageBox MB_OK|MB_ICONSTOP "This version of DeviceSteer requires Windows on ${ARCH}." /SD IDOK
    Abort
  ${EndIf}
  !insertmacro CurrentUser
FunctionEnd

Function un.onInit
  !insertmacro CurrentUser
FunctionEnd

; Probe the installed binaries before modifying either. OPEN_EXISTING with
; write access fails on a running image without truncating the file.
!macro RequireClosed filename
  ${If} ${FileExists} "$INSTDIR\${filename}"
    ${Do}
      System::Call 'kernel32::CreateFileW(w "$INSTDIR\${filename}", i 0x40000000, i 0, p 0, i 3, i 0, p 0) p.r0'
      ${If} $0 != -1
        System::Call 'kernel32::CloseHandle(p r0)'
        ${ExitDo}
      ${EndIf}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Setup cannot change ${filename}. Close DeviceSteer and choose Retry." /SD IDCANCEL IDRETRY +2
      Abort
    ${Loop}
  ${EndIf}
!macroend

Section "DeviceSteer"
  !insertmacro RequireClosed "${APP}"
  !insertmacro RequireClosed "DeviceSteerHEVC.dll"
  SetOutPath "$INSTDIR"
  SetOverwrite on
  File /r "payload\*"
  SetOutPath "$INSTDIR"
  ClearErrors
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\DeviceSteer.lnk" "$INSTDIR\${APP}" "" "$INSTDIR\${APP}" 0
  WriteRegStr HKCU "${ARP}" "DisplayName" "DeviceSteer"
  WriteRegStr HKCU "${ARP}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${ARP}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${ARP}" "DisplayIcon" '"$INSTDIR\${APP}",0'
  WriteRegStr HKCU "${ARP}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${ARP}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${ARP}" "EstimatedSize" ${KIB}
  WriteRegDWORD HKCU "${ARP}" "NoModify" 1
  WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
  IfErrors 0 +2
    Abort "Setup could not register DeviceSteer. Close the app and run Setup again."
SectionEnd

Section "Uninstall"
  !insertmacro RequireClosed "${APP}"
  !insertmacro RequireClosed "DeviceSteerHEVC.dll"
  SetOutPath "$TEMP"
  ; Exact filenames from the bundled ZIP. Leave any user-added files intact.
  ClearErrors
  !include "remove.nsh"
  IfErrors 0 +2
    Abort "Setup could not remove all app files. Close DeviceSteer and try again."
  Delete "$SMPROGRAMS\DeviceSteer.lnk"
  Delete "$INSTDIR\Uninstall.exe"
  DeleteRegKey HKCU "${ARP}"
  RMDir "$INSTDIR\Licenses"
  RMDir "$INSTDIR"
SectionEnd

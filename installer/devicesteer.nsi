; Build with scripts/build-installer.py. The NSIS wizard runs through Windows
; emulation. The viewer and decoder match the selected architecture.
Unicode true
RequestExecutionLevel user
!ifdef SIGN_UNINSTALLER
  !uninstfinalize 'python -I sign_uninstaller.py "%1"' = 0
!endif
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
VIAddVersionKey "OriginalFilename" "DeviceSteer-Preview${PREVIEW}-Setup-${ARCH}.exe"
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
  ${If} $0 = 0
  ${OrIf} $1 = 183
    MessageBox MB_OK|MB_ICONINFORMATION "Setup could not get exclusive access. Close other copies of DeviceSteer Setup and try again." /SD IDOK
    Abort
  ${EndIf}
  ; Protect a newer installation from a stale installer or uninstaller.
  ReadRegStr $0 HKCU "${ARP}" "DisplayVersion"
  StrCpy $1 "$0" 8
  StrCpy $2 "$0" "" 8
  ${If} $1 == "Preview "
  ${AndIf} $2 > ${PREVIEW}
    MessageBox MB_OK|MB_ICONSTOP "A newer version is installed. Use Installed apps in Windows Settings to remove that version first." /SD IDOK
    Abort
  ${EndIf}
  ClearErrors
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

; Avoid following a redirected app directory or file during install or removal.
!macro RejectRedirect path
  System::Call 'kernel32::GetFileAttributesW(w "${path}") i.r0'
  ${If} $0 != -1
    IntOp $1 $0 & 0x400
    ${If} $1 != 0
      MessageBox MB_OK|MB_ICONSTOP "Setup stopped because a DeviceSteer file or folder is a link. Check ${path}." /SD IDOK
      Abort
    ${EndIf}
  ${EndIf}
!macroend

!macro CheckDirectory path
  !insertmacro RejectRedirect "${path}"
  ${If} $0 != -1
    IntOp $1 $0 & 0x10
    ${If} $1 = 0
      MessageBox MB_OK|MB_ICONSTOP "Setup expected a folder at ${path}. Move the existing file to a safe location first." /SD IDOK
      Abort
    ${EndIf}
  ${EndIf}
!macroend

; Probe all installed files before changing any of them. OPEN_EXISTING with
; write access fails on a running image without truncating the file.
!macro RequireClosed path
  !insertmacro RejectRedirect "${path}"
  ${If} ${FileExists} "${path}"
    ${If} $3 != "$INSTDIR"
      MessageBox MB_OK|MB_ICONSTOP "An existing file is outside a registered DeviceSteer installation. Move ${path} to a safe location first." /SD IDOK
      Abort
    ${EndIf}
    ${Do}
      System::Call 'kernel32::CreateFileW(w "${path}", i 0x40000000, i 0, p 0, i 3, i 0, p 0) p.r0'
      ${If} $0 != -1
        System::Call 'kernel32::CloseHandle(p r0)'
        ${ExitDo}
      ${EndIf}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Setup cannot change ${path}. Close DeviceSteer and choose Retry." /SD IDCANCEL IDRETRY +2
      Abort
    ${Loop}
  ${EndIf}
!macroend

!macro Preflight
  ReadRegStr $3 HKCU "${ARP}" "InstallLocation"
  !insertmacro CheckDirectory "$LOCALAPPDATA\Programs"
  !insertmacro CheckDirectory "$INSTDIR"
  !insertmacro CheckDirectory "$INSTDIR\Licenses"
  !insertmacro RequireClosed "$SMPROGRAMS\DeviceSteer.lnk"
  !include "preflight.nsh"
  !insertmacro RequireClosed "$INSTDIR\Uninstall.exe"
  ClearErrors
!macroend

Section "DeviceSteer"
  !insertmacro Preflight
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
  !insertmacro Preflight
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

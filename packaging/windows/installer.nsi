; Installer for Windows, made with NSIS 3 (also on a Mac or Linux):
;   makensis -DVERSION=0.1.4 -DDIST=<folder with the .exe files> installer.nsi
; Installs for the current user only, so Windows asks for no password.
; It holds no files of Emergency 4 itself: that game must be there already.

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma

!ifndef VERSION
  !error "Say which version: -DVERSION=x.y.z"
!endif
!ifndef DIST
  !error "Say where the program is: -DDIST=folder"
!endif
!ifndef OUT
  !define OUT "OpenEmergency-setup.exe"
!endif

!include "MUI2.nsh"
!include "FileFunc.nsh"

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenEmergency"

Name "OpenEmergency"
OutFile "${OUT}"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\OpenEmergency"
; an update goes where it was
InstallDirRegKey HKCU "Software\OpenEmergency" "Folder"
BrandingText "OpenEmergency ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "OpenEmergency"
VIAddVersionKey "FileDescription" "OpenEmergency setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "The OpenEmergency contributors"

!define MUI_ICON "..\..\crates\openemergency\assets\icon.ico"
!define MUI_UNICON "..\..\crates\openemergency\assets\icon.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\OpenEmergency.exe"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "..\..\LICENSE"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Dutch"
!insertmacro MUI_LANGUAGE "German"

LangString DESKTOP ${LANG_ENGLISH} "Shortcut on the desktop"
LangString DESKTOP ${LANG_DUTCH} "Snelkoppeling op het bureaublad"
LangString DESKTOP ${LANG_GERMAN} "Verknüpfung auf dem Desktop"

Section "OpenEmergency"
  SectionIn RO
  SetOutPath "$INSTDIR"
  File "${DIST}/OpenEmergency.exe"
  File "${DIST}/oe.exe"
  File "${DIST}/README.md"
  File "${DIST}/LICENSE"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\OpenEmergency.lnk" "$INSTDIR\OpenEmergency.exe"

  WriteRegStr HKCU "Software\OpenEmergency" "Folder" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "OpenEmergency"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\OpenEmergency.exe"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "OpenEmergency"
  WriteRegStr HKCU "${UNINSTALL}" "URLInfoAbout" "https://github.com/TegelBus/OpenEmergency"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" "$0"
SectionEnd

Section "$(DESKTOP)"
  CreateShortcut "$DESKTOP\OpenEmergency.lnk" "$INSTDIR\OpenEmergency.exe"
SectionEnd

; Only what the installer put there: saved games and settings stay.
Section "Uninstall"
  Delete "$INSTDIR\OpenEmergency.exe"
  Delete "$INSTDIR\oe.exe"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\OpenEmergency.lnk"
  Delete "$DESKTOP\OpenEmergency.lnk"
  DeleteRegKey HKCU "${UNINSTALL}"
  DeleteRegKey HKCU "Software\OpenEmergency"
SectionEnd

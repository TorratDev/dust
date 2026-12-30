; Optional NSIS installer template for Dust Blood UI (Windows x86_64).
; Build the portable package first, then from experiments/blood-dust:
;   makensis /DVERSION=0.1.0 platform\windows\installer.nsi
; Optional defines:
;   /DSOURCE_DIR=path\to\staged\dir  (default: dist\dust-blood-ui-<ver>-windows-x86_64)
;   /DOUTPUT_DIR=path\to\out          (default: .)
;   /DICON=path\to\app.ico            (optional installer/uninstaller icon)
; Requires NSIS 3 (Unicode).

!ifndef VERSION
  !define VERSION "0.1.0"
!endif
!ifndef SOURCE_DIR
  !define SOURCE_DIR "dist\dust-blood-ui-${VERSION}-windows-x86_64"
!endif
!ifndef OUTPUT_DIR
  !define OUTPUT_DIR "."
!endif

!ifndef APP_NAME
  !define APP_NAME "Dust Blood UI"
!endif
!ifndef APP_EXE
  !define APP_EXE "dust-desktop-ui.exe"
!endif
!ifndef INSTALL_DIR
  !define INSTALL_DIR "$PROGRAMFILES64\Dust Blood UI"
!endif

Name "${APP_NAME} ${VERSION}"
OutFile "${OUTPUT_DIR}\dust-blood-ui-${VERSION}-windows-x86_64-setup.exe"
InstallDir "${INSTALL_DIR}"
InstallDirRegKey HKLM "Software\Dust Blood UI" "InstallDir"
RequestExecutionLevel admin
Unicode True
SetCompressor /SOLID lzma

!ifdef ICON
  Icon "${ICON}"
  UninstallIcon "${ICON}"
!endif

Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section "Dust Blood UI (required)"
  SetShellVarContext all
  SetOutPath "$INSTDIR"
  File "${SOURCE_DIR}\${APP_EXE}"
  File "${SOURCE_DIR}\README.md"
  File "${SOURCE_DIR}\LICENSE"
  File "${SOURCE_DIR}\THIRD-PARTY-NOTICES.md"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateDirectory "$SMPROGRAMS\Dust Blood UI"
  CreateShortCut "$SMPROGRAMS\Dust Blood UI\Dust Blood UI.lnk" "$INSTDIR\${APP_EXE}"
  CreateShortCut "$SMPROGRAMS\Dust Blood UI\Uninstall.lnk" "$INSTDIR\uninstall.exe"
  CreateShortCut "$DESKTOP\Dust Blood UI.lnk" "$INSTDIR\${APP_EXE}"

  WriteRegStr HKLM "Software\Dust Blood UI" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Dust Blood UI" "DisplayName" "${APP_NAME}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Dust Blood UI" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Dust Blood UI" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Dust Blood UI" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Dust Blood UI" "DisplayIcon" "$INSTDIR\${APP_EXE},0"
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Dust Blood UI" "NoModify" 1
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Dust Blood UI" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetShellVarContext all
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.md"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\Dust Blood UI\Dust Blood UI.lnk"
  Delete "$SMPROGRAMS\Dust Blood UI\Uninstall.lnk"
  RMDir "$SMPROGRAMS\Dust Blood UI"
  Delete "$DESKTOP\Dust Blood UI.lnk"

  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Dust Blood UI"
  DeleteRegKey HKLM "Software\Dust Blood UI"
SectionEnd

; Optional .nds file association (not enabled by default so the installer
; never overwrites an existing handler). The CLI accepts --rom <path>:
;   WriteRegStr HKCR ".nds\OpenWithProgids" "DustBloodUI.nds" ""
;   WriteRegStr HKCR "DustBloodUI.nds" "" "Nintendo DS ROM"
;   WriteRegStr HKCR "DustBloodUI.nds\DefaultIcon" "" "$INSTDIR\${APP_EXE},0"
;   WriteRegStr HKCR "DustBloodUI.nds\shell\open\command" "" '"$INSTDIR\${APP_EXE}" --rom "%1"'
; Add matching DeleteRegKey/DeleteRegValue lines to the Uninstall section.

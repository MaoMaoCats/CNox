Unicode True
Name "CNox"
!ifndef CNOX_BINARY
    !define CNOX_BINARY "../target/release/cnox-windows.exe"
!endif
!ifndef CNOX_INSTALLER
    !define CNOX_INSTALLER "../artifacts/windows/CNox-Setup.exe"
!endif
OutFile "${CNOX_INSTALLER}"
InstallDir "$LOCALAPPDATA\CNox\Programs"
RequestExecutionLevel user
Page components
Page instfiles

Section "CNox"
    SetOutPath "$INSTDIR"
    File /oname=cnox-windows.exe "${CNOX_BINARY}"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    CreateDirectory "$SMPROGRAMS\CNox"
    CreateShortcut "$SMPROGRAMS\CNox\CNox.lnk" "$INSTDIR\cnox-windows.exe"
    CreateShortcut "$SMPROGRAMS\CNox\CNox Receiver.lnk" "$INSTDIR\cnox-windows.exe" "listen" "" 0 SW_SHOWMINIMIZED
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\CNox" "DisplayName" "CNox"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\CNox" "UninstallString" '"$INSTDIR\Uninstall.exe"'
SectionEnd

Section /o "Start receiver at sign-in"
    CreateShortcut "$SMSTARTUP\CNox Receiver.lnk" "$INSTDIR\cnox-windows.exe" "listen" "" 0 SW_SHOWMINIMIZED
SectionEnd

Section "Uninstall"
    Delete "$SMSTARTUP\CNox Receiver.lnk"
    Delete "$SMPROGRAMS\CNox\CNox.lnk"
    Delete "$SMPROGRAMS\CNox\CNox Receiver.lnk"
    RMDir "$SMPROGRAMS\CNox"
    Delete "$INSTDIR\cnox-windows.exe"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\CNox"
SectionEnd

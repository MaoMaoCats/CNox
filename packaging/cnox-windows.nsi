Unicode True
Name "CNox"
OutFile "../artifacts/windows/CNox-Setup.exe"
InstallDir "$LOCALAPPDATA\CNox\Programs"
RequestExecutionLevel user

Section "CNox"
    SetOutPath "$INSTDIR"
    File "../target/release/cnox-windows.exe"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    CreateDirectory "$SMPROGRAMS\CNox"
    CreateShortcut "$SMPROGRAMS\CNox\CNox Receiver.lnk" "$INSTDIR\cnox-windows.exe" "listen"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\CNox" "DisplayName" "CNox"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\CNox" "UninstallString" '"$INSTDIR\Uninstall.exe"'
SectionEnd

Section "Uninstall"
    Delete "$SMPROGRAMS\CNox\CNox Receiver.lnk"
    RMDir "$SMPROGRAMS\CNox"
    Delete "$INSTDIR\cnox-windows.exe"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\CNox"
SectionEnd

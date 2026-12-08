Unicode True
Name "Campfire"
OutFile "dist\Campfire-${VERSION}-windows-x64.exe"
InstallDir "$LOCALAPPDATA\Campfire"
RequestExecutionLevel user
Icon "assets\Campfire.ico"
UninstallIcon "assets\Campfire.ico"

Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section
  SetOutPath "$INSTDIR"
  File "target\release\campfire-desktop.exe"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Campfire.lnk" "$INSTDIR\campfire-desktop.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Campfire" "DisplayName" "Campfire"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Campfire" "DisplayIcon" "$INSTDIR\campfire-desktop.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Campfire" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Campfire" "UninstallString" '"$INSTDIR\Uninstall.exe"'
SectionEnd

Section "Uninstall"
  Delete "$SMPROGRAMS\Campfire.lnk"
  Delete "$INSTDIR\campfire-desktop.exe"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Campfire"
SectionEnd

; The Windows setup, made with NSIS:
;   makensis /DVERSION=0.10.0 /DDIST=<what build.sh made> /DOUT=<setup.exe> installer.nsi
; It installs for the person who runs it, with no administrator. Removing the app removes the files this setup put there
; and nothing else, and asks whether the saves and settings go too. Silently (/S) they stay, unless /RemoveData is given. Setting
; up a newer version never asks and never removes them.
Unicode true
!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh

!define NAME "WittyPlay"
!define EXE "wittyplay-app.exe"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"
!define CLASS "WittyPlay.Game"

Name "${NAME}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\${NAME}"
InstallDirRegKey HKCU "Software\${NAME}" "Folder"
RequestExecutionLevel user
SetCompressor /SOLID lzma
!define MUI_ICON "..\icons\icon.ico"
!define MUI_UNICON "..\icons\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"

!insertmacro MUI_PAGE_LICENSE "..\..\LICENSE"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Stops when the app is open: its files can't be replaced then.
!macro NotRunning un
Function ${un}NotRunning
  again:
  IfFileExists "$INSTDIR\${EXE}" 0 done
  ClearErrors
  FileOpen $0 "$INSTDIR\${EXE}" a
  ${If} ${Errors}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${NAME} is open. Quit it, then try again." /SD IDCANCEL IDRETRY again
    SetErrorLevel 2
    Abort "${NAME} is open. Nothing was changed."
  ${EndIf}
  FileClose $0
  done:
FunctionEnd
!macroend
!insertmacro NotRunning ""
!insertmacro NotRunning "un."

!macro Opens ENDING
  WriteRegStr HKCU "Software\Classes\.${ENDING}\OpenWithProgids" "${CLASS}" ""
  WriteRegStr HKCU "Software\${NAME}\Capabilities\FileAssociations" ".${ENDING}" "${CLASS}"
!macroend
!macro OpensNoMore ENDING
  DeleteRegValue HKCU "Software\Classes\.${ENDING}\OpenWithProgids" "${CLASS}"
!macroend
!macro EveryEnding DO
  !insertmacro ${DO} nes
  !insertmacro ${DO} sfc
  !insertmacro ${DO} smc
  !insertmacro ${DO} gb
  !insertmacro ${DO} gbc
  !insertmacro ${DO} gba
  !insertmacro ${DO} n64
  !insertmacro ${DO} z64
  !insertmacro ${DO} v64
  !insertmacro ${DO} nds
  !insertmacro ${DO} 3ds
  !insertmacro ${DO} gen
  !insertmacro ${DO} smd
  !insertmacro ${DO} sms
  !insertmacro ${DO} gg
  !insertmacro ${DO} pce
  !insertmacro ${DO} ngp
  !insertmacro ${DO} ngpc
  !insertmacro ${DO} ws
  !insertmacro ${DO} wsc
  !insertmacro ${DO} lnx
  !insertmacro ${DO} a26
  !insertmacro ${DO} a78
  !insertmacro ${DO} vb
  !insertmacro ${DO} chd
  !insertmacro ${DO} cue
  !insertmacro ${DO} rvz
  !insertmacro ${DO} cso
!macroend

Section
  Call NotRunning
  SetOutPath "$INSTDIR"
  File "${DIST}\${EXE}"
  File "${DIST}\LICENSE"
  File "${DIST}\NOTICE"
  File "..\icons\icon.ico"
  ; The module of an older version go first, so that none of its files stay behind.
  RMDir /r "$INSTDIR\modules"
  RMDir /r "$INSTDIR\credits"
  File /r "${DIST}\modules"
  File /r "${DIST}\credits"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${EXE}" "" "$INSTDIR\icon.ico"

  ; Offered under "Open with"; what opens these files now stays as it is.
  WriteRegStr HKCU "Software\Classes\${CLASS}" "" "Game"
  WriteRegStr HKCU "Software\Classes\${CLASS}\DefaultIcon" "" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "Software\Classes\${CLASS}\shell\open\command" "" '"$INSTDIR\${EXE}" "%1"'
  WriteRegStr HKCU "Software\${NAME}\Capabilities" "ApplicationName" "${NAME}"
  WriteRegStr HKCU "Software\${NAME}\Capabilities" "ApplicationDescription" "Play your own games on your own computer"
  WriteRegStr HKCU "Software\RegisteredApplications" "${NAME}" "Software\${NAME}\Capabilities"
  !insertmacro EveryEnding Opens

  WriteRegStr HKCU "Software\${NAME}" "Folder" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "WittyWilla"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd

Section "Uninstall"
  Call un.NotRunning
  ; Only what the setup put there, by name: a folder someone chose may hold other things.
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\icon.ico"
  RMDir /r "$INSTDIR\modules"
  RMDir /r "$INSTDIR\credits"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\NOTICE"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  !insertmacro EveryEnding OpensNoMore
  DeleteRegKey HKCU "Software\Classes\${CLASS}"
  DeleteRegValue HKCU "Software\RegisteredApplications" "${NAME}"
  DeleteRegKey HKCU "Software\${NAME}"
  DeleteRegKey HKCU "${UNINSTALL}"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'

  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/RemoveData" $1
  ${IfNot} ${Errors}
    Goto data
  ${EndIf}
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 \
    "Remove your saves, screenshots, installed cores and settings too? This cannot be undone.$\r$\n$\r$\nThey are in $APPDATA\${NAME}. Your games are not touched." \
    /SD IDNO IDYES data
  Goto kept
  data:
  RMDir /r "$APPDATA\${NAME}"
  kept:
SectionEnd

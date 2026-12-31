; Runs inside the installer Tauri generates, which already has administrator rights.
!include WinVer.nsh

; Files in the adb folder stay locked while its server runs. The window goes first, or it would start
; the server again at once.
!macro FREE_ADB
  !insertmacro CheckIfAppIsRunning "$INSTDIR\vioptra-app.exe" "${PRODUCTNAME}"
  nsExec::Exec '"$INSTDIR\vioptra-app.exe" --release-adb'
  Pop $0
!macroend

!macro NSIS_HOOK_PREINSTALL
  ${IfNot} ${AtLeastBuild} 22000
    MessageBox MB_ICONSTOP "Vioptra needs Windows 11. / Vioptra 需要 Windows 11。" /SD IDOK
    Abort
  ${EndIf}
  ${If} ${FileExists} "$INSTDIR\vioptra-app.exe"
    !insertmacro FREE_ADB
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  nsExec::Exec '"$INSTDIR\vioptra-app.exe" --install'
  Pop $0
  ${If} $0 != 0
    MessageBox MB_ICONEXCLAMATION "The camera could not be registered. Open Vioptra and press Install. / 無法登記攝影機，請開啟 Vioptra 後按「安裝」。" /SD IDOK
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro FREE_ADB
  nsExec::Exec '"$INSTDIR\vioptra-app.exe" --uninstall'
  Pop $0
!macroend

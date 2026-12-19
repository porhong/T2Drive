; WinFsp is the driver that lets T2Drive appear as a drive letter. Windows asks for permission
; before installing it. If that is refused, T2Drive offers it again in its window.
!macro NSIS_HOOK_POSTINSTALL
  ${IfNot} ${FileExists} "$PROGRAMFILES32\WinFsp\bin\winfsp-x64.dll"
    DetailPrint "Installing WinFsp"
    ExecWait '"$SYSDIR\msiexec.exe" /i "$INSTDIR\winfsp.msi" /passive /norestart' $0
    DetailPrint "WinFsp setup finished with code $0"
  ${EndIf}
!macroend

; WinFsp stays installed on removal, because other programs may be using it.

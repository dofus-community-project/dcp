; The product's name is long: with it, the title of the first and of the last page of the
; installer takes three lines. Without these the third one is cut off. This file is included
; before the pages are declared, which is where the titles' height is decided.
!define MUI_WELCOMEPAGE_TITLE_3LINES
!define MUI_FINISHPAGE_TITLE_3LINES

; What the uninstaller undoes besides removing the files: the capture service and its firewall
; rule (Windows asks for permission, as it did when they were installed) and the entry that
; starts the application with the session. Both are removed under the names earlier releases
; gave them as well: the service program does it for the service and the rule.
!macro NSIS_HOOK_PREUNINSTALL
  ExecShellWait "runas" "$INSTDIR\service\dcp-reader-service.exe" "uninstall" SW_HIDE
  ; The service program of earlier releases had another name: an update left it beside the
  ; new one, and with its service gone nothing holds it any more.
  Delete "$INSTDIR\reader-service.exe"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DCP"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "PlayerTool"
!macroend

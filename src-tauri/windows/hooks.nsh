; 卸载时清理开机自启动：计划任务 SnapPin 与旧版注册表 Run 值。
; 自动更新也会走卸载流程（$UpdateMode = 1），此时必须保留，否则更新后自启会丢失。
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    nsExec::Exec 'schtasks /Delete /TN "SnapPin" /F'
    Pop $0
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "SnapPin"
  ${EndIf}
!macroend

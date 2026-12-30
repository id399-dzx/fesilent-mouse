; Fesilent Mouse Windows 安装程序（NSIS 3，Modern UI 2）。
;
; 按当前用户安装（无需管理员权限）：程序装到 %LOCALAPPDATA%\Programs\Fesilent Mouse，
; 建开始菜单快捷方式（桌面快捷方式可选），在「设置 → 应用」登记卸载项。
; 安装前若检测到软件正在运行，提示用户先从托盘退出（不强杀：互控中强杀会留下被拦截的输入）。
;
; 构建：makensis /DVERSION=0.2.7 /DVERSION_NUM=0.2.7 /DEXE=<exe 绝对路径> /DOUTFILE=<输出绝对路径> scripts\windows-installer.nsi
;（makensis 会切到 scripts\ 目录执行，EXE / OUTFILE 必须传绝对路径）
; 静默安装 / 卸载：安装程序 /S；卸载程序 /S。

Unicode true
SetCompressor /SOLID lzma

!ifndef VERSION
  !error "需要 /DVERSION=x.y.z"
!endif
!ifndef EXE
  !error "需要 /DEXE=fesilent-mouse.exe 的路径"
!endif
!ifndef VERSION_NUM
  ; 版本资源只接受纯数字 x.y.z（去掉 -dev 等后缀）。
  !error "需要 /DVERSION_NUM=x.y.z（纯数字）"
!endif
!ifndef OUTFILE
  !define OUTFILE "FesilentMouse-Setup-${VERSION}.exe"
!endif

!define APP_NAME "Fesilent Mouse"
!define APP_EXE "fesilent-mouse.exe"
!define PUBLISHER "Fesilent"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\FesilentMouse"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define RUN_VALUE "FesilentMouse"
; makensis 默认把工作目录切到本脚本所在目录（scripts\），相对路径都以它为基准。
!define ICON "..\crates\app\icons\windows\mouseshare.ico"

Name "${APP_NAME}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP_NAME}"
InstallDirRegKey HKCU "${UNINST_KEY}" "InstallLocation"
RequestExecutionLevel user
ShowInstDetails nevershow
ShowUninstDetails nevershow
BrandingText "${APP_NAME} ${VERSION}"

VIProductVersion "${VERSION_NUM}.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "FileDescription" "${APP_NAME} 安装程序"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "${PUBLISHER}"

!include "MUI2.nsh"
!include "LogicLib.nsh"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "立即运行 ${APP_NAME}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "SimpChinese"

; 软件是否正在运行（tasklist 输出里能找到进程名）。
!macro CheckRunning un
Function ${un}EnsureNotRunning
  retry:
    nsExec::ExecToStack 'cmd /c tasklist /FI "IMAGENAME eq ${APP_EXE}" /NH | find /I "${APP_EXE}"'
    Pop $0
    Pop $1
    ${If} $0 == 0
      ${If} ${Silent}
        ; 静默模式无法询问：直接失败，避免覆盖正在运行的程序。
        SetErrorLevel 2
        Quit
      ${EndIf}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION \
        "${APP_NAME} 正在运行。$\r$\n请先在任务栏托盘图标上右键选择「退出」，再点「重试」。" \
        IDRETRY retry
      Abort
    ${EndIf}
FunctionEnd
!macroend
!insertmacro CheckRunning ""
!insertmacro CheckRunning "un."

Function .onInit
  Call EnsureNotRunning
FunctionEnd

Function un.onInit
  Call un.EnsureNotRunning
FunctionEnd

Section "${APP_NAME}（必需）" SecMain
  SectionIn RO
  SetOutPath "$INSTDIR"
  File "/oname=${APP_EXE}" "${EXE}"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\卸载 ${APP_NAME}.lnk" "$INSTDIR\uninstall.exe"

  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1

  ; 清理早期便携版遗留在无空格目录 %LOCALAPPDATA%\Programs\FesilentMouse 的旧主程序，
  ; 避免同一用户电脑出现双份 exe（保留 backups\ 备份目录不删）。
  ${If} "$INSTDIR" != "$LOCALAPPDATA\Programs\FesilentMouse"
    IfFileExists "$LOCALAPPDATA\Programs\FesilentMouse\${APP_EXE}" 0 +3
      Delete "$LOCALAPPDATA\Programs\FesilentMouse\${APP_EXE}"
      Delete "$LOCALAPPDATA\Programs\FesilentMouse\SHA256SUMS"
  ${EndIf}

  ; 之前用免安装版开过「开机自启」：把自启指向新安装的位置（没开过就不新建）。
  ReadRegStr $0 HKCU "${RUN_KEY}" "${RUN_VALUE}"
  ${If} $0 != ""
    WriteRegStr HKCU "${RUN_KEY}" "${RUN_VALUE}" '"$INSTDIR\${APP_EXE}" --tray'
  ${EndIf}
SectionEnd

Section "桌面快捷方式" SecDesktop
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecMain} "程序本体与开始菜单快捷方式。"
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "在桌面放一个快捷方式。"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  ; 手机屏的显示驱动（F-1125）要管理员权限才能卸。没装过就马上返回；装过，Windows 会问一次。
  remove_driver:
  ExecWait '"$INSTDIR\${APP_EXE}" --phone-display uninstall' $0
  ${If} $0 != 0
  ${AndIfNot} ${Silent}
    MessageBox MB_YESNO|MB_ICONEXCLAMATION \
      "手机屏用的显示驱动还没卸掉，留着不影响使用。$\r$\n要再试一次吗？" \
      IDYES remove_driver
  ${EndIf}
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\卸载 ${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"
  Delete "$DESKTOP\${APP_NAME}.lnk"
  ; 自启只删指向本安装目录的那一项，不动用户另放的免安装版。
  ReadRegStr $0 HKCU "${RUN_KEY}" "${RUN_VALUE}"
  ${If} $0 == '"$INSTDIR\${APP_EXE}" --tray'
    DeleteRegValue HKCU "${RUN_KEY}" "${RUN_VALUE}"
  ${EndIf}
  DeleteRegKey HKCU "${UNINST_KEY}"
  ; 配置、配对身份与日志保留在 %APPDATA% / %LOCALAPPDATA%\FesilentMouse，重装后无需重新配对。
SectionEnd

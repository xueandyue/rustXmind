; Build: makensis /DOUTPUT_FILE=<absolute path> setup.nsi
Unicode true
AllowSkipFiles off
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"
!include "Sections.nsh"
!ifndef APP_VERSION
  !define APP_VERSION "0.2.0"
!endif
!ifndef OUTPUT_FILE
  !define OUTPUT_FILE "..\..\RustXmind-${APP_VERSION}-Setup-x64.exe"
!endif
!define MUI_ICON "RustXmind.ico"
!define MUI_UNICON "RustXmind.ico"
!define MUI_COMPONENTSPAGE_TEXT_TOP "RustXmind 程序会始终安装。请选择是否创建桌面快捷方式。"
!define MUI_COMPONENTSPAGE_TEXT_COMPLIST "安装选项："
Name "RustXmind"
OutFile "${OUTPUT_FILE}"
Icon "RustXmind.ico"
UninstallIcon "RustXmind.ico"
InstallDir "$LOCALAPPDATA\Programs\RustXMind"
InstallDirRegKey HKCU "Software\RustXMind" "InstallDir"
RequestExecutionLevel user
ManifestDPIAware true
SetCompressor /SOLID lzma
SetCompressorDictSize 32
ShowInstDetails show
ShowUninstDetails show
BrandingText "RustXmind · 纯本地思维导图"
VIProductVersion "${APP_VERSION}.0"
VIAddVersionKey /LANG=2052 "ProductName" "RustXmind"
VIAddVersionKey /LANG=2052 "ProductVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=2052 "FileDescription" "RustXmind 中文安装程序"
VIAddVersionKey /LANG=2052 "FileVersion" "${APP_VERSION}.0"
VIAddVersionKey /LANG=2052 "LegalCopyright" "RustXmind"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "欢迎使用 RustXmind"
!define MUI_WELCOMEPAGE_TEXT "为你的本地 XMind 文件，留一个轻巧的空间。$\r$\n$\r$\n支持导图编辑、搜索、图片和无水印导出。$\r$\n$\r$\n无需账号，无需开发环境，离线即可使用。$\r$\n安装与卸载均不会删除你的 .xmind 文件。"
!define MUI_FINISHPAGE_RUN "$INSTDIR\rust-xmind.exe"
!define MUI_FINISHPAGE_RUN_TEXT "启动 RustXmind"
!define MUI_FINISHPAGE_RUN_NOTCHECKED
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH
!insertmacro MUI_LANGUAGE "SimpChinese"
Var Portable
Var Params
!define STAGE "$PLUGINSDIR\payload"
!ifndef APP_BINARY
  !define APP_BINARY "..\dist\rust-xmind.exe"
!endif
!ifndef TRANSACTION_EXE
  !define TRANSACTION_EXE "..\dist\InstallTransaction.exe"
!endif
Var Mode
Var CleanupOnly
Var Operation

; Use the same helper for the installer and its separately embedded uninstaller.
!macro RunTransaction ACTION
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  File /oname=InstallTransaction.exe "${TRANSACTION_EXE}"
  ClearErrors
  ExecWait '"$PLUGINSDIR\InstallTransaction.exe" ${ACTION} "$INSTDIR" "${STAGE}" "${APP_VERSION}" "$Mode"' $0
  IfErrors transaction_failed
  StrCmp $0 0 transaction_done
  StrCmp $0 3 recovery_needed
  StrCmp $0 4 cleanup_needed
  StrCmp $0 5 cleanup_blocked
 transaction_failed:
  MessageBox MB_ICONSTOP "操作未完成，请检查安装目录、文件归属和占用情况。若注册表归属标记缺失或受管值冲突，请从可信备份恢复原注册信息后重试，勿手工补写标记。请保留未完成的备份。" /SD IDOK
  SetErrorLevel 2
  Abort
 recovery_needed:
  MessageBox MB_ICONSTOP "恢复时出现冲突。请保留 .rustxmind-rollback 目录并核对其中的原文件。" /SD IDOK
  SetErrorLevel 3
  Abort
 cleanup_needed:
  MessageBox MB_ICONEXCLAMATION "操作已完成，但备份尚未清理。关闭占用文件的程序后，用安装包的 /CLEANUP 选项重试清理。" /SD IDOK
  SetErrorLevel 4
  Abort
 cleanup_blocked:
  MessageBox MB_ICONSTOP "未能完成备份清理。请检查占用情况并使用 /CLEANUP 重试。请勿手动删除备份。" /SD IDOK
  SetErrorLevel 5
  Abort
 transaction_done:
!macroend

Section "RustXmind" SEC_APP
  SectionIn RO
  StrCmp $CleanupOnly 1 staged
  InitPluginsDir
  ClearErrors
  SetOutPath "${STAGE}\RustXmind-docs"
  IfErrors stage_failed
  File "..\installer\package\README.md"
  File "..\installer\package\README.zh-CN.md"
  File "..\LICENSE"
  File "..\THIRD_PARTY_NOTICES.md"
  File "..\THIRD_PARTY_LICENSES.txt"
  SetOutPath "${STAGE}\RustXmind-docs\vendor"
  File "..\vendor\PATCHES.md"
  SetOutPath "${STAGE}"
  File /oname=rust-xmind.exe "${APP_BINARY}"
  WriteUninstaller "${STAGE}\Uninstall.exe"
  IfErrors stage_failed
  StrCpy $Mode "normal"
  ${If} $Portable == "1"
    StrCpy $Mode "portable"
    FileOpen $0 "${STAGE}\portable.flag" w
    IfErrors stage_failed
    FileWrite $0 "Portable install: no registry or shortcuts."
    FileClose $0
    IfErrors stage_failed
  ${Else}
    SetOutPath "$INSTDIR"
    CreateShortcut "${STAGE}\@menu.lnk" "$INSTDIR\rust-xmind.exe"
    CreateShortcut "${STAGE}\@uninstall.lnk" "$INSTDIR\Uninstall.exe"
    IfErrors stage_failed
  ${EndIf}
  Goto staged
 stage_failed:
  SetErrorLevel 2
  Abort
 staged:
SectionEnd

Section /o "创建桌面快捷方式" SEC_DESKTOP
  StrCmp $CleanupOnly 1 link_done
  StrCmp $Portable 1 link_done
  IfFileExists "${STAGE}\rust-xmind.exe" 0 link_failed
  ClearErrors
  CreateShortcut "${STAGE}\@desktop.lnk" "$INSTDIR\rust-xmind.exe"
  IfErrors link_failed
  StrCpy $Mode "desktop"
  Goto link_done
 link_failed:
  SetErrorLevel 2
  Abort
 link_done:
SectionEnd

Section "-Commit installation"
  StrCpy $Operation "install"
  StrCmp $CleanupOnly 1 0 +2
  StrCpy $Operation "cleanup"
  !insertmacro RunTransaction $Operation
SectionEnd

Function .onInit
  SetRegView 64
  SetShellVarContext current
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "此版本需要 64 位 Windows。"
    Abort
  ${EndIf}
  StrCpy $Portable "0"
  StrCpy $CleanupOnly 0
  StrCpy $Mode "normal"
  ${GetParameters} $Params
  ClearErrors
  ${GetOptions} $Params "/CLEANUP" $0
  ${IfNot} ${Errors}
    StrCpy $CleanupOnly 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $Params "/PORTABLE" $0
  ${IfNot} ${Errors}
    StrCpy $Portable "1"
  ${EndIf}
  ${If} $Portable == "1"
    SectionSetFlags ${SEC_DESKTOP} 0
  ${Else}
    SectionSetFlags ${SEC_DESKTOP} ${SF_SELECTED}
  ${EndIf}
FunctionEnd
Function un.onInit
  SetRegView 64
  SetShellVarContext current
FunctionEnd
Section "Uninstall"
  StrCpy $Mode "auto"
  !insertmacro RunTransaction remove
SectionEnd

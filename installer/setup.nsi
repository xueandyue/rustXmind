; Build: makensis /DOUTPUT_FILE=<absolute path> setup.nsi
Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"
!include "Sections.nsh"
!ifndef APP_VERSION
  !define APP_VERSION "0.1.6"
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
Section "RustXmind" SEC_APP
  SetOutPath "$INSTDIR"
  File "..\dist\rust-xmind.exe"
  File /oname=README.md "..\README.md"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  ${If} $Portable == "1"
    FileOpen $0 "$INSTDIR\portable.flag" w
    FileWrite $0 "Portable install: no registry or shortcuts."
    FileClose $0
  ${Else}
    Delete "$INSTDIR\portable.flag"
    Delete "$DESKTOP\枝间 Rust XMind.lnk"
    Delete "$DESKTOP\RustXmind.lnk"
    Delete "$SMPROGRAMS\枝间 Rust XMind\枝间 Rust XMind.lnk"
    Delete "$SMPROGRAMS\枝间 Rust XMind\卸载.lnk"
    RMDir "$SMPROGRAMS\枝间 Rust XMind"
    CreateDirectory "$SMPROGRAMS\RustXmind"
    CreateShortcut "$SMPROGRAMS\RustXmind\RustXmind.lnk" "$INSTDIR\rust-xmind.exe"
    CreateShortcut "$SMPROGRAMS\RustXmind\卸载.lnk" "$INSTDIR\Uninstall.exe"
    WriteRegStr HKCU "Software\RustXMind" "InstallDir" "$INSTDIR"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustXMind" "DisplayName" "RustXmind"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustXMind" "DisplayVersion" "${APP_VERSION}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustXMind" "Publisher" "RustXmind"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustXMind" "DisplayIcon" "$INSTDIR\rust-xmind.exe"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustXMind" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustXMind" "UninstallString" '$\"$INSTDIR\Uninstall.exe$\"'
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustXMind" "QuietUninstallString" '$\"$INSTDIR\Uninstall.exe$\" /S'
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustXMind" "NoModify" 1
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustXMind" "NoRepair" 1
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustXMind" "EstimatedSize" 5900
  ${EndIf}
SectionEnd
Section /o "创建桌面快捷方式" SEC_DESKTOP
  ${If} $Portable != "1"
    CreateShortcut "$DESKTOP\RustXmind.lnk" "$INSTDIR\rust-xmind.exe"
  ${EndIf}
SectionEnd
Function .onInit
  SetRegView 64
  SetShellVarContext current
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "此版本需要 64 位 Windows。"
    Abort
  ${EndIf}
  StrCpy $Portable "0"
  ${GetParameters} $Params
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
 retry_delete:
  ClearErrors
  Delete "$INSTDIR\rust-xmind.exe"
  IfErrors 0 delete_rest
  IfSilent abort_uninstall
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "请先关闭 RustXmind，然后重试卸载。" IDRETRY retry_delete
 abort_uninstall:
  SetErrorLevel 1
  Abort
 delete_rest:
  IfFileExists "$INSTDIR\portable.flag" skip_registration 0
  ReadRegStr $0 HKCU "Software\RustXMind" "InstallDir"
  StrCmp $0 "$INSTDIR" 0 skip_registration
  Delete "$DESKTOP\RustXmind.lnk"
  Delete "$SMPROGRAMS\RustXmind\RustXmind.lnk"
  Delete "$SMPROGRAMS\RustXmind\卸载.lnk"
  RMDir "$SMPROGRAMS\RustXmind"
  DeleteRegKey HKCU "Software\RustXMind"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustXMind"
 skip_registration:
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\portable.flag"
  Delete "$INSTDIR\Uninstall.exe"
  ; Non-recursive: preserve user maps, images, and any unknown files.
  RMDir "$INSTDIR"
SectionEnd

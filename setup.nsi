# -*- coding: utf-8 -*-
Unicode true

!include "MUI2.nsh"

!ifndef APP_VERSION
!define APP_VERSION "1.1.4"
!endif
!ifndef OUT_FILE
!define OUT_FILE "target\release\mimo-asr-assistant-setup.exe"
!endif

!define APP_NAME "听稿"
!define APP_EXE "mimo-asr-assistant.exe"
!define APP_REGKEY "Software\听稿"
!define UNINSTALL_REGKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\听稿"

!define MUI_ABORTWARNING
!define MUI_ICON "resources\icon.ico"
!define MUI_UNICON "resources\icon.ico"
!define MUI_WELCOMEPAGE_TITLE "安装听稿"
!define MUI_WELCOMEPAGE_TEXT "安装程序将在当前 Windows 用户下安装听稿。$\r$\n$\r$\n用户设置和历史记录保存在用户配置目录中，卸载时会保留。"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "启动听稿"

Name "${APP_NAME}"
Caption "${APP_NAME} 安装程序"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\听稿"
InstallDirRegKey HKCU "${APP_REGKEY}" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma

VIProductVersion "${APP_VERSION}.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "FileDescription" "${APP_NAME} 安装程序"
VIAddVersionKey "FileVersion" "${APP_VERSION}"
VIAddVersionKey "ProductVersion" "${APP_VERSION}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH
!insertmacro MUI_LANGUAGE "SimpChinese"

Function .onInit
  SetShellVarContext current
  SetRegView 64
FunctionEnd

Function un.onInit
  SetShellVarContext current
  SetRegView 64
FunctionEnd

Section "听稿" MainSection
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  File /oname=${APP_EXE} "target\release\mimo-asr-assistant.exe"

  SetOutPath "$INSTDIR\resources"
  File "resources\ffmpeg.exe"
  File "resources\ffmpeg.exe.sha256"

  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateDirectory "$SMPROGRAMS\听稿"
  CreateShortcut "$SMPROGRAMS\听稿\听稿.lnk" "$INSTDIR\${APP_EXE}"
  CreateShortcut "$SMPROGRAMS\听稿\卸载听稿.lnk" "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "${APP_REGKEY}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_REGKEY}" "DisplayName" "听稿"
  WriteRegStr HKCU "${UNINSTALL_REGKEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_REGKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_REGKEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
  WriteRegStr HKCU "${UNINSTALL_REGKEY}" "Publisher" "听稿"
  WriteRegStr HKCU "${UNINSTALL_REGKEY}" "UninstallString" "$\"$INSTDIR\Uninstall.exe$\""
  WriteRegStr HKCU "${UNINSTALL_REGKEY}" "QuietUninstallString" "$\"$INSTDIR\Uninstall.exe$\" /S"
  WriteRegDWORD HKCU "${UNINSTALL_REGKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_REGKEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  Delete "$SMPROGRAMS\听稿\听稿.lnk"
  Delete "$SMPROGRAMS\听稿\卸载听稿.lnk"
  RMDir "$SMPROGRAMS\听稿"

  Delete "$INSTDIR\resources\ffmpeg.exe"
  Delete "$INSTDIR\resources\ffmpeg.exe.sha256"
  RMDir "$INSTDIR\resources"
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"

  DeleteRegKey HKCU "${UNINSTALL_REGKEY}"
  DeleteRegKey HKCU "${APP_REGKEY}"
SectionEnd

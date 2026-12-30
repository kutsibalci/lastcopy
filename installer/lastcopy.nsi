; Windows installer. Build from the project root:
;   makensis -DVERSION=0.8.0 -DBIN=<folder with lastcopy-app.exe> -DOUT=<setup.exe> installer/lastcopy.nsi
; Installs for the current user, so no administrator rights are needed.
; When lastcopy is already installed it offers to reinstall or remove it.

Unicode true
SetCompressor /SOLID lzma
!include MUI2.nsh
!include nsDialogs.nsh
!include LogicLib.nsh
!include FileFunc.nsh

!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\lastcopy"
!define WEBVIEW "Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

Name "lastcopy"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\lastcopy"
RequestExecutionLevel user
ManifestDPIAware true
BrandingText "lastcopy ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=0 ProductName "lastcopy"
VIAddVersionKey /LANG=0 FileDescription "lastcopy setup"
VIAddVersionKey /LANG=0 FileVersion "${VERSION}"
VIAddVersionKey /LANG=0 LegalCopyright "© 2026 Hüseyin Kutsi Balcı, GPL-3.0-or-later"

!define MUI_ICON "..\crates\app\icons\icon.ico"
!define MUI_UNICON "..\crates\app\icons\icon.ico"
!define MUI_ABORTWARNING

Var Old        ; installed version, empty on a first install
Var Reinstall
Var Remove
Var DesktopBox
Var WantDesktop
Var Data
Var WantData

Page custom ChoosePage ChooseLeave
!insertmacro MUI_PAGE_INSTFILES
!define MUI_WELCOMEFINISHPAGE_BITMAP "side.bmp"
!define MUI_FINISHPAGE_TITLE "$(DoneTitle)"
!define MUI_FINISHPAGE_TEXT "$(DoneBody)"
!define MUI_FINISHPAGE_BUTTON "$(Finish)"
!define MUI_FINISHPAGE_RUN "$INSTDIR\lastcopy-app.exe"
!define MUI_FINISHPAGE_RUN_TEXT "$(Run)"
!insertmacro MUI_PAGE_FINISH

UninstPage custom un.ConfirmPage un.ConfirmLeave
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Turkish"

!macro Text name en tr
  LangString ${name} ${LANG_ENGLISH} "${en}"
  LangString ${name} ${LANG_TURKISH} "${tr}"
!macroend
!insertmacro Text Run "Open lastcopy" "lastcopy'yi aç"
!insertmacro Text DoneTitle "lastcopy is ready" "lastcopy hazır"
!insertmacro Text DoneBody "You can find it in the Start menu." "Başlat menüsünde bulabilirsin."
!insertmacro Text Finish "Finish" "Bitir"
!insertmacro Text NewTitle "Install lastcopy" "lastcopy'yi kur"
!insertmacro Text NewSub "Version ${VERSION}" "Sürüm ${VERSION}"
!insertmacro Text NewBody "lastcopy will be installed for you only. Administrator rights are not needed." "lastcopy yalnızca senin hesabına kurulacak. Yönetici izni gerekmez."
!insertmacro Text OldTitle "lastcopy is already installed" "lastcopy zaten kurulu"
!insertmacro Text OldSub "Installed: $Old. This setup: ${VERSION}." "Kurulu sürüm: $Old. Bu kurulum: ${VERSION}."
!insertmacro Text OptReinstall "Install again" "Yeniden kur"
!insertmacro Text OptReinstallNote "Updates or repairs the program. Your disks and rules are kept." "Programı günceller veya onarır. Disklerin ve kuralların kalır."
!insertmacro Text OptRemove "Remove" "Kaldır"
!insertmacro Text OptRemoveNote "Removes the program from this computer." "Programı bu bilgisayardan kaldırır."
!insertmacro Text DesktopIcon "Create a desktop shortcut" "Masaüstüne kısayol koy"
!insertmacro Text Install "Install" "Kur"
!insertmacro Text Continue "Continue" "Devam"
!insertmacro Text Running "lastcopy is open. Close it and try again." "lastcopy açık. Kapatıp yeniden dene."
!insertmacro Text NoWebView "lastcopy needs Microsoft Edge WebView2, which was not found. Open its download page?" "lastcopy için Microsoft Edge WebView2 gerekiyor, ama bulunamadı. İndirme sayfası açılsın mı?"
!insertmacro Text RemTitle "Remove lastcopy" "lastcopy'yi kaldır"
!insertmacro Text RemSub "Your own files are not touched." "Kendi dosyalarına dokunulmaz."
!insertmacro Text RemBody "The program and its shortcuts will be removed." "Program ve kısayolları kaldırılacak."
!insertmacro Text RemData "Also delete my lastcopy records" "lastcopy kayıtlarımı da sil"
!insertmacro Text RemDataNote "The disk list, scan results, rules and settings. This cannot be undone." "Disk listesi, tarama sonuçları, kurallar ve ayarlar. Geri alınamaz."

; Windows refuses to open a running program for writing.
!macro StopIfRunning
  ${If} ${FileExists} "$INSTDIR\lastcopy-app.exe"
    ${Do}
      ClearErrors
      FileOpen $0 "$INSTDIR\lastcopy-app.exe" a
      ${IfNot} ${Errors}
        FileClose $0
        ${ExitDo}
      ${EndIf}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(Running)" /SD IDCANCEL IDRETRY +2
      Abort
    ${Loop}
  ${EndIf}
!macroend

Function .onInit
  ReadRegStr $Old HKCU "${KEY}" "DisplayVersion"
  ReadRegStr $0 HKCU "${KEY}" "InstallLocation"
  ${If} $Old != ""
  ${AndIf} ${FileExists} "$0\uninstall.exe"
    StrCpy $INSTDIR $0
  ${Else}
    StrCpy $Old ""
  ${EndIf}
  StrCpy $WantDesktop 0
FunctionEnd

Function ChoosePage
  ${If} $Old == ""
    !insertmacro MUI_HEADER_TEXT "$(NewTitle)" "$(NewSub)"
  ${Else}
    !insertmacro MUI_HEADER_TEXT "$(OldTitle)" "$(OldSub)"
  ${EndIf}
  nsDialogs::Create 1018
  Pop $0
  ${If} $Old == ""
    ${NSD_CreateLabel} 0 0 100% 24u "$(NewBody)"
    Pop $0
    ${NSD_CreateCheckbox} 0 32u 100% 12u "$(DesktopIcon)"
    Pop $DesktopBox
    ${NSD_Check} $DesktopBox
    GetDlgItem $0 $HWNDPARENT 1
    SendMessage $0 ${WM_SETTEXT} 0 "STR:$(Install)"
  ${Else}
    ${NSD_CreateFirstRadioButton} 0 4u 100% 12u "$(OptReinstall)"
    Pop $Reinstall
    ${NSD_Check} $Reinstall
    ${NSD_CreateLabel} 12u 17u 95% 12u "$(OptReinstallNote)"
    Pop $0
    ${NSD_CreateAdditionalRadioButton} 0 40u 100% 12u "$(OptRemove)"
    Pop $Remove
    ${NSD_CreateLabel} 12u 53u 95% 12u "$(OptRemoveNote)"
    Pop $0
    GetDlgItem $0 $HWNDPARENT 1
    SendMessage $0 ${WM_SETTEXT} 0 "STR:$(Continue)"
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function ChooseLeave
  ${If} $Old == ""
    ${NSD_GetState} $DesktopBox $WantDesktop
  ${Else}
    ${NSD_GetState} $Remove $0
    ${If} $0 == ${BST_CHECKED}
      Exec '"$INSTDIR\uninstall.exe"'
      SetErrorLevel 0
      Quit
    ${EndIf}
  ${EndIf}
FunctionEnd

Section
  !insertmacro StopIfRunning
  SetOutPath "$INSTDIR"
  File "${BIN}\lastcopy-app.exe"
  File /nonfatal "${BIN}\WebView2Loader.dll"
  File /oname=LICENSE.txt "..\LICENSE"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\lastcopy.lnk" "$INSTDIR\lastcopy-app.exe"
  ${If} $WantDesktop == ${BST_CHECKED}
    CreateShortcut "$DESKTOP\lastcopy.lnk" "$INSTDIR\lastcopy-app.exe"
  ${EndIf}

  WriteRegStr HKCU "${KEY}" "DisplayName" "lastcopy"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "Publisher" "Hüseyin Kutsi Balcı"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\lastcopy-app.exe"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${KEY}" "EstimatedSize" $0

  ; Windows 11 and updated Windows 10 already have WebView2.
  ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\${WEBVIEW}" "pv"
  ${If} $0 == ""
    ReadRegStr $0 HKLM "SOFTWARE\${WEBVIEW}" "pv"
  ${EndIf}
  ${If} $0 == ""
    ReadRegStr $0 HKCU "Software\${WEBVIEW}" "pv"
  ${EndIf}
  ${If} $0 == ""
  ${OrIf} $0 == "0.0.0.0"
    MessageBox MB_YESNO|MB_ICONINFORMATION "$(NoWebView)" /SD IDNO IDNO +2
    ExecShell open "https://developer.microsoft.com/microsoft-edge/webview2/"
  ${EndIf}
SectionEnd

Function un.onInit
  StrCpy $WantData 0
FunctionEnd

Function un.ConfirmPage
  !insertmacro MUI_HEADER_TEXT "$(RemTitle)" "$(RemSub)"
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateLabel} 0 0 100% 14u "$(RemBody)"
  Pop $0
  ${NSD_CreateCheckbox} 0 24u 100% 12u "$(RemData)"
  Pop $Data
  ${NSD_CreateLabel} 12u 37u 95% 24u "$(RemDataNote)"
  Pop $0
  GetDlgItem $0 $HWNDPARENT 1
  SendMessage $0 ${WM_SETTEXT} 0 "STR:$(OptRemove)"
  nsDialogs::Show
FunctionEnd

Function un.ConfirmLeave
  ${NSD_GetState} $Data $WantData
FunctionEnd

Section Uninstall
  !insertmacro StopIfRunning
  ; Only files this setup created; the folder goes only if that empties it.
  Delete "$INSTDIR\lastcopy-app.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\lastcopy.lnk"
  Delete "$DESKTOP\lastcopy.lnk"
  DeleteRegKey HKCU "${KEY}"
  ${If} $WantData == ${BST_CHECKED}
    Delete "$APPDATA\lastcopy\catalog.db"
    Delete "$APPDATA\lastcopy\catalog.db-wal"
    Delete "$APPDATA\lastcopy\catalog.db-shm"
    RMDir "$APPDATA\lastcopy"
    RMDir /r "$LOCALAPPDATA\dev.lastcopy.app"
  ${EndIf}
SectionEnd

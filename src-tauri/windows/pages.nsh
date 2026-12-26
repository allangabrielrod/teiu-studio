; The pages NSIS does not have, and the texts of those that depend on a choice.

Var TeiuScopeEveryone
Var TeiuAssociateBox
Var TeiuContextMenuBox
Var TeiuDesktopBox
Var TeiuStartMenuBox

!if "${INSTALLMODE}" == "both"
; "Only for me" unless a previous install was for everyone or the command line says.
; MultiUser would pick everyone for any administrator.
Function TeiuDefaultScope
  ClearErrors
  ${GetOptions} $InstallerArgs "/AllUsers" $R0
  ${IfNot} ${Errors}
    Return
  ${EndIf}
  ReadRegStr $R0 HKCU "${UNINSTKEY}" "UninstallString"
  ${If} $R0 == ""
    ReadRegStr $R0 HKLM "${UNINSTKEY}" "UninstallString"
    ${If} $R0 != ""
      Return
    ${EndIf}
  ${EndIf}
  Call MultiUser.InstallMode.CurrentUser
FunctionEnd

Function TeiuScopePage
  Call SkipIfPassive
  !insertmacro MUI_HEADER_TEXT "$(teiuScopeTitle)" "$(teiuScopeSubtitle)"
  nsDialogs::Create 1018
  Pop $0

  ${NSD_CreateRadioButton} 0 8u 100% 12u "$(teiuOnlyMe)"
  Pop $1
  ${NSD_CreateLabel} 12u 22u -12u 18u "$(teiuOnlyMeHint)"
  Pop $0
  ${NSD_CreateRadioButton} 0 48u 100% 12u "$(teiuEveryone)"
  Pop $TeiuScopeEveryone
  ${NSD_CreateLabel} 12u 62u -12u 18u "$(teiuEveryoneHint)"
  Pop $0

  ${If} $MultiUser.InstallMode == "AllUsers"
    ${NSD_Check} $TeiuScopeEveryone
  ${Else}
    ${NSD_Check} $1
  ${EndIf}
  ; Without an administrator account the installer cannot write there
  ${If} $MultiUser.Privileges != "Admin"
  ${AndIf} $MultiUser.Privileges != "Power"
    EnableWindow $TeiuScopeEveryone 0
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function TeiuScopeLeave
  ${NSD_GetState} $TeiuScopeEveryone $0
  ; Only on a change, which resets the folder chosen on the next page
  ${If} $0 = ${BST_CHECKED}
    ${If} $MultiUser.InstallMode != "AllUsers"
      Call MultiUser.InstallMode.AllUsers
    ${EndIf}
  ${ElseIf} $MultiUser.InstallMode != "CurrentUser"
    Call MultiUser.InstallMode.CurrentUser
  ${EndIf}
FunctionEnd
!endif

!macro TeiuCheckbox BOX Y TEXT STATE
  ${NSD_CreateCheckbox} 0 ${Y} 100% 11u "${TEXT}"
  Pop ${BOX}
  ${If} ${STATE} = 1
    ${NSD_Check} ${BOX}
  ${EndIf}
!macroend

Function TeiuOptionsPage
  Call SkipIfPassive
  Call TeiuLoadOptions
  !insertmacro MUI_HEADER_TEXT "$(teiuOptionsTitle)" "$(teiuOptionsSubtitle)"
  nsDialogs::Create 1018
  Pop $0

  !insertmacro TeiuCheckbox $TeiuAssociateBox 0u "$(teiuAssociate)" $TeiuAssociate
  ${NSD_CreateLabel} 12u 12u -12u 10u "$(teiuAssociateHint)"
  Pop $0
  !insertmacro TeiuCheckbox $TeiuContextMenuBox 28u "$(teiuContextMenu)" $TeiuContextMenu
  ${NSD_CreateLabel} 12u 40u -12u 18u "$(teiuContextMenuHint)"
  Pop $0
  !insertmacro TeiuCheckbox $TeiuDesktopBox 62u "$(teiuDesktop)" $TeiuDesktop
  !insertmacro TeiuCheckbox $TeiuStartMenuBox 78u "$(teiuStartMenu)" $TeiuStartMenu
  ${NSD_CreateLabel} 0 -20u 100% 20u "$(teiuOnlyLoads)"
  Pop $0

  ; The next page installs
  GetDlgItem $0 $HWNDPARENT 1
  SendMessage $0 ${WM_SETTEXT} 0 "STR:$(^InstallBtn)"
  nsDialogs::Show
FunctionEnd

; Also keeps the choices when the user goes back
Function TeiuOptionsLeave
  ${NSD_GetState} $TeiuAssociateBox $TeiuAssociate
  ${NSD_GetState} $TeiuContextMenuBox $TeiuContextMenu
  ${NSD_GetState} $TeiuDesktopBox $TeiuDesktop
  ${NSD_GetState} $TeiuStartMenuBox $TeiuStartMenu
FunctionEnd

; The text names the ways to open the app that were set up
Function TeiuFinishPre
  StrCpy $TeiuFinishText "$(teiuFinishPlain)"
  ${If} $TeiuStartMenu = 1
  ${AndIf} $TeiuAssociate = 1
    StrCpy $TeiuFinishText "$(teiuFinishText)"
  ${EndIf}
  Call SkipIfPassive
FunctionEnd

!macro TeiuLabel Y HEIGHT TEXT
  ${ScaleToDpi} ${Y} $ConfirmPageDpi $0
  ${ScaleToDpi} ${HEIGHT} $ConfirmPageDpi $1
  System::Call 'user32::CreateWindowExW(i 0, w "STATIC", w "${TEXT}", i ${WS_CHILD}|${WS_VISIBLE}, i $CheckboxX, i r0, i $CheckboxWidth, i r1, p $ConfirmPageDialog, p0, p0, p0) p .r2'
  SendMessage $2 ${WM_SETFONT} $ConfirmPageFont 1
!macroend

; The template's "delete app data" box, unchecked, with what it removes below it
Function un.TeiuConfirmShow
  Call un.ConfirmShow
  SendMessage $DeleteAppDataCheckbox ${WM_SETTEXT} 0 "STR:$(teiuDeleteAppData)"
  !insertmacro TeiuLabel 127 36 "$(teiuDeleteAppDataHint)"
  !insertmacro TeiuLabel 167 36 "$(teiuUninstallRemoves)"
FunctionEnd

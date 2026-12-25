; What Teiu Studio adds to Windows. Only keys of its own are created or removed.
; The one shared value is the default of `.sql`, taken only when the user chose it,
; and given back to whoever had it.

!define TEIU_PROGID "${BUNDLEID}.sql"
!define TEIU_CLASSES "Software\Classes"
!define TEIU_VERB "${TEIU_CLASSES}\SystemFileAssociations\.sql\shell\${BUNDLEID}"
!define TEIU_EXE "$INSTDIR\${MAINBINARYNAME}.exe"

; Choices of the options page, 1 or 0
Var TeiuAssociate
Var TeiuContextMenu
Var TeiuDesktop
Var TeiuStartMenu
Var TeiuOptionsLoaded
; Set before the finish page, whose text is defined ahead of pages.nsh
Var TeiuFinishText

!macro TeiuReadOption VARIABLE NAME
  ClearErrors
  ReadRegDWORD $R0 SHCTX "${MANUPRODUCTKEY}" "${NAME}"
  ${IfNot} ${Errors}
    StrCpy ${VARIABLE} $R0
  ${EndIf}
!macroend

; The choices of a previous install, or all of them. An install that shows no
; page does not take the default of `.sql`, since nobody chose it.
Function TeiuLoadOptions
  ${If} $TeiuOptionsLoaded = 1
    Return
  ${EndIf}
  StrCpy $TeiuOptionsLoaded 1

  StrCpy $TeiuAssociate 1
  StrCpy $TeiuContextMenu 1
  StrCpy $TeiuDesktop 1
  StrCpy $TeiuStartMenu 1
  ${If} ${Silent}
  ${OrIf} $PassiveMode = 1
  ${OrIf} $UpdateMode = 1
    StrCpy $TeiuAssociate 0
  ${EndIf}

  !insertmacro TeiuReadOption $TeiuAssociate "AssociateSql"
  !insertmacro TeiuReadOption $TeiuContextMenu "ContextMenu"
  !insertmacro TeiuReadOption $TeiuDesktop "DesktopShortcut"
  !insertmacro TeiuReadOption $TeiuStartMenu "StartMenuShortcut"
FunctionEnd

!macro TeiuForgetOptions
  DeleteRegValue SHCTX "${MANUPRODUCTKEY}" "AssociateSql"
  DeleteRegValue SHCTX "${MANUPRODUCTKEY}" "ContextMenu"
  DeleteRegValue SHCTX "${MANUPRODUCTKEY}" "DesktopShortcut"
  DeleteRegValue SHCTX "${MANUPRODUCTKEY}" "StartMenuShortcut"
!macroend

!macro TeiuUnregister
  ; Another program may have taken `.sql` since: then it is left alone.
  ReadRegStr $R0 SHCTX "${TEIU_CLASSES}\.sql" ""
  ${If} $R0 == "${TEIU_PROGID}"
    ReadRegStr $R1 SHCTX "${MANUPRODUCTKEY}" "PreviousSqlClass"
    ${If} $R1 == ""
      DeleteRegValue SHCTX "${TEIU_CLASSES}\.sql" ""
    ${Else}
      WriteRegStr SHCTX "${TEIU_CLASSES}\.sql" "" $R1
    ${EndIf}
  ${EndIf}
  DeleteRegValue SHCTX "${MANUPRODUCTKEY}" "PreviousSqlClass"
  DeleteRegValue SHCTX "${TEIU_CLASSES}\.sql\OpenWithProgids" "${TEIU_PROGID}"
  DeleteRegKey SHCTX "${TEIU_CLASSES}\${TEIU_PROGID}"
  DeleteRegKey SHCTX "${TEIU_VERB}"
!macroend

; Writes the chosen entries, after removing those of a previous install, so that
; an option that is now unchecked leaves nothing.
Function TeiuRegister
  !insertmacro TeiuUnregister

  ${If} $TeiuAssociate = 1
    DetailPrint "$(teiuRegisterType)"
    WriteRegStr SHCTX "${TEIU_CLASSES}\${TEIU_PROGID}" "" "$(teiuSqlScript)"
    WriteRegStr SHCTX "${TEIU_CLASSES}\${TEIU_PROGID}\DefaultIcon" "" "$\"${TEIU_EXE}$\",0"
    WriteRegStr SHCTX "${TEIU_CLASSES}\${TEIU_PROGID}\shell\open\command" "" "$\"${TEIU_EXE}$\" $\"%1$\""
    WriteRegStr SHCTX "${TEIU_CLASSES}\.sql\OpenWithProgids" "${TEIU_PROGID}" ""
    ReadRegStr $R0 SHCTX "${TEIU_CLASSES}\.sql" ""
    WriteRegStr SHCTX "${MANUPRODUCTKEY}" "PreviousSqlClass" $R0
    WriteRegStr SHCTX "${TEIU_CLASSES}\.sql" "" "${TEIU_PROGID}"
  ${EndIf}

  ; On the extension itself, so it shows whichever app is the default
  ${If} $TeiuContextMenu = 1
    DetailPrint "$(teiuRegisterMenu)"
    WriteRegStr SHCTX "${TEIU_VERB}" "" "$(teiuOpenWith)"
    WriteRegStr SHCTX "${TEIU_VERB}" "Icon" "$\"${TEIU_EXE}$\",0"
    WriteRegStr SHCTX "${TEIU_VERB}\command" "" "$\"${TEIU_EXE}$\" $\"%1$\""
  ${EndIf}

  WriteRegDWORD SHCTX "${MANUPRODUCTKEY}" "AssociateSql" $TeiuAssociate
  WriteRegDWORD SHCTX "${MANUPRODUCTKEY}" "ContextMenu" $TeiuContextMenu
  WriteRegDWORD SHCTX "${MANUPRODUCTKEY}" "DesktopShortcut" $TeiuDesktop
  WriteRegDWORD SHCTX "${MANUPRODUCTKEY}" "StartMenuShortcut" $TeiuStartMenu
  !insertmacro UPDATEFILEASSOC
FunctionEnd

; A shortcut is removed only when it points at this install, and never by an update
!macro TeiuRemoveShortcut PATH
  ${If} $UpdateMode <> 1
    !insertmacro IsShortcutTarget "${PATH}" "${TEIU_EXE}"
    Pop $ShortcutTargetMatches
    ${If} $ShortcutTargetMatches = 1
      !insertmacro UnpinShortcut "${PATH}"
      Delete "${PATH}"
    ${EndIf}
  ${EndIf}
!macroend

Function TeiuStartMenuShortcut
  ${If} $TeiuStartMenu = 1
    Call CreateOrUpdateStartMenuShortcut
  ${Else}
    !insertmacro TeiuRemoveShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk"
  ${EndIf}
FunctionEnd

Function TeiuDesktopShortcut
  ${If} $TeiuDesktop = 1
    Call CreateOrUpdateDesktopShortcut
  ${Else}
    !insertmacro TeiuRemoveShortcut "$DESKTOP\${PRODUCTNAME}.lnk"
  ${EndIf}
FunctionEnd

!macro TeiuPurgeAppData
  DetailPrint "$(teiuPurging)"
  ClearErrors
  ExecWait '"${TEIU_EXE}" purge-app-data' $R0
  ${If} ${Errors}
  ${OrIf} $R0 != 0
    MessageBox MB_ICONEXCLAMATION "$(teiuPurgeFailed)" /SD IDOK
  ${EndIf}
!macroend

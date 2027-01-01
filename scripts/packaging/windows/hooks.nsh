; Installer hooks for the GPUI packaging of tTerm.
;
; This is the GPUI counterpart of src-tauri/windows/hooks.nsh. That file cannot
; be reused as it is: the identifier, the menu verb, the command name and the
; directories are baked into one candidate, while the GPUI packaging also
; builds the isolated gpui-dev candidate. Every
; value below therefore comes from a define, and the installer template sets
; the ones that differ per channel before it includes this file.
;
; The defaults describe the production build, so including this file unchanged
; keeps the Tauri behaviour. cargo-packager's template defines PRODUCTNAME and
; MAINBINARYNAME (without an underscore) already; MAIN_BINARY_NAME follows
; MAINBINARYNAME when it is defined, so the executable name stays in step.

!ifndef PRODUCT_NAME
  !define PRODUCT_NAME "tTerm"
!endif

!ifndef APP_IDENTIFIER
  !define APP_IDENTIFIER "com.stone.tTerm"
!endif

!ifndef MAIN_BINARY_NAME
  !ifdef MAINBINARYNAME
    !define MAIN_BINARY_NAME "${MAINBINARYNAME}"
  !else
    !define MAIN_BINARY_NAME "tTerm"
  !endif
!endif

!ifndef MANUFACTURER
  !define MANUFACTURER "stone"
!endif

!ifndef CLI_COMMAND_NAME
  !define CLI_COMMAND_NAME "tterm"
!endif

!ifndef MENU_VERB_KEY
  !define MENU_VERB_KEY "tTerm"
!endif

; gpui-dev sets this to 0 so a development install never touches the
; production PATH entry or the production Explorer context menu.
!ifndef ENABLE_SYSTEM_INTEGRATION
  !define ENABLE_SYSTEM_INTEGRATION 1
!endif

!macro NSIS_HOOK_POSTINSTALL
  ; Tauri created the Start Menu shortcut at the root, while cargo-packager
  ; 0.11.8 creates it inside a product folder. Installing over a Tauri build
  ; leaves both, which shows up as a duplicate shortcut. Keep the root
  ; location the updater and users already know, and drop the nested copy.
  ; RMDir without /r only removes the folder when it is empty, so another
  ; product's files are never touched.
  Delete "$SMPROGRAMS\${PRODUCT_NAME}\${PRODUCT_NAME}.lnk"
  RMDir "$SMPROGRAMS\${PRODUCT_NAME}"

  ; Recreate the single canonical shortcut and point it at the installed
  ; executable. The AppUserModelID must match the one Tauri set through
  ; SetLnkAppUserModelId, otherwise a pinned taskbar entry stops working.
  CreateShortcut "$SMPROGRAMS\${PRODUCT_NAME}.lnk" "$INSTDIR\${MAIN_BINARY_NAME}.exe"
  ApplicationID::Set "$SMPROGRAMS\${PRODUCT_NAME}.lnk" "${APP_IDENTIFIER}"

  ; The desktop shortcut is optional, so only repair its AppUserModelID.
  ${If} ${FileExists} "$DESKTOP\${PRODUCT_NAME}.lnk"
    ApplicationID::Set "$DESKTOP\${PRODUCT_NAME}.lnk" "${APP_IDENTIFIER}"
  ${EndIf}

  !if "${ENABLE_SYSTEM_INTEGRATION}" == "1"
    ; tTerm adds the tterm command and the folder menu only when the
    ; user turned them on in the settings. Installing over an older version
    ; removes both, so this puts the user's choice back. Settings can add them
    ; later, so a failure must not stop the install.
    Push $0
    ClearErrors
    ExecWait '"$INSTDIR\${MAIN_BINARY_NAME}.exe" --add-system-integration' $0
    ${If} ${Errors}
    ${OrIf} $0 <> 0
      DetailPrint "Could not add the ${CLI_COMMAND_NAME} command or the ${PRODUCT_NAME} folder menu. Turn them on in ${PRODUCT_NAME}'s settings under System integration."
    ${EndIf}
    Pop $0
  !endif
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; An update runs the uninstaller before it installs the new version, so the
  ; user's shortcuts and system integration have to survive that pass. Only a
  ; real uninstall cleans up.
  ${If} $UpdateMode <> 1
    !if "${ENABLE_SYSTEM_INTEGRATION}" == "1"
      ; Remove the tterm command and the folder menu while the
      ; executable is still present to do it. Uninstalling goes on regardless
      ; of the result, so the user learns what may be left to remove by hand.
      Push $0
      retry_mcp_cleanup:
      ClearErrors
      ExecWait '"$INSTDIR\${MAIN_BINARY_NAME}.exe" --uninstall-mcp' $0
      ${If} ${Errors}
      ${OrIf} $0 <> 0
        DetailPrint "MCP cleanup was incomplete."
        ${If} $PassiveMode != 1
          MessageBox MB_ICONEXCLAMATION|MB_RETRYCANCEL "MCP cleanup was incomplete. Close your AI agents and retry, or choose Cancel to continue uninstalling and check your agents' MCP settings and %LOCALAPPDATA%\tTerm\bin manually." /SD IDCANCEL IDRETRY retry_mcp_cleanup
        ${EndIf}
      ${EndIf}
      ClearErrors
      ExecWait '"$INSTDIR\${MAIN_BINARY_NAME}.exe" --remove-system-integration' $0
      ${If} ${Errors}
      ${OrIf} $0 <> 0
        MessageBox MB_ICONEXCLAMATION|MB_OK "${PRODUCT_NAME} could not remove everything it added to Windows. If they are still there, remove %LOCALAPPDATA%\${APP_IDENTIFIER}\bin from your PATH in Environment Variables, and delete the ${MENU_VERB_KEY} keys under HKEY_CURRENT_USER\Software\Classes\Directory\shell, Directory\Background\shell and Drive\shell in Registry Editor." /SD IDOK
      ${EndIf}
      Pop $0
    !endif

    ; Both Start Menu layouts have to go: the root shortcut Tauri created and
    ; the product folder cargo-packager created. RMDir only removes the folder
    ; when it is empty, so it never deletes anything that is not ours.
    Delete "$SMPROGRAMS\${PRODUCT_NAME}.lnk"
    Delete "$SMPROGRAMS\${PRODUCT_NAME}\${PRODUCT_NAME}.lnk"
    RMDir "$SMPROGRAMS\${PRODUCT_NAME}"

    ; Remove the install-location key cargo-packager writes. The manufacturer
    ; and product pair belongs to this app only.
    DeleteRegKey HKCU "Software\${MANUFACTURER}\${PRODUCT_NAME}"

    ; User data under %APPDATA%\${APP_IDENTIFIER} is preserved across
    ; uninstall: nothing here removes it, so a reinstall keeps the user's
    ; settings and sessions.
  ${EndIf}
!macroend

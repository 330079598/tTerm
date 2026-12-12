; Self-test installer for the GPUI client. This is not the release installer:
; it installs the GPUI build under its own name, directory and shortcuts so the
; packaging can be exercised next to an already installed production Tauri app.

#ifndef AppVersion
#error AppVersion must be defined; run build-installer.ps1
#endif
#ifndef StageDir
#error StageDir must be defined; run build-installer.ps1
#endif
#ifndef OutputDir
#error OutputDir must be defined; run build-installer.ps1
#endif
#ifndef IconFile
#error IconFile must be defined; run build-installer.ps1
#endif

#define AppName "tTerm GPUI Dev"
#define AppExeName "tTerm GPUI Dev.exe"
#define AppIdentifier "com.stone.tTerm.gpui-dev"

[Setup]
; The doubled opening brace escapes the literal brace that starts the AppId
; GUID, and the value is distinct from the production app so neither installer
; can upgrade or remove the other.
AppId={{21CB607E-039A-4B2C-BD81-C301398378BF}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=stone
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; PrivilegesRequiredOverridesAllowed is left unset on purpose: a per-machine
; override would need elevation and could put this test package under Program
; Files next to the production install, which must stay a separate user copy.
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename=tTerm-GPUI-Dev_{#AppVersion}_x64-setup
SetupIconFile={#IconFile}
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
; Restart Manager closes a running copy during an upgrade, but it must not start
; that copy again behind the user's back.
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#StageDir}\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\conpty.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\OpenConsole.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\conpty-LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion

; The AppUserModelID is mandatory on both shortcuts because the app sends
; Windows toast notifications under its identifier, and Windows drops toasts for
; an identifier that no Start menu shortcut carries.
[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"; AppUserModelID: "{#AppIdentifier}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; AppUserModelID: "{#AppIdentifier}"; Tasks: desktopicon

; No --add-system-integration or --remove-system-integration entry is added here
; on purpose. Those requests write the production com.stone.tTerm folder menu
; and PATH entry from the executable, so running them at install or uninstall
; time would overwrite the integration the installed Tauri tTerm already owns.
[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

; The uninstaller deliberately leaves %APPDATA%\com.stone.tTerm.gpui-dev in
; place, because that directory holds the user's data and a reinstall or upgrade
; must find it again.

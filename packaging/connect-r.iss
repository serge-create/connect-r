; Inno Setup 6 script for Коннект-Р (Windows x64)
; Build via: ISCC.exe /DMyAppVersion=0.1.0 /DMySourceDir=..\dist /DMyOutputDir=..\dist packaging\connect-r.iss

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif
#ifndef MySourceDir
  #define MySourceDir "..\dist"
#endif
#ifndef MyOutputDir
  #define MyOutputDir "..\dist"
#endif

#define MyAppName "Коннект-Р"
#define MyAppExeName "connect-r.exe"
#define MyAppPublisher "Коннект-Р Contributors"
#define MyAppAumid "ConnectR.Desktop"

[Setup]
AppId={{8C6B7C9D-4F1E-4A2B-9E3A-1D2C3B4A5E6F}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\ConnectR
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir={#MyOutputDir}
OutputBaseFilename=connect-r-{#MyAppVersion}-win64-setup
SetupIconFile=..\crates\connect-r\assets\app-icon.ico
LicenseFile=..\LICENSE
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
VersionInfoVersion={#MyAppVersion}.0
VersionInfoProductName={#MyAppName}
VersionInfoCompany={#MyAppPublisher}

[Languages]
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
russian.AutoStartTask=Запускать Коннект-Р автоматически при входе в Windows
english.AutoStartTask=Start Коннект-Р automatically when signing in to Windows
russian.LaunchApp=Запустить Коннект-Р
english.LaunchApp=Launch Коннект-Р
russian.RemoveUserDataPrompt=Удалить также локальные данные Коннект-Р (кэш чатов, настройки и логи в %LOCALAPPDATA%\ConnectR)?%n%nУчётные данные в Диспетчере учётных данных Windows управляются отдельно при выходе из аккаунта.
english.RemoveUserDataPrompt=Also delete local Коннект-Р user data (chat cache, settings, and logs in %LOCALAPPDATA%\ConnectR)?%n%nCredentials stored in Windows Credential Manager are removed separately on sign-out.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "autostart"; Description: "{cm:AutoStartTask}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#MySourceDir}\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\SECURITY.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\CHANGELOG.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; AppUserModelID: "{#MyAppAumid}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; AppUserModelID: "{#MyAppAumid}"; Tasks: desktopicon

[Registry]
; Optional per-user Windows autostart
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "ConnectR"; ValueData: """{app}\{#MyAppExeName}"" --withOsStarted"; Flags: uninsdeletevalue; Tasks: autostart
; Remove per-user AppUserModelID registration created by connect-r.exe on uninstall
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\{#MyAppAumid}"; Flags: dontcreatekey uninsdeletekey

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchApp}"; Flags: nowait postinstall skipifsilent

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: string;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    DataDir := ExpandConstant('{localappdata}\ConnectR');
    if (not UninstallSilent) and DirExists(DataDir) then
    begin
      if MsgBox(CustomMessage('RemoveUserDataPrompt'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      begin
        DelTree(DataDir, True, True, True);
      end;
    end;
  end;
end;

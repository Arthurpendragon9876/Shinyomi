[Setup]
AppId=ShinYomi
AppName=ShinYomi
AppVersion={#Version}
DefaultDirName={localappdata}\Programs\ShinYomi
PrivilegesRequired=lowest
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..
OutputBaseFilename=shinyomi-setup-windows-x64
UninstallDisplayIcon={app}\icon.ico
LicenseFile=..\..\LICENSE
WizardStyle=modern
SetupIconFile=icon.ico

[Tasks]
Name: autostart; Description: "Start ShinYomi when I log in"; Check: IsHost
Name: desktop; Description: "Create a desktop shortcut"

[InstallDelete]
Type: files; Name: "{userstartup}\ShinYomi server.lnk"

[Files]
Source: "..\..\dist\shinyomi\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

[Icons]
Name: "{userprograms}\ShinYomi"; Filename: "{app}\shinyomi-w.exe"; IconFilename: "{app}\icon.ico"
Name: "{userdesktop}\ShinYomi"; Filename: "{app}\shinyomi-w.exe"; IconFilename: "{app}\icon.ico"; Tasks: desktop
Name: "{userstartup}\ShinYomi server"; Filename: "{app}\shinyomi-w.exe"; Parameters: "serve"; IconFilename: "{app}\icon.ico"; Tasks: autostart

[Run]
Filename: "{app}\shinyomi-w.exe"; Description: "Open ShinYomi"; Flags: postinstall nowait skipifsilent

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM shinyomi.exe"; Flags: runhidden; RunOnceId: "stop"

[Code]
var
  Role, Shell: TInputOptionWizardPage;
  Server: TInputQueryWizardPage;

procedure InitializeWizard;
begin
  Role := CreateInputOptionPage(wpSelectDir, 'Set up ShinYomi', 'What is this computer?', '', True, False);
  Role.Add('Host: keep your library here');
  Role.Add('Client: connect to another ShinYomi server');
  Role.SelectedValueIndex := 0;
  Server := CreateInputQueryPage(Role.ID, 'Server address', 'Which server should this computer use?', '');
  Server.Add('Address (for example http://192.168.1.20:7802):', False);
  Shell := CreateInputOptionPage(Server.ID, 'Choose a window', 'How should ShinYomi open?', '', True, False);
  Shell.Add('App window (uses Edge, Chrome, Brave or another Chromium browser)');
  Shell.Add('Browser tab');
  Shell.Add('Electron window (downloads Electron, about 150 MB)');
  Shell.SelectedValueIndex := 0;
end;

function IsHost: Boolean;
begin
  Result := Role.SelectedValueIndex = 0;
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := (PageID = Server.ID) and IsHost;
end;

function NextButtonClick(PageID: Integer): Boolean;
var
  U: String;
begin
  Result := True;
  if PageID = Server.ID then begin
    U := Lowercase(Trim(Server.Values[0]));
    Result := ((Pos('http://', U) = 1) or (Pos('https://', U) = 1)) and (Pos(' ', U) = 0) and (Pos('"', U) = 0);
    if not Result then MsgBox('Enter an address starting with http:// or https://.', mbError, MB_OK);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM shinyomi.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := '';
end;

procedure Cli(Args: String);
var
  Code: Integer;
begin
  if not Exec(ExpandConstant('{app}\shinyomi.exe'), Args, '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
    MsgBox('ShinYomi was installed, but a setting could not be saved: ' + Args, mbError, MB_OK);
end;

procedure DownloadElectron;
var
  Code: Integer;
begin
  WizardForm.StatusLabel.Caption := 'Downloading Electron...';
  // shown, not hidden, so the download percentage is visible
  if not Exec(ExpandConstant('{app}\shinyomi.exe'), 'electron-install', '', SW_SHOW, ewWaitUntilTerminated, Code) or (Code <> 0) then
    MsgBox('Electron could not be downloaded. ShinYomi will try again the next time you open it.', mbError, MB_OK);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep <> ssPostInstall then Exit;
  if Shell.SelectedValueIndex = 0 then Cli('config set windowMode native')
  else if Shell.SelectedValueIndex = 1 then Cli('config set windowMode browser')
  else begin
    Cli('config set windowMode electron');
    DownloadElectron;
  end;
  if IsHost then Cli('config set profile local')
  else begin
    Cli('remote add server "' + Trim(Server.Values[0]) + '"');
    Cli('config set profile server');
  end;
end;

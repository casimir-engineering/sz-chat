; The installer: for one person, without administrator rights. Compiled by windows/package.ps1.
#define App "SZ Chat"
#define Exe "SZ Chat.exe"

[Setup]
AppId={{B0A3B1E9-6A0E-4C39-9E0B-7D2B8C1F5A61}
AppName={#App}
AppVersion={#Version} ({#Build})
AppVerName={#App}
AppPublisher=Shenzhen
AppPublisherURL=https://github.com/casimir-engineering/sz-chat
VersionInfoVersion={#Version}.{#Build}
DefaultDirName={localappdata}\Programs\SZ Chat
PrivilegesRequired=lowest
DisableWelcomePage=yes
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
CloseApplications=no
RestartApplications=no
#ifdef Plain
; Not published: an app makes this one from its own files and what changed (updates/README.md). Packing would hide those.
Compression=none
SolidCompression=no
#else
Compression=lzma2/ultra64
SolidCompression=yes
#endif
WizardStyle=modern
SetupIconFile=app.ico
UninstallDisplayIcon={app}\{#Exe}
UninstallDisplayName={#App}
OutputDir={#Output}
#ifdef Plain
OutputBaseFilename=SZChat-windows-x64-plain
#else
OutputBaseFilename=SZChat-windows-x64
#endif

[Files]
Source: "{#Source}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{userprograms}\{#App}"; Filename: "{app}\{#Exe}"; AppUserModelID: "Shenzhen.SZChat"; AppUserModelToastActivatorCLSID: "6F1C2F0E-52A4-4B0C-9D5B-0E4F5A621D70"

[Run]
Filename: "{app}\{#Exe}"; Description: "Open SZ Chat"; Flags: nowait postinstall skipifsilent
Filename: "{app}\{#Exe}"; Flags: nowait; Check: Updating

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "SZ Chat"; Flags: uninsdeletevalue dontcreatekey
Root: HKCU; Subkey: "Software\Classes\szchat"; Flags: uninsdeletekey dontcreatekey
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\Shenzhen.SZChat"; Flags: uninsdeletekey dontcreatekey
Root: HKCU; Subkey: "Software\Classes\CLSID\{{6F1C2F0E-52A4-4B0C-9D5B-0E4F5A621D70}"; Flags: uninsdeletekey dontcreatekey

[Code]
var
  Installed: Boolean;

function Updating: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

{ Windows does not let anyone write to a program that is running. }
function Free(Name: String): Boolean;
var
  Stream: TFileStream;
begin
  Name := ExpandConstant('{app}\') + Name;
  Result := not FileExists(Name);
  if Result then exit;
  try
    Stream := TFileStream.Create(Name, fmOpenReadWrite or fmShareExclusive);
    Stream.Free;
    Result := True;
  except
  end;
end;

function Quit(Ask: Boolean): Boolean;
var
  Code, Tries: Integer;
begin
  if Ask and FileExists(ExpandConstant('{app}\{#Exe}')) then
    Exec(ExpandConstant('{app}\{#Exe}'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := False;
  for Tries := 1 to 120 do begin
    Result := Free('{#Exe}') and Free('szchat-helper.exe');
    if Result then exit;
    Sleep(250);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Present: String;
  Found, Mine: Int64;
begin
  if GetVersionNumbersString(ExpandConstant('{app}\{#Exe}'), Present)
    and StrToVersion(Present, Found) and StrToVersion('{#Version}.{#Build}', Mine)
    and (ComparePackedVersion(Found, Mine) > 0) then
    Result := 'You already have a newer version of SZ Chat.'
  else if not Quit(not Updating) then
    Result := 'SZ Chat is still open. Right-click its icon next to the clock, choose Quit SZ Chat, then try again.';
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if Step = ssPostInstall then Installed := True;
end;

{ An update that could not finish must not leave the person without SZ Chat. }
procedure DeinitializeSetup;
var
  Code: Integer;
begin
  if Updating and not Installed then
    Exec(ExpandConstant('{localappdata}\Programs\SZ Chat\{#Exe}'), '', '', SW_SHOWNORMAL, ewNoWait, Code);
end;

{ What still runs would stay behind. }
function InitializeUninstall: Boolean;
begin
  Result := Quit(True);
  if not Result and not UninstallSilent then
    MsgBox('SZ Chat is still open. Right-click its icon next to the clock, choose Quit SZ Chat, then try again.', mbError, MB_OK);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if (Step = usPostUninstall) and not UninstallSilent and DirExists(ExpandConstant('{localappdata}\SZChat')) then
    MsgBox('Your profile and chats are still on this PC. They come back if you install SZ Chat again.', mbInformation, MB_OK);
end;

; sEDA Windows installer (Inno Setup 6.3+)
;
; Built by scripts\make_installer.ps1 (also invoked by scripts\make_dist.ps1), which passes
; MyAppVersion / PayloadDir / OutputDir:
;   ISCC.exe /DMyAppVersion=0.1.65 /DPayloadDir=...\dist\seda-0.1.65-win64 /DOutputDir=...\dist scripts\seda.iss
;
; Default destination: {autopf}\SYUBEA\sEDA  (C:\Program Files\SYUBEA\sEDA for the default
; all-users install; %LOCALAPPDATA%\Programs\SYUBEA\sEDA when overridden with /CURRENTUSER
; or the "Install for me only" wizard choice). Payload is the dist\seda-<version>-win64 folder.
;
; Save this file as UTF-8 with BOM (the Inno Setup compiler treats BOM-less scripts as ANSI).

#ifndef MyAppVersion
  #define MyAppVersion "0.1.65"
#endif
#ifndef PayloadDir
  #define PayloadDir "..\dist\seda-" + MyAppVersion + "-win64"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

#define MyAppName "sEDA"
#define MyAppPublisher "SYUBEA"
#define MyAppExeName "seda-gui.exe"

[Setup]
AppId={{8E5C7C2A-9B31-4F0B-9D7F-3E7A6C1B2D40}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppCopyright=Copyright (C) 2026 sEDA contributors
VersionInfoVersion={#MyAppVersion}.0
VersionInfoCompany={#MyAppPublisher}
VersionInfoDescription=sEDA Setup - AI-first schematic, BOM and PCB CAD editor
VersionInfoProductName={#MyAppName}
VersionInfoProductVersion={#MyAppVersion}
DefaultDirName={autopf}\SYUBEA\sEDA
DisableDirPage=no
DefaultGroupName=sEDA
DisableProgramGroupPage=yes
AllowNoIcons=yes
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=commandline dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename=seda-{#MyAppVersion}-setup
SetupIconFile=..\crates\seda-cli\assets\seda.ico
UninstallDisplayIcon={app}\seda-gui.exe
UninstallDisplayName={#MyAppName} {#MyAppVersion}
WizardStyle=modern
WizardSmallImageFile=installer\wizard-small.bmp
LicenseFile=..\LICENSE
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes
RestartApplications=no
MinVersion=10.0
SetupLogging=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "korean"; MessagesFile: "compiler:Languages\Korean.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[CustomMessages]
english.AddToPath=Add sEDA to the PATH environment variable ("seda" command in new terminals)
korean.AddToPath=시스템 PATH 환경 변수에 sEDA 추가 (새 터미널에서 "seda" 명령 사용)
spanish.AddToPath=Añadir sEDA a la variable de entorno PATH (comando "seda" en nuevas terminales)
english.CreateStartMenuIcons=Create Start Menu shortcuts (sEDA, sEDA CLI, uninstall)
korean.CreateStartMenuIcons=시작 메뉴 바로 가기 만들기 (sEDA, sEDA CLI, 제거)
spanish.CreateStartMenuIcons=Crear accesos directos en el menú Inicio (sEDA, sEDA CLI, desinstalar)

[Tasks]
Name: "startmenuicon"; Description: "{cm:CreateStartMenuIcons}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: checkedonce
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: checkedonce
Name: "addtopath"; Description: "{cm:AddToPath}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: checkedonce

[InstallDelete]
Type: filesandordirs; Name: "{app}\docs"
Type: filesandordirs; Name: "{app}\examples"

[Files]
Source: "{#PayloadDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\sEDA"; Filename: "{app}\seda-gui.exe"; WorkingDir: "{app}"; Comment: "sEDA - AI-first schematic, BOM and PCB CAD editor"; Tasks: startmenuicon
Name: "{group}\sEDA CLI"; Filename: "{app}\seda.exe"; WorkingDir: "{app}"; Comment: "sEDA command-line interface"; Tasks: startmenuicon
Name: "{group}\{cm:UninstallProgram,sEDA}"; Filename: "{uninstallexe}"; Tasks: startmenuicon
Name: "{autodesktop}\sEDA"; Filename: "{app}\seda-gui.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\seda-gui.exe"; WorkingDir: "{app}"; Description: "{cm:LaunchProgram,sEDA}"; Flags: nowait postinstall skipifsilent shellexec

[Code]
const
  EnvKeySystem = 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';
  EnvKeyUser = 'Environment';
  SEDA_HWND_BROADCAST = $FFFF;
  SEDA_WM_SETTINGCHANGE = $001A;
  SEDA_SMTO_ABORTIFHUNG = $0002;

// Notify Explorer and other top-level windows that the environment changed so new terminals
// pick up the PATH update without signing out. lParam is a pointer to "Environment".
function SendMessageTimeout(hWnd: Integer; Msg, wParam: Cardinal; lParam: String;
  fuFlags, uTimeout: Cardinal; var lpdwResult: Cardinal): Integer;
  external 'SendMessageTimeoutW@user32.dll stdcall';

procedure BroadcastEnvironmentChange();
var
  Res: Cardinal;
begin
  SendMessageTimeout(SEDA_HWND_BROADCAST, SEDA_WM_SETTINGCHANGE, 0, 'Environment',
    SEDA_SMTO_ABORTIFHUNG, 5000, Res);
end;

function PathRoot(): Integer;
begin
  if IsAdminInstallMode then Result := HKLM else Result := HKCU;
end;

function EnvSubKey(): String;
begin
  if IsAdminInstallMode then Result := EnvKeySystem else Result := EnvKeyUser;
end;

function NormalizePathEntry(S: String): String;
begin
  Result := Trim(S);
  while (Length(Result) > 1) and (Result[Length(Result)] = '\') do
    Delete(Result, Length(Result), 1);
  Result := Lowercase(Result);
end;

function PathContainsDir(const PathValue, Dir: String): Boolean;
var
  Rest, Part, Target: String;
  P: Integer;
begin
  Target := NormalizePathEntry(Dir);
  Rest := PathValue;
  Result := False;
  while Rest <> '' do
  begin
    P := Pos(';', Rest);
    if P > 0 then
    begin
      Part := Copy(Rest, 1, P - 1);
      Delete(Rest, 1, P);
    end
    else
    begin
      Part := Rest;
      Rest := '';
    end;
    if NormalizePathEntry(Part) = Target then
    begin
      Result := True;
      Exit;
    end;
  end;
end;

function PathAddDir(const PathValue, Dir: String): String;
begin
  if PathContainsDir(PathValue, Dir) then
    Result := PathValue
  else if Trim(PathValue) = '' then
    Result := Dir
  else
    Result := PathValue + ';' + Dir;
end;

function PathRemoveDir(const PathValue, Dir: String): String;
var
  Rest, Part, Acc, Target: String;
  P: Integer;
begin
  Target := NormalizePathEntry(Dir);
  Rest := PathValue;
  Acc := '';
  while Rest <> '' do
  begin
    P := Pos(';', Rest);
    if P > 0 then
    begin
      Part := Copy(Rest, 1, P - 1);
      Delete(Rest, 1, P);
    end
    else
    begin
      Part := Rest;
      Rest := '';
    end;
    if (Part <> '') and (NormalizePathEntry(Part) <> Target) then
    begin
      if Acc = '' then
        Acc := Part
      else
        Acc := Acc + ';' + Part;
    end;
  end;
  Result := Acc;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Root: Integer;
  Path, AppDir: String;
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
  begin
    Root := PathRoot();
    AppDir := ExpandConstant('{app}');
    if RegQueryStringValue(Root, EnvSubKey(), 'Path', Path) then
    begin
      Path := PathAddDir(Path, AppDir);
      RegWriteExpandStringValue(Root, EnvSubKey(), 'Path', Path);
    end
    else
      RegWriteExpandStringValue(Root, EnvSubKey(), 'Path', AppDir);
    BroadcastEnvironmentChange();
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Root: Integer;
  Path, AppDir, NewPath: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    Root := PathRoot();
    AppDir := ExpandConstant('{app}');
    if RegQueryStringValue(Root, EnvSubKey(), 'Path', Path) then
    begin
      NewPath := PathRemoveDir(Path, AppDir);
      if NewPath <> Path then
      begin
        RegWriteExpandStringValue(Root, EnvSubKey(), 'Path', NewPath);
        BroadcastEnvironmentChange();
      end;
    end;
  end;
end;

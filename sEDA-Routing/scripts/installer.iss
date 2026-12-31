; Inno Setup script for sEDA-Routing (Windows x64).
;
; Build with scripts\make_installer.ps1 (passes AppVersion / AppVersionQuad from
; Cargo.toml). Default install directory: {commonpf}\SYUBEA\sEDA-Routing.

#ifndef AppVersion
  #error AppVersion define is required (use scripts\make_installer.ps1)
#endif
#ifndef AppVersionQuad
  #error AppVersionQuad define is required (use scripts\make_installer.ps1)
#endif

#define AppName "sEDA-Routing"
#define AppPublisher "SYUBEA"
#define AppExeName "seda-routing.exe"
#define RepoRoot ".."

[Setup]
AppId={{4EB89ADC-A85E-4627-9784-88C0C7B074C1}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppCopyright=Copyright (c) 2026 {#AppPublisher}
VersionInfoVersion={#AppVersionQuad}
VersionInfoProductVersion={#AppVersion}
VersionInfoProductName={#AppName}
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppName} Setup
DefaultDirName={commonpf}\SYUBEA\sEDA-Routing
DefaultGroupName=SYUBEA\sEDA-Routing
DisableProgramGroupPage=yes
DisableDirPage=no
UsePreviousAppDir=no
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir={#RepoRoot}\dist
OutputBaseFilename=sEDA-Routing-Setup-{#AppVersion}-x64
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes
CloseApplications=yes
RestartApplications=no
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName} {#AppVersion}
AllowNoIcons=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "korean"; MessagesFile: "compiler:Languages\Korean.isl"

[Tasks]
Name: "modifypath"; Description: "Add sEDA-Routing to the system PATH (recommended for sEDA and CLI use)"; GroupDescription: "System integration:"; Flags: checkedonce

[Files]
Source: "{#RepoRoot}\target\release\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RepoRoot}\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Registry]
Root: HKLM; Subkey: "SYSTEM\CurrentControlSet\Control\Session Manager\Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: NeedsAddPath(ExpandConstant('{app}')); Tasks: modifypath

[Icons]
Name: "{group}\sEDA-Routing README"; Filename: "{app}\README.md"
Name: "{group}\Command Prompt (sEDA-Routing)"; Filename: "{cmd}"; Parameters: "/K cd /D ""{app}"""; WorkingDir: "{app}"
Name: "{group}\Uninstall sEDA-Routing"; Filename: "{uninstallexe}"

[Code]
function NeedsAddPath(Param: string): Boolean;
var
  OrigPath: string;
begin
  if not RegQueryStringValue(HKLM,
    'SYSTEM\CurrentControlSet\Control\Session Manager\Environment',
    'Path', OrigPath) then
  begin
    Result := True;
    Exit;
  end;
  Result := Pos(';' + Uppercase(Param) + ';', ';' + Uppercase(OrigPath) + ';') = 0;
end;

function RemovePathEntry(const PathValue, Entry: string): string;
var
  Rest, Part: string;
  P: Integer;
begin
  Result := '';
  Rest := PathValue;
  while Rest <> '' do
  begin
    P := Pos(';', Rest);
    if P = 0 then
    begin
      Part := Rest;
      Rest := '';
    end
    else
    begin
      Part := Copy(Rest, 1, P - 1);
      Rest := Copy(Rest, P + 1, Length(Rest) - P);
    end;
    if (Part <> '') and (CompareText(Trim(Part), Entry) <> 0) then
    begin
      if Result <> '' then
        Result := Result + ';';
      Result := Result + Part;
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  OrigPath, NewPath, AppDir: string;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    if RegQueryStringValue(HKLM,
      'SYSTEM\CurrentControlSet\Control\Session Manager\Environment',
      'Path', OrigPath) then
    begin
      AppDir := ExpandConstant('{app}');
      NewPath := RemovePathEntry(OrigPath, AppDir);
      if NewPath <> OrigPath then
        RegWriteExpandStringValue(HKLM,
          'SYSTEM\CurrentControlSet\Control\Session Manager\Environment',
          'Path', NewPath);
    end;
  end;
end;

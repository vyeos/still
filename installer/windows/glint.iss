; Inno Setup script for Glint's Windows installer (glint-windows-x64-setup.exe).
; The release workflow compiles it with Inno Setup 6:
;
;   ISCC.exe /DAppVersion=0.1.0 /DSourceDir=<folder with glint.exe>
;            /DIconFile=<glint.ico> /DOutputDir=<folder> glint.iss
;
; It installs for the current user by default (no admin rights), into
; %LOCALAPPDATA%\Programs\Glint, and offers an all-users install instead. It
; adds a Start menu entry, Glint under "Open with" and Settings > Default apps
; for image files, `glint` on PATH, and an uninstall entry.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\dist\glint"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
; Never change AppId: Windows uses it to find an installed Glint to upgrade.
AppId={{5CCB527B-C241-4AC4-9CD8-0027C2643F90}
AppName=Glint
AppVersion={#AppVersion}
AppVerName=Glint {#AppVersion}
AppPublisher=vyeos
AppPublisherURL=https://github.com/vyeos/glint
AppSupportURL=https://github.com/vyeos/glint/issues
AppUpdatesURL=https://github.com/vyeos/glint/releases
DefaultDirName={autopf}\Glint
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
ChangesEnvironment=yes
CloseApplications=yes
RestartApplications=no
OutputDir={#OutputDir}
OutputBaseFilename=glint-windows-x64-setup
#ifdef IconFile
SetupIconFile={#IconFile}
#endif
UninstallDisplayIcon={app}\glint.exe
UninstallDisplayName=Glint
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes

[Tasks]
Name: desktopicon; Description: "Create a &desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked

[Files]
Source: "{#SourceDir}\glint.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Glint"; Filename: "{app}\glint.exe"
Name: "{autodesktop}\Glint"; Filename: "{app}\glint.exe"; Tasks: desktopicon

[Registry]
; One file type for everything Glint opens.
Root: HKA; Subkey: "Software\Classes\Glint.Image"; ValueType: string; ValueData: "Image file"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Glint.Image\DefaultIcon"; ValueType: string; ValueData: """{app}\glint.exe"",0"
Root: HKA; Subkey: "Software\Classes\Glint.Image\shell\open\command"; ValueType: string; ValueData: """{app}\glint.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\Applications\glint.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Glint"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\glint.exe\shell\open\command"; ValueType: string; ValueData: """{app}\glint.exe"" ""%1"""

; Settings > Default apps.
Root: HKA; Subkey: "Software\Glint"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Glint\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Glint"
Root: HKA; Subkey: "Software\Glint\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "A minimal, fast image viewer"
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Glint"; ValueData: "Software\Glint\Capabilities"; Flags: uninsdeletevalue

; "Open with" for each extension.
Root: HKA; Subkey: "Software\Classes\.png\OpenWithProgids"; ValueType: string; ValueName: "Glint.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\glint.exe\SupportedTypes"; ValueType: string; ValueName: ".png"; ValueData: ""
Root: HKA; Subkey: "Software\Glint\Capabilities\FileAssociations"; ValueType: string; ValueName: ".png"; ValueData: "Glint.Image"
Root: HKA; Subkey: "Software\Classes\.jpg\OpenWithProgids"; ValueType: string; ValueName: "Glint.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\glint.exe\SupportedTypes"; ValueType: string; ValueName: ".jpg"; ValueData: ""
Root: HKA; Subkey: "Software\Glint\Capabilities\FileAssociations"; ValueType: string; ValueName: ".jpg"; ValueData: "Glint.Image"
Root: HKA; Subkey: "Software\Classes\.jpeg\OpenWithProgids"; ValueType: string; ValueName: "Glint.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\glint.exe\SupportedTypes"; ValueType: string; ValueName: ".jpeg"; ValueData: ""
Root: HKA; Subkey: "Software\Glint\Capabilities\FileAssociations"; ValueType: string; ValueName: ".jpeg"; ValueData: "Glint.Image"
Root: HKA; Subkey: "Software\Classes\.jpe\OpenWithProgids"; ValueType: string; ValueName: "Glint.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\glint.exe\SupportedTypes"; ValueType: string; ValueName: ".jpe"; ValueData: ""
Root: HKA; Subkey: "Software\Glint\Capabilities\FileAssociations"; ValueType: string; ValueName: ".jpe"; ValueData: "Glint.Image"
Root: HKA; Subkey: "Software\Classes\.jfif\OpenWithProgids"; ValueType: string; ValueName: "Glint.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\glint.exe\SupportedTypes"; ValueType: string; ValueName: ".jfif"; ValueData: ""
Root: HKA; Subkey: "Software\Glint\Capabilities\FileAssociations"; ValueType: string; ValueName: ".jfif"; ValueData: "Glint.Image"
Root: HKA; Subkey: "Software\Classes\.gif\OpenWithProgids"; ValueType: string; ValueName: "Glint.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\glint.exe\SupportedTypes"; ValueType: string; ValueName: ".gif"; ValueData: ""
Root: HKA; Subkey: "Software\Glint\Capabilities\FileAssociations"; ValueType: string; ValueName: ".gif"; ValueData: "Glint.Image"
Root: HKA; Subkey: "Software\Classes\.webp\OpenWithProgids"; ValueType: string; ValueName: "Glint.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\glint.exe\SupportedTypes"; ValueType: string; ValueName: ".webp"; ValueData: ""
Root: HKA; Subkey: "Software\Glint\Capabilities\FileAssociations"; ValueType: string; ValueName: ".webp"; ValueData: "Glint.Image"
Root: HKA; Subkey: "Software\Classes\.bmp\OpenWithProgids"; ValueType: string; ValueName: "Glint.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\glint.exe\SupportedTypes"; ValueType: string; ValueName: ".bmp"; ValueData: ""
Root: HKA; Subkey: "Software\Glint\Capabilities\FileAssociations"; ValueType: string; ValueName: ".bmp"; ValueData: "Glint.Image"
Root: HKA; Subkey: "Software\Classes\.tif\OpenWithProgids"; ValueType: string; ValueName: "Glint.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\glint.exe\SupportedTypes"; ValueType: string; ValueName: ".tif"; ValueData: ""
Root: HKA; Subkey: "Software\Glint\Capabilities\FileAssociations"; ValueType: string; ValueName: ".tif"; ValueData: "Glint.Image"
Root: HKA; Subkey: "Software\Classes\.tiff\OpenWithProgids"; ValueType: string; ValueName: "Glint.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\glint.exe\SupportedTypes"; ValueType: string; ValueName: ".tiff"; ValueData: ""
Root: HKA; Subkey: "Software\Glint\Capabilities\FileAssociations"; ValueType: string; ValueName: ".tiff"; ValueData: "Glint.Image"
Root: HKA; Subkey: "Software\Classes\.ico\OpenWithProgids"; ValueType: string; ValueName: "Glint.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\glint.exe\SupportedTypes"; ValueType: string; ValueName: ".ico"; ValueData: ""
Root: HKA; Subkey: "Software\Glint\Capabilities\FileAssociations"; ValueType: string; ValueName: ".ico"; ValueData: "Glint.Image"

; Win+R "glint".
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\glint.exe"; ValueType: string; ValueData: "{app}\glint.exe"; Flags: uninsdeletekey

; `glint` and `glint photo.jpg` in any new terminal.
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: not IsAdminInstallMode and NeedsAddPath(ExpandConstant('{app}'))
Root: HKLM; Subkey: "SYSTEM\CurrentControlSet\Control\Session Manager\Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: IsAdminInstallMode and NeedsAddPath(ExpandConstant('{app}'))

[Run]
Filename: "{app}\glint.exe"; Description: "Open Glint"; Flags: nowait postinstall skipifsilent

[Code]
function PathKey(var Root: Integer): String;
begin
  if IsAdminInstallMode then begin
    Root := HKEY_LOCAL_MACHINE;
    Result := 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';
  end else begin
    Root := HKEY_CURRENT_USER;
    Result := 'Environment';
  end;
end;

function NeedsAddPath(Dir: String): Boolean;
var
  Root: Integer;
  Key, Path: String;
begin
  Key := PathKey(Root);
  if not RegQueryStringValue(Root, Key, 'Path', Path) then begin
    Result := True;
    exit;
  end;
  Result := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Path) + ';') = 0;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Root: Integer;
  Key, Path, Dir: String;
  P: Integer;
begin
  if CurUninstallStep <> usPostUninstall then exit;
  Key := PathKey(Root);
  if not RegQueryStringValue(Root, Key, 'Path', Path) then exit;
  Dir := ExpandConstant('{app}');
  Path := ';' + Path + ';';
  P := Pos(';' + Uppercase(Dir) + ';', Uppercase(Path));
  if P = 0 then exit;
  Delete(Path, P, Length(Dir) + 1);
  Path := Copy(Path, 2, Length(Path) - 2);
  RegWriteExpandStringValue(Root, Key, 'Path', Path);
end;

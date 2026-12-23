; Inno Setup script for Still's Windows installer (still-windows-x64-setup.exe).
; The release workflow compiles it with Inno Setup 6:
;
;   ISCC.exe /DAppVersion=0.1.0 /DSourceDir=<folder with still.exe, JetBrainsMono-LICENSE>
;            /DIconFile=<still.ico> /DOutputDir=<folder> still.iss
;
; It installs for the current user by default (no admin rights), into
; %LOCALAPPDATA%\Programs\Still, and offers an all-users install instead. It
; adds a Start menu entry, Still under "Open with" and Settings > Default apps
; for image files, `still` on PATH, and an uninstall entry.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\dist\still"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
; Never change AppId: Windows uses it to find an installed Still to upgrade.
AppId={{5CCB527B-C241-4AC4-9CD8-0027C2643F90}
AppName=Still
AppVersion={#AppVersion}
AppVerName=Still {#AppVersion}
AppPublisher=vyeos
AppPublisherURL=https://github.com/vyeos/still
AppSupportURL=https://github.com/vyeos/still/issues
AppUpdatesURL=https://github.com/vyeos/still/releases
DefaultDirName={autopf}\Still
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
OutputBaseFilename=still-windows-x64-setup
#ifdef IconFile
SetupIconFile={#IconFile}
#endif
UninstallDisplayIcon={app}\still.exe
UninstallDisplayName=Still
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes

[Tasks]
Name: desktopicon; Description: "Create a &desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked

[Files]
Source: "{#SourceDir}\still.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\JetBrainsMono-LICENSE"; DestDir: "{app}"; Flags: ignoreversion

; Still was called Glint before 0.2.0. The same AppId makes this an upgrade of
; a Glint install, in its folder; clear what only the old name used.
[InstallDelete]
Type: files; Name: "{app}\glint.exe"
Type: files; Name: "{autoprograms}\Glint.lnk"
Type: files; Name: "{autodesktop}\Glint.lnk"

[Icons]
Name: "{autoprograms}\Still"; Filename: "{app}\still.exe"
Name: "{autodesktop}\Still"; Filename: "{app}\still.exe"; Tasks: desktopicon

[Registry]
; Keys from the old name, Glint (see [InstallDelete]).
Root: HKA; Subkey: "Software\Classes\Glint.Image"; ValueType: none; Flags: deletekey
Root: HKA; Subkey: "Software\Classes\Applications\glint.exe"; ValueType: none; Flags: deletekey
Root: HKA; Subkey: "Software\Glint"; ValueType: none; Flags: deletekey
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: none; ValueName: "Glint"; Flags: deletevalue
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\glint.exe"; ValueType: none; Flags: deletekey

; One file type for everything Still opens.
Root: HKA; Subkey: "Software\Classes\Still.Image"; ValueType: string; ValueData: "Image file"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Still.Image\DefaultIcon"; ValueType: string; ValueData: """{app}\still.exe"",0"
Root: HKA; Subkey: "Software\Classes\Still.Image\shell\open\command"; ValueType: string; ValueData: """{app}\still.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\Applications\still.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Still"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\shell\open\command"; ValueType: string; ValueData: """{app}\still.exe"" ""%1"""

; Settings > Default apps.
Root: HKA; Subkey: "Software\Still"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Still\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Still"
Root: HKA; Subkey: "Software\Still\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "A minimal, fast image viewer"
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Still"; ValueData: "Software\Still\Capabilities"; Flags: uninsdeletevalue

; "Open with" for each extension.
Root: HKA; Subkey: "Software\Classes\.png\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".png"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".png"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.jpg\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".jpg"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".jpg"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.jpeg\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".jpeg"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".jpeg"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.jpe\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".jpe"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".jpe"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.jfif\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".jfif"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".jfif"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.gif\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".gif"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".gif"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.webp\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".webp"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".webp"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.bmp\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".bmp"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".bmp"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.tif\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".tif"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".tif"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.tiff\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".tiff"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".tiff"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.ico\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".ico"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".ico"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.apng\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".apng"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".apng"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.avif\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".avif"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".avif"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.heic\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".heic"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".heic"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.heif\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".heif"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".heif"; ValueData: "Still.Image"
Root: HKA; Subkey: "Software\Classes\.hif\OpenWithProgids"; ValueType: string; ValueName: "Still.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\still.exe\SupportedTypes"; ValueType: string; ValueName: ".hif"; ValueData: ""
Root: HKA; Subkey: "Software\Still\Capabilities\FileAssociations"; ValueType: string; ValueName: ".hif"; ValueData: "Still.Image"

; Win+R "still".
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\still.exe"; ValueType: string; ValueData: "{app}\still.exe"; Flags: uninsdeletekey

; `still` and `still photo.jpg` in any new terminal.
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: not IsAdminInstallMode and NeedsAddPath(ExpandConstant('{app}'))
Root: HKLM; Subkey: "SYSTEM\CurrentControlSet\Control\Session Manager\Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: IsAdminInstallMode and NeedsAddPath(ExpandConstant('{app}'))

[Run]
Filename: "{app}\still.exe"; Description: "Open Still"; Flags: nowait postinstall skipifsilent
; After an update the app started (silently, with /RELAUNCH=1), start the new version.
Filename: "{app}\still.exe"; Flags: nowait runasoriginaluser; Check: ShouldRelaunch

[Code]
// The app passes /RELAUNCH=1 when it installs an update (src/family/update.rs).
function ShouldRelaunch: Boolean;
begin
  Result := ExpandConstant('{param:relaunch|0}') = '1';
end;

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

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceBinary
  #define SourceBinary "..\..\..\..\target\x86_64-pc-windows-msvc\ci\dust-desktop.exe"
#endif
#ifndef RepoRoot
  #define RepoRoot "..\..\..\.."
#endif
#ifndef OutputDir
  #define OutputDir "..\..\..\..\dist"
#endif
#ifndef OutputBaseFilename
  #define OutputBaseFilename "dust-" + AppVersion + "-windows-x86_64-setup"
#endif

[Setup]
AppId={{8B6E4B52-9E14-4F7D-9F6A-3D2C5E1A7B80}
AppName=Dust
AppVersion={#AppVersion}
AppPublisher=Dust Contributors
DefaultDirName={autopf}\Dust
DefaultGroupName=Dust
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
SetupIconFile=dust.ico
UninstallDisplayIcon={app}\dust-desktop.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
LicenseFile={#RepoRoot}\LICENSE
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceBinary}"; DestDir: "{app}"; DestName: "dust-desktop.exe"; Flags: ignoreversion
Source: "{#RepoRoot}\game_db.json"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RepoRoot}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RepoRoot}\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Dust"; Filename: "{app}\dust-desktop.exe"
Name: "{group}\{cm:UninstallProgram,Dust}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Dust"; Filename: "{app}\dust-desktop.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\dust-desktop.exe"; Description: "{cm:LaunchProgram,Dust}"; Flags: nowait postinstall skipifsilent

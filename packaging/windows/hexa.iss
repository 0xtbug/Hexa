; Hexa installer (Inno Setup 6). Built by .github/workflows/release.yml:
;   iscc /DAppVersion=0.1.0 /DArch=x64 /DSourceExe=path\to\hexa.exe
;        /DOutputName=hexa-v0.1.0-windows-x64-setup packaging\windows\hexa.iss

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef Arch
  #define Arch "x64"
#endif
#ifndef SourceExe
  #define SourceExe "..\..\target\release\hexa.exe"
#endif
#ifndef OutputName
  #define OutputName "hexa-setup"
#endif

[Setup]
AppId={{8E3B6C2A-4F1D-4B7E-9A55-2C1E7D0F6B13}
AppName=Hexa
AppVersion={#AppVersion}
AppPublisher=0xtbug
AppPublisherURL=https://github.com/0xtbug/Hexa
DefaultDirName={autopf}\Hexa
DefaultGroupName=Hexa
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\hexa.exe
SetupIconFile=..\hexa.ico
OutputDir=..\..\dist
OutputBaseFilename={#OutputName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; Per-user install by default; the user may pick all users instead.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
#if Arch == "x64"
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#elif Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "hexa.exe"; Flags: ignoreversion

[Icons]
Name: "{group}\Hexa"; Filename: "{app}\hexa.exe"
Name: "{autodesktop}\Hexa"; Filename: "{app}\hexa.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\hexa.exe"; Description: "{cm:LaunchProgram,Hexa}"; Flags: nowait postinstall skipifsilent

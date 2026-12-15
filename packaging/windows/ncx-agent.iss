; NCX-Agent Windows Installer Script (Inno Setup 6)
#ifndef AppVersion
  #define AppVersion "1.0.10"
#endif

[Setup]
AppId={{8F6E2B74-A19B-4604-BFE7-CC5730F25C5F}
AppName=NCX-Agent
AppVersion={#AppVersion}
AppVerName=NCX-Agent v{#AppVersion}
AppPublisher=Zioteria LTD (NuCompute Exchange)
AppCopyright=Copyright (c) 2026 Zioteria LTD
AppPublisherURL=https://github.com/y3tiCrypto/ncx-agent
AppSupportURL=https://github.com/y3tiCrypto/ncx-agent/issues
AppUpdatesURL=https://github.com/y3tiCrypto/ncx-agent/releases
DefaultDirName={autopf}\NCX-Agent
DefaultGroupName=NCX-Agent
AllowNoIcons=yes
LicenseFile=..\..\LICENSE
OutputDir=..\..\dist
OutputBaseFilename=ncx-agent-windows-x86_64-setup
SetupIconFile=..\..\assets\icons\ncx-agent.ico
UninstallDisplayIcon={app}\ncx-agent.exe
UninstallDisplayName=NCX-Agent
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\target\release\ncx-agent.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\docs\CHANGE_LOG.md"; DestDir: "{app}\docs"; Flags: ignoreversion

[Icons]
Name: "{group}\NCX-Agent"; Filename: "{app}\ncx-agent.exe"; IconFilename: "{app}\ncx-agent.exe"
Name: "{group}\Uninstall NCX-Agent"; Filename: "{uninstallexe}"
Name: "{autodesktop}\NCX-Agent"; Filename: "{app}\ncx-agent.exe"; IconFilename: "{app}\ncx-agent.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\ncx-agent.exe"; Description: "{cm:LaunchProgram,NCX-Agent}"; Flags: nowait postinstall skipifsilent

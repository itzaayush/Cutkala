; The Windows installer for Cutkala (Inno Setup 6.3 or later). Built by package.ps1, which passes
; Version, Stage (the folder with the files to install), Root (the repository) and Out (where the
; installer goes).
;
; It installs for the person who runs it, without asking for an administrator: the app goes to
; %LOCALAPPDATA%\Programs\Cutkala. `Cutkala-Setup.exe /ALLUSERS` installs for everyone instead.

#ifndef Version
  #error package.ps1 passes /DVersion
#endif

[Setup]
; Never change AppId: it is how an update finds the copy that is already installed.
AppId={{6B0C3D0E-5F0B-4B55-9C0A-3C2A7E1D4F21}
AppName=Cutkala
AppVersion={#Version}
AppVerName=Cutkala {#Version}
AppPublisher=The Cutkala contributors
AppPublisherURL=https://github.com/itzaayush/Cutkala
AppSupportURL=https://github.com/itzaayush/Cutkala/issues
AppUpdatesURL=https://github.com/itzaayush/Cutkala
VersionInfoVersion={#Version}
VersionInfoDescription=Cutkala Setup
DefaultDirName={autopf}\Cutkala
DefaultGroupName=Cutkala
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=commandline
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
ChangesAssociations=yes
CloseApplications=yes
RestartApplications=no
SetupIconFile={#Root}\assets\app-icon\cutkala.ico
UninstallDisplayIcon={app}\cutkala.exe
UninstallDisplayName=Cutkala
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
LZMAUseSeparateProcess=yes
OutputDir={#Out}
OutputBaseFilename=Cutkala-Setup

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "associate"; Description: "Open Cutkala projects (.cutkala) with a double click"; GroupDescription: "Files:"

[Files]
Source: "{#Stage}\cutkala.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\NOTICE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\ATTRIBUTION.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Cutkala"; Filename: "{app}\cutkala.exe"; WorkingDir: "{app}"; Comment: "Cutkala video editor"
Name: "{autodesktop}\Cutkala"; Filename: "{app}\cutkala.exe"; WorkingDir: "{app}"; Comment: "Cutkala video editor"; Tasks: desktopicon

[Registry]
; A project file opens in Cutkala, and shows its icon.
Root: HKA; Subkey: "Software\Classes\.cutkala"; Flags: uninsdeletekeyifempty; Tasks: associate
Root: HKA; Subkey: "Software\Classes\.cutkala\OpenWithProgids"; ValueType: string; ValueName: "Cutkala.Project"; ValueData: ""; Flags: uninsdeletevalue uninsdeletekeyifempty; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Cutkala.Project"; ValueType: string; ValueName: ""; ValueData: "Cutkala Project"; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Cutkala.Project\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\cutkala.exe,0"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Cutkala.Project\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\cutkala.exe"" ""%1"""; Tasks: associate
; "Open with" lists Cutkala for the files it reads.
Root: HKA; Subkey: "Software\Classes\Applications\cutkala.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Cutkala"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\cutkala.exe\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\cutkala.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\Applications\cutkala.exe\SupportedTypes"; ValueType: string; ValueName: ".cutkala"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\Applications\cutkala.exe\SupportedTypes"; ValueType: string; ValueName: ".mp4"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\Applications\cutkala.exe\SupportedTypes"; ValueType: string; ValueName: ".mov"; ValueData: ""
; Start, Run and a terminal find "cutkala".
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\cutkala.exe"; ValueType: string; ValueName: ""; ValueData: "{app}\cutkala.exe"; Flags: uninsdeletekey

[Run]
Filename: "{app}\cutkala.exe"; Description: "{cm:LaunchProgram,Cutkala}"; Flags: nowait postinstall skipifsilent

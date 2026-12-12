; The Windows installer. Built by the release workflow:
;   iscc /DVersion=0.1.0 /DArch=x86_64 packaging\windows\natizap.iss
; Installs for the current user only, so YAYAChats can update itself
; without asking for an administrator.

#ifndef Version
  #error Pass the version: iscc /DVersion=x.y.z
#endif
#ifndef Arch
  #error Pass the architecture: iscc /DArch=x86_64 or /DArch=arm64
#endif
#if Arch == "arm64"
  #define Allowed "arm64"
#else
  #define Allowed "x64compatible"
#endif

[Setup]
AppId={{6D355D5E-27AB-423B-8C70-B3642DABEAA1}
AppName=YAYAChats
AppVersion={#Version}
AppPublisher=YAYAChats
AppPublisherURL=https://github.com/Murilinho145SG/natizap
AppSupportURL=https://github.com/Murilinho145SG/natizap/issues
AppUpdatesURL=https://github.com/Murilinho145SG/natizap/releases
DefaultDirName={localappdata}\Programs\YAYAChats
DefaultGroupName=YAYAChats
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed={#Allowed}
ArchitecturesInstallIn64BitMode={#Allowed}
LicenseFile=..\..\LICENSE
OutputDir=..\..\dist
OutputBaseFilename=YAYAChats-{#Version}-{#Arch}-setup
SetupIconFile=yayachats.ico
UninstallDisplayName=YAYAChats
UninstallDisplayIcon={app}\YAYAChats.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
; An update runs while YAYAChats is open: close it, and open it again after.
CloseApplications=force
RestartApplications=no

[InstallDelete]
; An upgrade over a pre-rename install, in the folder Inno reuses for it,
; must not leave the old executable and icon beside the new ones.
Type: files; Name: "{app}\natizap.exe"
Type: files; Name: "{app}\natizap.ico"
Type: files; Name: "{app}\yayachats.ico"

[Files]
; Cargo builds YAYAChats.exe itself (the [[bin]] name), with the brand
; icon and YAYAChats version information embedded by build.rs, so the
; process, Task Manager and the taskbar all name it YAYAChats. The data
; folder and config files stay natizap, so existing logins and settings
; survive; the AppUserModelID is YAYAChats, so an old taskbar pin must
; be unpinned and re-pinned once to pick up the new icon.
Source: "..\..\target\release\YAYAChats.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"

[Icons]
; The shortcut icon is the executable's own embedded icon, not a loose
; .ico beside it, so a stale icon file can never shadow the new one.
Name: "{autoprograms}\YAYAChats"; Filename: "{app}\YAYAChats.exe"; IconFilename: "{app}\YAYAChats.exe"; AppUserModelID: "YAYAChats"
Name: "{autodesktop}\YAYAChats"; Filename: "{app}\YAYAChats.exe"; IconFilename: "{app}\YAYAChats.exe"; AppUserModelID: "YAYAChats"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Run]
; Without `skipifsilent`, so an update installed silently opens YAYAChats again.
Filename: "{app}\YAYAChats.exe"; Description: "{cm:LaunchProgram,YAYAChats}"; Flags: nowait postinstall

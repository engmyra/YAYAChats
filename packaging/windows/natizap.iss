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
; must not leave the old executable, loose icons or old shortcuts beside
; the new ones: a leftover natizap shortcut in Start or on the desktop
; keeps showing the old icon (and points at an executable that is gone).
; Shortcuts take their icon from YAYAChats.exe itself, where the brand
; icon is embedded, so no loose .ico is installed any more.
Type: files; Name: "{app}\natizap.exe"
Type: files; Name: "{app}\natizap.ico"
Type: files; Name: "{app}\yayachats.ico"
Type: files; Name: "{autoprograms}\natizap.lnk"
Type: files; Name: "{autodesktop}\natizap.lnk"

[Files]
; Cargo still builds natizap.exe; it is installed under the brand name,
; with the brand icon embedded in it. The data folder and config files
; stay natizap, so existing logins and settings survive the rename; the
; AppUserModelID is YAYAChats, matching the running app, so Start, the
; desktop, the taskbar and notifications all group under the brand.
Source: "..\..\target\release\natizap.exe"; DestDir: "{app}"; DestName: "YAYAChats.exe"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"

[Icons]
Name: "{autoprograms}\YAYAChats"; Filename: "{app}\YAYAChats.exe"; IconFilename: "{app}\YAYAChats.exe"; AppUserModelID: "YAYAChats"
Name: "{autodesktop}\YAYAChats"; Filename: "{app}\YAYAChats.exe"; IconFilename: "{app}\YAYAChats.exe"; AppUserModelID: "YAYAChats"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Run]
; Without `skipifsilent`, so an update installed silently opens YAYAChats again.
Filename: "{app}\YAYAChats.exe"; Description: "{cm:LaunchProgram,YAYAChats}"; Flags: nowait postinstall

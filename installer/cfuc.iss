; SPDX-License-Identifier: GPL-3.0-or-later
; Copyright (C) 2026 f0rsieXD
;
; Inno Setup script for the CFUC installer.
; Build it with tools\build-installer.ps1 (it passes the version from Cargo.toml).

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#define AppName "CFUC"
#define AppFullName "Computer Fan Universal Controller"
#define AppPublisher "f0rsieXD"
#define AppURL "https://github.com/f0rsieXD/CFUC"

[Setup]
; The AppId identifies this program to Windows across versions: never change it.
AppId={{59659517-E715-45A5-BDA0-8096B9190480}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppFullName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
AppComments={#AppFullName}: fan control and RGB lighting for Windows
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
InfoBeforeFile=READ-ME-FIRST.txt
OutputDir=..\dist\installer
OutputBaseFilename=CFUC-Setup-{#AppVersion}
SetupIconFile=..\assets\logo\cfuc-logo.ico
UninstallDisplayIcon={app}\cfuc-logo.ico
UninstallDisplayName={#AppFullName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; CFUC itself needs administrator rights, so the installer asks for them once.
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
; CFUC hides to the tray when its window is closed, so the usual "close the
; application" mechanism does not work: it is asked to quit explicitly below.
CloseApplications=no
RestartApplications=no
VersionInfoVersion={#AppVersion}.0
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppFullName} Setup
VersionInfoProductName={#AppFullName}
VersionInfoProductVersion={#AppVersion}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked
Name: "autostart"; Description: "&Start CFUC with Windows (hidden in the tray, no permission prompt)"; GroupDescription: "Startup:"; Flags: unchecked

[Files]
Source: "..\target\release\cfuc.exe"; DestDir: "{app}"; DestName: "CFUC.exe"; Flags: ignoreversion
Source: "..\target\release\cfuc-diag.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\logo\cfuc-logo.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\NOTICE.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_LICENSES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\PRIVACY.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\pawnio\README.md"; DestDir: "{app}\licenses"; DestName: "PawnIO-modules.md"; Flags: ignoreversion
Source: "..\assets\pawnio\COPYING"; DestDir: "{app}\licenses"; DestName: "PawnIO-modules-LGPL-2.1.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\CFUC.exe"; IconFilename: "{app}\cfuc-logo.ico"; Comment: "{#AppFullName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\CFUC.exe"; IconFilename: "{app}\cfuc-logo.ico"; Comment: "{#AppFullName}"; Tasks: desktopicon

[Run]
Filename: "{app}\CFUC.exe"; Parameters: "--enable-autostart"; StatusMsg: "Setting up Start with Windows..."; Flags: runhidden waituntilterminated; Tasks: autostart
; The PawnIO driver is separate software that is NOT bundled: offer to fetch it from its publisher.
Filename: "{cmd}"; Parameters: "/c winget install --id namazso.PawnIO --exact --accept-package-agreements --accept-source-agreements & echo. & pause"; Description: "Install the PawnIO driver now (needed for motherboard fans; downloaded with winget)"; Flags: postinstall skipifsilent; Check: NeedsPawnIO and WingetAvailable
Filename: "https://pawnio.eu"; Description: "Open pawnio.eu to download the PawnIO driver (needed for motherboard fans)"; Flags: postinstall shellexec skipifsilent; Check: NeedsPawnIO and not WingetAvailable
; Versions before 2.1.0 are blocked by FACEIT's anti-cheat, so an old driver is worth updating.
Filename: "{cmd}"; Parameters: "/c winget upgrade --id namazso.PawnIO --exact --accept-package-agreements --accept-source-agreements & echo. & pause"; Description: "Update the PawnIO driver (the installed version is blocked by FACEIT's anti-cheat)"; Flags: postinstall skipifsilent; Check: PawnIOIsOutdated and WingetAvailable
Filename: "https://pawnio.eu"; Description: "Open pawnio.eu to update the PawnIO driver (the installed version is blocked by FACEIT's anti-cheat)"; Flags: postinstall shellexec skipifsilent; Check: PawnIOIsOutdated and not WingetAvailable
Filename: "{app}\CFUC.exe"; Description: "Start CFUC"; Flags: postinstall nowait skipifsilent

[UninstallRun]
; Fans go back to the BIOS / graphics card and stopped services restart when CFUC quits.
Filename: "{app}\CFUC.exe"; Parameters: "--quit"; RunOnceId: "QuitCFUC"; Flags: runhidden waituntilterminated
Filename: "{cmd}"; Parameters: "/c ping -n 4 127.0.0.1 >nul"; RunOnceId: "WaitForCFUC"; Flags: runhidden waituntilterminated
Filename: "{app}\CFUC.exe"; Parameters: "--disable-autostart"; RunOnceId: "RemoveStartupEntry"; Flags: runhidden waituntilterminated

[Code]
function NeedsPawnIO: Boolean;
begin
  Result := not RegKeyExists(HKEY_LOCAL_MACHINE, 'SYSTEM\CurrentControlSet\Services\PawnIO');
end;

function PawnIOIsOutdated: Boolean;
var
  Text: String;
  Installed, Minimum: Int64;
begin
  { PawnIO releases before 2.1.0 are blocked by FACEIT's anti-cheat. When the version
    cannot be read, nothing is offered. }
  Result := False;
  if RegQueryStringValue(HKLM64, 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO', 'DisplayVersion', Text) then
    if StrToVersion(Text, Installed) and StrToVersion('2.1.0', Minimum) then
      Result := ComparePackedVersion(Installed, Minimum) < 0;
end;

function WingetAvailable: Boolean;
begin
  Result := FileExists(ExpandConstant('{localappdata}\Microsoft\WindowsApps\winget.exe'));
end;

procedure QuitRunningApp;
var
  ResultCode: Integer;
begin
  { Asks a running copy to exit (hands the fans back first). Does nothing when none runs. }
  if Exec(ExpandConstant('{app}\CFUC.exe'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    Sleep(3000);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  { Upgrading: the old program must not be running while its files are replaced. }
  if FileExists(ExpandConstant('{app}\CFUC.exe')) then
    QuitRunningApp;
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Dir: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    Dir := ExpandConstant('{userappdata}\CFUC');
    if DirExists(Dir) and (not UninstallSilent) then
      if MsgBox('Also delete your CFUC settings (fan curves, lighting and fan measurements)?' + #13#10 + #13#10 +
                'They are stored in ' + Dir + '. Choose No to keep them for a future installation.',
                mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
        DelTree(Dir, True, True, True);
  end;
end;

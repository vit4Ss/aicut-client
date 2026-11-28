; AICut installer (Inno Setup 6). Built by CI:
;   ISCC /DAppVersion=0.12.57 /DSourceDir=..\package /DOutputDir=..\dist installer\aicut.iss
; Installs per user (no admin prompt) into %LOCALAPPDATA%\Programs\AICut. Projects, the 素材库 and settings live
; elsewhere (Documents\AICut, AppData) and are kept on uninstall and update.
;
; The in-app updater (src/core/update.rs) runs this with
;   /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /CLOSEAPPLICATIONS /RELAUNCH=1
; and AICut is started again at the end.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\package"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

[Setup]
AppId={{4C34FF09-88F2-4709-A58C-E630D04C86CA}
AppName=AICut
AppVersion={#AppVersion}
AppVerName=AICut {#AppVersion}
AppPublisher=AICut
VersionInfoVersion={#AppVersion}
VersionInfoProductName=AICut
VersionInfoDescription=AICut 安装程序
DefaultDirName={autopf}\AICut
DefaultGroupName=AICut
DisableProgramGroupPage=yes
DisableDirPage=auto
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir={#OutputDir}
OutputBaseFilename=AICut-Setup-{#AppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
UninstallDisplayName=AICut
UninstallDisplayIcon={app}\aicut.exe
; close a running AICut (Restart Manager) before files are replaced
CloseApplications=force
RestartApplications=no
SetupLogging=yes

[Languages]
Name: "chs"; MessagesFile: "ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "在桌面创建快捷方式"; GroupDescription: "快捷方式："

[InstallDelete]
; FFmpeg used to live in a subfolder; it now sits next to aicut.exe. Old FFmpeg DLLs go too, so a newer
; build's DLL names (avcodec-63.dll …) never mix with stale ones.
Type: filesandordirs; Name: "{app}\ffmpeg"
Type: files; Name: "{app}\av*.dll"
Type: files; Name: "{app}\sw*.dll"

[Files]
Source: "{#SourceDir}\aicut.exe"; DestDir: "{app}"; Flags: ignoreversion
; FFmpeg (LGPL shared build): DLLs linked by aicut.exe, ffmpeg.exe / ffprobe.exe for export
Source: "{#SourceDir}\*.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\ffmpeg.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\ffprobe.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\FFmpeg-LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\使用说明.txt"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{autoprograms}\AICut"; Filename: "{app}\aicut.exe"
Name: "{autodesktop}\AICut"; Filename: "{app}\aicut.exe"; Tasks: desktopicon

[Run]
; interactive install: the usual 「运行 AICut」 box on the last page
Filename: "{app}\aicut.exe"; Description: "运行 AICut"; Flags: nowait postinstall skipifsilent
; silent update from inside AICut: start it again
Filename: "{app}\aicut.exe"; Flags: nowait; Check: Relaunch

[UninstallDelete]
Type: dirifempty; Name: "{app}"

[Code]
function Relaunch: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

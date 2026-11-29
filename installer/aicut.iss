; AICut installer (Inno Setup 6). Built by CI:
;   ISCC /DAppVersion=0.12.57 /DSourceDir=..\package /DOutputDir=..\dist installer\aicut.iss
; Installs per user (no admin prompt) into %LOCALAPPDATA%\Programs\AICut. Projects, the 素材库 and settings live
; elsewhere (Documents\AICut, AppData) and are kept on uninstall and update.
;
; A first install asks where new projects, the 素材库 and the cache go, the 外观 and whether to update
; automatically, and leaves the answers in %APPDATA%\AICut\install.ini, which AICut reads once on its first start
; (src/core/store.rs). Silent installs take /PROJECTSDIR= /LIBRARYDIR= /CACHEDIR= /THEME=system|dark|light.
; .aicut project files open with AICut.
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
; .aicut files open with AICut
ChangesAssociations=yes

[Languages]
Name: "chs"; MessagesFile: "ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "在桌面创建快捷方式"; GroupDescription: "快捷方式："
Name: "autoupdate"; Description: "有新版本时自动下载，下次打开时安装（推荐）"; GroupDescription: "更新："; Check: FreshInstall

[Registry]
; double-clicking a project file (项目文件夹\名字.aicut) opens it in AICut
Root: HKA; Subkey: "Software\Classes\.aicut"; ValueType: string; ValueName: ""; ValueData: "AICut.Project"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\AICut.Project"; ValueType: string; ValueName: ""; ValueData: "AICut 项目"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\AICut.Project\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\aicut.exe,0"
Root: HKA; Subkey: "Software\Classes\AICut.Project\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\aicut.exe"" ""%1"""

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
; libmpv (LGPL build) plays footage in 原片回看; its DLL comes with *.dll above
Source: "{#SourceDir}\mpv-LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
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
var
  DirPage: TInputDirWizardPage;
  LookPage: TInputOptionWizardPage;
  Fresh: Boolean;

function Relaunch: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

{ %APPDATA%\AICut: aicut.db (settings, project list) and install.ini }
function DataDir: String;
begin
  Result := ExpandConstant('{userappdata}\AICut');
end;

{ AICut has not been used on this account yet: ask about folders and settings }
function FreshInstall: Boolean;
begin
  Result := Fresh;
end;

function ParamOr(Name, Default: String): String;
begin
  Result := ExpandConstant('{param:' + Name + '|}');
  if Result = '' then
    Result := Default;
end;

function InitializeSetup: Boolean;
begin
  Fresh := not FileExists(DataDir + '\aicut.db');
  Result := True;
end;

procedure InitializeWizard;
var
  Theme: String;
begin
  DirPage := CreateInputDirPage(wpSelectDir, '选择文件夹', '项目、素材库和缓存放在哪里？',
    '都可以以后在 AICut 的「设置」里改。每个项目是一个单独的文件夹，新建时还可以另选位置。' + #13#10 +
    '素材和缓存会越来越大，可以放在空间大的盘（比如 D 盘）。', False, '');
  DirPage.Add('新项目默认放在：');
  DirPage.Add('素材库（导入、下载的视频和图片）：');
  DirPage.Add('缓存（缩略图、波形、预览，删掉会重新生成）：');
  DirPage.Values[0] := ParamOr('PROJECTSDIR', ExpandConstant('{userdocs}\AICut\Projects'));
  DirPage.Values[1] := ParamOr('LIBRARYDIR', ExpandConstant('{userdocs}\AICut\素材库'));
  DirPage.Values[2] := ParamOr('CACHEDIR', ExpandConstant('{localappdata}\AICut\cache'));

  LookPage := CreateInputOptionPage(DirPage.ID, '基础设置', '界面用哪种外观？', '以后可以在「设置 · 通用」里改。', True, False);
  LookPage.Add('跟随系统（Windows 是深色就用深色，浅色就用浅色）');
  LookPage.Add('深色');
  LookPage.Add('浅色');
  Theme := ParamOr('THEME', 'system');
  if Theme = 'dark' then
    LookPage.SelectedValueIndex := 1
  else if Theme = 'light' then
    LookPage.SelectedValueIndex := 2
  else
    LookPage.SelectedValueIndex := 0;
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  { an update or a reinstall keeps what the user already set up in AICut }
  Result := (not Fresh) and ((PageID = DirPage.ID) or (PageID = LookPage.ID));
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Lines: TArrayOfString;
  Theme, Auto: String;
begin
  if (CurStep = ssPostInstall) and Fresh then
  begin
    case LookPage.SelectedValueIndex of
      1: Theme := 'dark';
      2: Theme := 'light';
    else
      Theme := 'system';
    end;
    if WizardIsTaskSelected('autoupdate') then
      Auto := '1'
    else
      Auto := '0';
    SetArrayLength(Lines, 5);
    Lines[0] := 'projects=' + DirPage.Values[0];
    Lines[1] := 'library=' + DirPage.Values[1];
    Lines[2] := 'cache=' + DirPage.Values[2];
    Lines[3] := 'theme=' + Theme;
    Lines[4] := 'auto_update=' + Auto;
    ForceDirectories(DataDir);
    if not SaveStringsToUTF8File(DataDir + '\install.ini', Lines, False) then
      Log('could not write ' + DataDir + '\install.ini');
  end;
end;

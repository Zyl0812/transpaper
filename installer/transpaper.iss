; TransPaper Windows 安装脚本（Inno Setup 6）
; 通过 ISCC 传入参数：
;   ISCC /DAppVersion=0.1.0 /DBinDir=..\target\dist /DOutputDir=..\target\release-artifacts installer\transpaper.iss

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

#ifndef BinDir
  #define BinDir "..\target\dist"
#endif

#ifndef OutputDir
  #define OutputDir "..\target\release-artifacts"
#endif

#define AppName "TransPaper"
#define AppIdName "transpaper"
#define AppExeName "transpaper.exe"
#define CliExeName "transpaper-cli.exe"
#define AppURL "https://github.com/Zyl0812/transpaper"
#define AppPublisher "TransPaper"

[Setup]
; 固定 GUID，保证后续版本覆盖安装可正确识别并升级
AppId={{8E7B4C2A-6F31-4B8D-9A15-2C4E7F8A9B01}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
AllowNoIcons=yes
; 默认按当前用户安装（无需管理员权限），用户也可选择为所有用户安装
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename=transpaper-v{#AppVersion}-windows-x86_64-setup
SetupIconFile=..\apps\desktop\icons\app.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
DisableProgramGroupPage=yes
ChangesAssociations=yes
ChangesEnvironment=yes
CloseApplications=yes
RestartApplications=no
VersionInfoVersion={#AppVersion}.0
VersionInfoProductName={#AppName}
VersionInfoDescription={#AppName} 安装程序

[Languages]
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
chinesesimplified.TaskDesktopIcon=创建桌面快捷方式
chinesesimplified.TaskPdfAssoc=注册为 PDF「打开方式」候选应用（之后可在系统设置中设为默认）
chinesesimplified.TaskProtocol=注册 transpaper:// 协议（支持 Chrome 扩展一键唤起）
chinesesimplified.TaskAddPath=将安装目录添加到 PATH（可在命令行直接使用 transpaper-cli）
chinesesimplified.GroupIntegration=系统集成：
chinesesimplified.LaunchApp=立即启动 {#AppName}

english.TaskDesktopIcon=Create a desktop shortcut
english.TaskPdfAssoc=Register as a PDF "Open with" candidate app
english.TaskProtocol=Register transpaper:// URL protocol (for Chrome extension)
english.TaskAddPath=Add install directory to PATH (enables transpaper-cli in terminal)
english.GroupIntegration=System integration:
english.LaunchApp=Launch {#AppName}

[Tasks]
Name: "desktopicon"; Description: "{cm:TaskDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "pdfassoc"; Description: "{cm:TaskPdfAssoc}"; GroupDescription: "{cm:GroupIntegration}"
Name: "protocol"; Description: "{cm:TaskProtocol}"; GroupDescription: "{cm:GroupIntegration}"
Name: "addpath"; Description: "{cm:TaskAddPath}"; GroupDescription: "{cm:GroupIntegration}"

[Files]
Source: "{#BinDir}\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\{#CliExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\extension\*"; DestDir: "{app}\extension"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Registry]
; PDF 文件关联候选（与 apps/desktop/src/default_app.rs 保持一致）
Root: HKA; Subkey: "Software\Classes\{#AppIdName}.pdf"; ValueType: string; ValueName: ""; ValueData: "PDF 文档"; Flags: uninsdeletekey; Tasks: pdfassoc
Root: HKA; Subkey: "Software\Classes\{#AppIdName}.pdf\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExeName}"",0"; Tasks: pdfassoc
Root: HKA; Subkey: "Software\Classes\{#AppIdName}.pdf\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExeName}"" ""%1"""; Tasks: pdfassoc
Root: HKA; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "{#AppIdName}.pdf"; ValueData: ""; Flags: uninsdeletevalue; Tasks: pdfassoc
Root: HKA; Subkey: "Software\{#AppIdName}\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#AppName}"; Flags: uninsdeletekey; Tasks: pdfassoc
Root: HKA; Subkey: "Software\{#AppIdName}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "双栏对照阅读英文 PDF"; Tasks: pdfassoc
Root: HKA; Subkey: "Software\{#AppIdName}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pdf"; ValueData: "{#AppIdName}.pdf"; Tasks: pdfassoc
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#AppName}"; ValueData: "Software\{#AppIdName}\Capabilities"; Flags: uninsdeletevalue; Tasks: pdfassoc

; 浏览器深链接协议 transpaper://（与 apps/desktop/src/link.rs 保持一致）
Root: HKA; Subkey: "Software\Classes\{#AppIdName}"; ValueType: string; ValueName: ""; ValueData: "URL:{#AppName}"; Flags: uninsdeletekey; Tasks: protocol
Root: HKA; Subkey: "Software\Classes\{#AppIdName}"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""; Tasks: protocol
Root: HKA; Subkey: "Software\Classes\{#AppIdName}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExeName}"" -- ""%1"""; Tasks: protocol

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchApp}"; Flags: nowait postinstall skipifsilent

[Code]
function EnvRootKey: Integer;
begin
  if IsAdminInstallMode then
    Result := HKEY_LOCAL_MACHINE
  else
    Result := HKEY_CURRENT_USER;
end;

function EnvSubKey: string;
begin
  if IsAdminInstallMode then
    Result := 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
  else
    Result := 'Environment';
end;

function PathContainsDir(const PathValue, Dir: string): Boolean;
var
  UpperPath, UpperDir: string;
begin
  UpperPath := ';' + Uppercase(PathValue) + ';';
  UpperDir := Uppercase(RemoveBackslashUnlessRoot(Dir));
  Result := (Pos(';' + UpperDir + ';', UpperPath) > 0) or
            (Pos(';' + UpperDir + '\;', UpperPath) > 0);
end;

procedure AddDirToPath(const Dir: string);
var
  CurrentPath, CleanDir: string;
begin
  CleanDir := RemoveBackslashUnlessRoot(Dir);
  if not RegQueryStringValue(EnvRootKey, EnvSubKey, 'Path', CurrentPath) then
    CurrentPath := '';
  if PathContainsDir(CurrentPath, CleanDir) then
    Exit;
  if (CurrentPath <> '') and (CurrentPath[Length(CurrentPath)] <> ';') then
    CurrentPath := CurrentPath + ';';
  CurrentPath := CurrentPath + CleanDir;
  RegWriteExpandStringValue(EnvRootKey, EnvSubKey, 'Path', CurrentPath);
end;

procedure RemoveDirFromPath(const Dir: string);
var
  CurrentPath, CleanDir, Segment, NewPath: string;
  P: Integer;
begin
  if not RegQueryStringValue(EnvRootKey, EnvSubKey, 'Path', CurrentPath) then
    Exit;
  if not PathContainsDir(CurrentPath, Dir) then
    Exit;
  CleanDir := Uppercase(RemoveBackslashUnlessRoot(Dir));
  NewPath := '';
  while CurrentPath <> '' do
  begin
    P := Pos(';', CurrentPath);
    if P > 0 then
    begin
      Segment := Copy(CurrentPath, 1, P - 1);
      Delete(CurrentPath, 1, P);
    end
    else
    begin
      Segment := CurrentPath;
      CurrentPath := '';
    end;
    if (Segment <> '') and (Uppercase(RemoveBackslashUnlessRoot(Segment)) <> CleanDir) then
    begin
      if NewPath <> '' then
        NewPath := NewPath + ';';
      NewPath := NewPath + Segment;
    end;
  end;
  RegWriteExpandStringValue(EnvRootKey, EnvSubKey, 'Path', NewPath);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addpath') then
    AddDirToPath(ExpandConstant('{app}'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveDirFromPath(ExpandConstant('{app}'));
end;

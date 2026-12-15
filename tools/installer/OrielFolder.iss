#ifndef Identity
  #error Missing /DIdentity
#endif
#ifndef AppVersion
  #error Missing /DAppVersion
#endif
#ifndef Payload
  #error Missing /DPayload
#endif
#ifndef Output
  #error Missing /DOutput
#endif
#ifndef MainExe
  #error Missing /DMainExe
#endif
#ifndef DisplayName
  #error Missing /DDisplayName
#endif
#ifndef Aumid
  #error Missing /DAumid
#endif
#ifndef RunValueName
  #error Missing /DRunValueName
#endif
#ifndef MutexName
  #error Missing /DMutexName
#endif
#ifndef DataDirName
  #error Missing /DDataDirName
#endif
#if (AppVersion == "") || (Payload == "") || (Output == "") || (MainExe == "") || (DisplayName == "") || \
    (Aumid == "") || (RunValueName == "") || (MutexName == "") || (DataDirName == "")
  #error Empty installer definition
#endif

; AppId 发布后永远不能改。Dev 和 Release 分别保留自己的升级及卸载记录。
#if Identity == "Dev"
  #define ProductId "0CB0E605-C65B-4C45-B4CC-30759391575C"
  #define ClassesRoot "Software\OrielFolderDevTest\m10-2\Classes"
  ; 快捷方式仍用日常 Dev 的 Aumid。卸载只清理 m10test 作用域的跳转列表。
  #define JumpListAumid Aumid + ".scope-m10test"
#elif Identity == "Release"
  #define ProductId "C0DC1E62-1BE8-43CD-AE5D-4ACAC85F009F"
  #define ClassesRoot "Software\Classes"
  #define JumpListAumid Aumid
#else
  #error Identity must be Dev or Release
#endif

[Setup]
AppId={{{#ProductId}}
AppName={#DisplayName}
AppVersion={#AppVersion}
AppPublisher=OrielFolder
VersionInfoVersion={#AppVersion}.0
SetupIconFile=..\..\assets\product-icons\blue.ico
UninstallDisplayIcon={app}\{#MainExe}
PrivilegesRequired=lowest
DefaultDirName={autopf}\{#DisplayName}
SetupArchitecture=x64
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
DiskSpanning=no
DisableProgramGroupPage=yes
UsePreviousAppDir=yes
CloseApplications=no
#if Identity == "Dev"
AppMutex={#MutexName},{#MutexName}.scope-m10test
#else
AppMutex={#MutexName}
#endif
LanguageDetectionMethod=uilanguage
ShowLanguageDialog=no
UsePreviousLanguage=no
OutputDir={#Output}
OutputBaseFilename={#DataDirName}-{#AppVersion}-x64-Setup

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "zhCN"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
Name: "zhTW"; MessagesFile: "compiler:Languages\ChineseTraditional.isl"
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "ko"; MessagesFile: "compiler:Languages\Korean.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "ptBR"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "pl"; MessagesFile: "compiler:Languages\Polish.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:DesktopShortcut}"; Flags: unchecked

[Files]
Source: "{#Payload}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#DisplayName}"; Filename: "{app}\{#MainExe}"; AppUserModelID: "{#Aumid}"
Name: "{autodesktop}\{#DisplayName}"; Filename: "{app}\{#MainExe}"; AppUserModelID: "{#Aumid}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\{#MainExe}"; ValueType: string; ValueName: ""; ValueData: "{app}\{#MainExe}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\{#MainExe}"; ValueType: string; ValueName: "Path"; ValueData: "{app}"

[Run]
Filename: "{app}\{#MainExe}"; Description: "{cm:LaunchApp,{#DisplayName}}"; Flags: postinstall nowait skipifsilent

[UninstallDelete]
Type: dirifempty; Name: "{app}"

[CustomMessages]
en.DesktopShortcut=Create a desktop shortcut
en.LaunchApp=Launch %1
en.DataKept=Your data has been kept in this folder:%n%1
en.UnsafeDir=Choose a folder whose path can be checked and contains no links or junctions.
zhCN.DesktopShortcut=创建桌面快捷方式
zhCN.LaunchApp=启动 %1
zhCN.DataKept=您的数据仍保留在以下文件夹中。%n%1
zhCN.UnsafeDir=请选择路径可验证且不含符号链接或目录联接的文件夹。
zhTW.DesktopShortcut=建立桌面捷徑
zhTW.LaunchApp=啟動 %1
zhTW.DataKept=您的資料仍保留在下列資料夾中。%n%1
zhTW.UnsafeDir=請選擇路徑可驗證且不含符號連結或目錄接合點的資料夾。
ja.DesktopShortcut=デスクトップにショートカットを作成する
ja.LaunchApp=%1 を起動する
ja.DataKept=ユーザーデータは次のフォルダーに残っています。%n%1
ja.UnsafeDir=パスを確認でき、シンボリックリンクやジャンクションを含まないフォルダーを選択してください。
ko.DesktopShortcut=바탕 화면에 바로 가기 만들기
ko.LaunchApp=%1 실행
ko.DataKept=사용자 데이터는 다음 폴더에 남아 있습니다.%n%1
ko.UnsafeDir=경로를 확인할 수 있고 심볼릭 링크나 정션이 없는 폴더를 선택하세요.
de.DesktopShortcut=Desktopverknüpfung erstellen
de.LaunchApp=%1 starten
de.DataKept=Ihre Daten bleiben in diesem Ordner erhalten:%n%1
de.UnsafeDir=Wählen Sie einen Ordner mit einem überprüfbaren Pfad ohne symbolische Links oder Verzeichnisverbindungen.
fr.DesktopShortcut=Créer un raccourci sur le bureau
fr.LaunchApp=Lancer %1
fr.DataKept=Vos données sont conservées dans ce dossier :%n%1
fr.UnsafeDir=Choisissez un dossier dont le chemin peut être vérifié et ne contient ni lien symbolique ni jonction.
es.DesktopShortcut=Crear un acceso directo en el escritorio
es.LaunchApp=Iniciar %1
es.DataKept=Sus datos se conservan en esta carpeta:%n%1
es.UnsafeDir=Elija una carpeta cuya ruta se pueda verificar y no contenga enlaces simbólicos ni puntos de unión.
ptBR.DesktopShortcut=Criar um atalho na área de trabalho
ptBR.LaunchApp=Iniciar %1
ptBR.DataKept=Seus dados foram mantidos nesta pasta:%n%1
ptBR.UnsafeDir=Escolha uma pasta cujo caminho possa ser verificado e não contenha links simbólicos nem junções.
pl.DesktopShortcut=Utwórz skrót na pulpicie
pl.LaunchApp=Uruchom %1
pl.DataKept=Dane użytkownika zostały zachowane w tym folderze:%n%1
pl.UnsafeDir=Wybierz folder, którego ścieżkę można sprawdzić i który nie zawiera dowiązań symbolicznych ani punktów połączenia.

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  ApprovedKey = 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run';
  RunName = '{#RunValueName}';
  ClassesKey = '{#ClassesRoot}';
  SHCNE_ASSOCCHANGED = $08000000;
  SHCNF_IDLIST = 0;
  SHCNF_FLUSH = $1000;
  CLSID_DestinationList = '{77F10CF0-3DB5-4966-B520-B7C54FD35ED6}';

type
  ICustomDestinationList = interface(IUnknown)
    '{6332DEBF-87B5-4670-90C0-5E57B408A49E}'
    { Unused vtable slots in ShObjIdl_core.h order. }
    procedure SetAppID;
    procedure BeginList;
    procedure AppendCategory;
    procedure AppendKnownCategory;
    procedure AddUserTasks;
    procedure CommitList;
    procedure GetRemovedDestinations;
    procedure DeleteList(AppID: String); safecall;
  end;

function GetFileAttributes(Path: String): Cardinal;
  external 'GetFileAttributesW@kernel32.dll stdcall';
function RegGetValue(Key: HKEY; SubKey, Name: String; Flags: Cardinal;
  Kind, Data, Size: UINT_PTR): Longint;
  external 'RegGetValueW@advapi32.dll stdcall';
function DeleteLeafKey(Key: HKEY; SubKey: String): Longint;
  external 'RegDeleteKeyW@advapi32.dll stdcall';
procedure SHChangeNotify(Event: Longint; Flags: Cardinal; Item1, Item2: UINT_PTR);
  external 'SHChangeNotify@shell32.dll stdcall';

function SafeInstallDir(Path: String): Boolean;
var
  Parent: String;
  Attr, Err: Cardinal;
begin
  Result := False;
  Path := RemoveBackslashUnlessRoot(ExpandFileName(Path));
  while Path <> '' do begin
    Attr := GetFileAttributes(Path);
    if Attr = $FFFFFFFF then begin
      Err := DLLGetLastError;
      { New directories may not exist yet. Fail closed on other errors. }
      if (Err <> 2) and (Err <> 3) then Exit;
    end else if (Attr and $400) <> 0 then Exit;
    Parent := ExtractFileDir(Path);
    if Parent = Path then Break;
    Path := Parent;
  end;
  Result := True;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if CurPageID = wpSelectDir then begin
    Result := SafeInstallDir(WizardDirValue);
    if not Result and not WizardSilent then
      MsgBox(CustomMessage('UnsafeDir'), mbError, MB_OK);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not SafeInstallDir(ExpandConstant('{app}')) then
    Result := CustomMessage('UnsafeDir');
end;

function IsInstalledExe(Path: String): Boolean;
begin
  Result := False;
  if (Pos('"', Path) <> 0) or (Pos(#13, Path) <> 0) or (Pos(#10, Path) <> 0) then Exit;
  StringChangeEx(Path, '/', '\', True);
  if Copy(Path, 1, 4) = '\\?\' then Delete(Path, 1, 4);
  if (Copy(Path, 2, 2) <> ':\') and (Copy(Path, 1, 2) <> '\\') then Exit;
  Result := PathSame(ExpandFileName(Path), ExpandFileName(ExpandConstant('{app}\{#MainExe}')));
end;

function RunPointsHere(Command: String): Boolean;
var
  I: Integer;
begin
  { autostart::run_command quotes argv[0], then adds --startup and optional Dev args. }
  Result := False;
  Command := Trim(Command);
  if Command = '' then Exit;
  if Command[1] = '"' then begin
    Delete(Command, 1, 1);
    I := Pos('"', Command);
    if I = 0 then Exit;
    if I < Length(Command) then
      if (Command[I+1] <> ' ') and (Command[I+1] <> #9) then Exit;
  end else begin
    I := 1;
    while I <= Length(Command) do begin
      if (Command[I] = ' ') or (Command[I] = #9) then Break;
      I := I + 1;
    end;
  end;
  Result := IsInstalledExe(Copy(Command, 1, I-1));
end;

procedure RemoveStartup;
var
  Command: String;
  Status: Longint;
begin
  if RegQueryStringValue(HKCU, RunKey, RunName, Command) then begin
    if not RunPointsHere(Command) then begin
      Log('R1: Run points elsewhere or is malformed. Both values retained.');
      Exit;
    end;
    if not RegDeleteValue(HKCU, RunKey, RunName) then begin
      Log('R1: failed to delete Run. StartupApproved retained.');
      Exit;
    end;
    Log('R1: removed Run.');
  end else begin
    { Only ERROR_FILE_NOT_FOUND / ERROR_PATH_NOT_FOUND prove absence.
      RRF_RT_ANY or RRF_NOEXPAND, no output buffer. }
    Status := RegGetValue(HKCU, RunKey, RunName, $1000FFFF, 0, 0, 0);
    if (Status <> 2) and (Status <> 3) then begin
      Log(Format('R1: could not verify Run absence (%d). Both values retained.', [Status]));
      Exit;
    end;
  end;
  if not RegDeleteValue(HKCU, ApprovedKey, RunName) then
    Log('R1: StartupApproved missing or deletion failed.');
end;

function OwnedCommand(Key: String): Boolean;
var
  Names: TArrayOfString;
  Command, Delegate: String;
begin
  Result := False;
  if not RegGetSubkeyNames(HKCU, Key, Names) then Exit;
  if GetArrayLength(Names) <> 0 then Exit;
  if not RegGetValueNames(HKCU, Key, Names) then Exit;
  if GetArrayLength(Names) <> 2 then Exit;
  if not RegQueryStringValue(HKCU, Key, '', Command) then Exit;
  if not RegQueryStringValue(HKCU, Key, 'DelegateExecute', Delegate) then Exit;
  if Delegate <> '' then Exit;
  { default_fm::set_at writes exactly "<absolute exe>" "%1". }
  if Copy(Command, 1, 1) <> '"' then Exit;
  if Copy(Command, Length(Command)-5, 6) <> '" "%1"' then Exit;
  Result := IsInstalledExe(Copy(Command, 2, Length(Command)-7));
end;

procedure RestoreClass(ClassName: String; var Changed: Boolean);
var
  OpenKey, CommandKey: String;
  Values, Subkeys: TArrayOfString;
  Whole: Boolean;
begin
  OpenKey := ClassesKey + '\' + ClassName + '\shell\open';
  CommandKey := OpenKey + '\command';
  { default_fm::delete_open preserves open if it has other metadata or verbs. }
  if not RegGetValueNames(HKCU, OpenKey, Values) or
     not RegGetSubkeyNames(HKCU, OpenKey, Subkeys) then begin
    Log('R2: missing or unreadable open key for ' + ClassName);
    Exit;
  end;
  Whole := (GetArrayLength(Values) = 0) and (GetArrayLength(Subkeys) = 1);
  if Whole then Whole := CompareText(Subkeys[0], 'command') = 0;
  if not OwnedCommand(CommandKey) then begin
    Log('R2: command missing, unreadable or not owned for ' + ClassName);
    Exit;
  end;
  { Never recurse, even if another process added a child after inspection. }
  if DeleteLeafKey(HKCU, CommandKey) <> 0 then begin
    Log('R2: failed to remove command for ' + ClassName);
    Exit;
  end;
  Changed := True;
  Log('R2: removed command for ' + ClassName);
  if Whole then
    if not RegDeleteKeyIfEmpty(HKCU, OpenKey) then
      Log('R2: open not empty or deletion failed for ' + ClassName);
end;

procedure RestoreClasses;
var
  Classes: TArrayOfString;
  I: Integer;
  Changed: Boolean;
begin
  Changed := False;
  Classes := ['Folder', 'Directory', 'Drive'];
  for I := 0 to GetArrayLength(Classes)-1 do begin
    try
      RestoreClass(Classes[I], Changed);
    except
      Log('R2: ' + Classes[I] + ': ' + GetExceptionMessage);
    end;
  end;
  if Changed then
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST or SHCNF_FLUSH, 0, 0);
end;

procedure RemoveJumpList;
var
  Obj: IUnknown;
  List: ICustomDestinationList;
begin
  Obj := CreateComObject(StringToGuid(CLSID_DestinationList));
  List := ICustomDestinationList(Obj);
  List.DeleteList('{#JumpListAumid}');
  Log('R3: DeleteList succeeded.');
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then begin
    try
      RemoveStartup;
    except
      Log('R1: ' + GetExceptionMessage);
    end;
    try
      RestoreClasses;
    except
      Log('R2: ' + GetExceptionMessage);
    end;
    try
      RemoveJumpList;
    except
      Log('R3: ' + GetExceptionMessage);
    end;
  end else if (CurUninstallStep = usDone) and not UninstallSilent and
      DirExists(ExpandConstant('{localappdata}\{#DataDirName}')) then
    MsgBox(FmtMessage(CustomMessage('DataKept'), [ExpandConstant('{localappdata}\{#DataDirName}')]),
      mbInformation, MB_OK);
end;

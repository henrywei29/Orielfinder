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
#ifndef HubClass
  #error Missing /DHubClass
#endif
#ifndef ExitMessage
  #error Missing /DExitMessage
#endif
#ifndef ThumbsExe
  #error Missing /DThumbsExe
#endif
#ifndef PdfExe
  #error Missing /DPdfExe
#endif
#ifndef OfficeExe
  #error Missing /DOfficeExe
#endif
#ifndef BrowserExe
  #error Missing /DBrowserExe
#endif
#if BrowserExe == ""
  #error Empty BrowserExe
#endif
#ifndef ArchivePrefix
  #error Missing /DArchivePrefix
#endif
#ifndef ArchiveOpen
  #error Missing /DArchiveOpen
#endif
#ifndef ArchivePreview
  #error Missing /DArchivePreview
#endif
#if (HubClass == "") || (ExitMessage == "") || (ThumbsExe == "") || (PdfExe == "") || (OfficeExe == "") || (ArchivePrefix == "") || (ArchiveOpen == "") || (ArchivePreview == "")
  #error Empty process or archive definition
#endif
#if (AppVersion == "") || (Payload == "") || (Output == "") || (MainExe == "") || (DisplayName == "") || \
    (Aumid == "") || (RunValueName == "") || (MutexName == "") || (DataDirName == "")
  #error Empty installer definition
#endif

; AppId 发布后永远不能改。Dev 和 Release 分别保留自己的升级及卸载记录。
#if Identity == "Dev"
  #ifndef DataRoot
    #error Missing Dev DataRoot
  #endif
  #ifndef TempRoot
    #error Missing Dev TempRoot
  #endif
  #if (DataRoot == "") || (TempRoot == "")
    #error Empty Dev cleanup root
  #endif
  #define BrowserRoot "Software\OrielFolderDevTest\m10-2"
  #define BrowserHost "com.orielfolder.downloads_dev"
  #define TargetMutex MutexName + ".scope-m10test"
  #define ProxyDll "OrielFolderDev.FileDialogProxy.dll"
  #define ProxyDll32 "OrielFolderDev.FileDialogProxy32.dll"
  #define TargetHub HubClass + ".scope-m10test"
  #define ProductId "0CB0E605-C65B-4C45-B4CC-30759391575C"
  #define ClassesRoot "Software\OrielFolderDevTest\m10-2\Classes"
  ; 快捷方式仍用日常 Dev 的 Aumid。卸载只清理 m10test 作用域的跳转列表。
  #define JumpListAumid Aumid + ".scope-m10test"
#elif Identity == "Release"
  #define BrowserRoot "Software"
  #define BrowserHost "com.orielfolder.downloads"
  #define TargetMutex MutexName
  #define ProxyDll "OrielFolder.FileDialogProxy.dll"
  #define ProxyDll32 "OrielFolder.FileDialogProxy32.dll"
  #define TargetHub HubClass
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
UsePreviousTasks=yes
CloseApplications=no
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
Name: "browserextension"; Description: "{cm:BrowserTask}"; Flags: unchecked; Check: OfferBrowserSetup
Name: "desktopicon"; Description: "{cm:DesktopShortcut}"; Flags: unchecked

[Files]
Source: "{#Payload}\install-manifest.txt"; DestDir: "{app}"; Flags: ignoreversion
#if Identity == "Dev"
Source: "{#Payload}\{#MainExe}"; DestDir: "{app}"; Flags: ignoreversion; AfterInstall: MaybeTestFailAfterMainExe
Source: "{#Payload}\{#ProxyDll}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Payload}\*"; Excludes: "\install-manifest.txt,\{#MainExe},\{#ProxyDll}"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
#else
Source: "{#Payload}\*"; Excludes: "\install-manifest.txt"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
#endif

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
en.BrowserTask=Install the Edge and Chrome download extension
zhCN.BrowserTask=安装 Edge 和 Chrome 下载插件
zhTW.BrowserTask=安裝 Edge 和 Chrome 下載擴充功能
ja.BrowserTask=Edge と Chrome のダウンロード拡張機能をインストール
ko.BrowserTask=Edge 및 Chrome 다운로드 확장 프로그램 설치
de.BrowserTask=Downloaderweiterung für Edge und Chrome installieren
fr.BrowserTask=Installer l’extension de téléchargement pour Edge et Chrome
es.BrowserTask=Instalar la extensión de descargas para Edge y Chrome
ptBR.BrowserTask=Instalar a extensão de downloads para Edge e Chrome
pl.BrowserTask=Zainstaluj rozszerzenie do pobierania dla Edge i Chrome
en.CloseInstall=OrielFolder or its helper programs are running. Close them and continue installing?
en.CloseUninstall=OrielFolder or its helper programs are running. Close them and continue uninstalling?
en.ExitRetry=Please exit OrielFolder manually, then try again.
en.Downgrade=Version %1 is installed. Installing the older version %2 may affect your settings. Continue?
en.DeleteData=Also delete all OrielFolder data, including settings, favorites, tags, workspaces, connections and passwords, logs, and exported annotations?
en.DesktopShortcut=Create a desktop shortcut
en.LaunchApp=Launch %1
en.DataKept=Your data has been kept in this folder:%n%1
en.UnsafeDir=Choose a folder whose path can be checked and contains no links or junctions.
zhCN.CloseInstall=OrielFolder 或附带程序正在运行。继续将关闭这些程序并安装，是否继续？
zhCN.CloseUninstall=OrielFolder 或附带程序正在运行。继续将关闭这些程序并卸载，是否继续？
zhCN.ExitRetry=请手动退出 OrielFolder 后重试。
zhCN.Downgrade=已安装版本 %1。安装较旧的版本 %2 可能影响现有设置，是否继续？
zhCN.DeleteData=同时删除 OrielFolder 的所有数据（设置、收藏、标签、工作区、连接和密码、日志、批注导出等）？
zhCN.DesktopShortcut=创建桌面快捷方式
zhCN.LaunchApp=启动 %1
zhCN.DataKept=您的数据仍保留在以下文件夹中。%n%1
zhCN.UnsafeDir=请选择路径可验证且不含符号链接或目录联接的文件夹。
zhTW.CloseInstall=OrielFolder 或附帶程式正在執行。要關閉這些程式並繼續安裝嗎？
zhTW.CloseUninstall=OrielFolder 或附帶程式正在執行。要關閉這些程式並繼續解除安裝嗎？
zhTW.ExitRetry=請手動結束 OrielFolder 後再試一次。
zhTW.Downgrade=已安裝版本 %1。安裝較舊的版本 %2 可能影響現有設定，是否繼續？
zhTW.DeleteData=同時刪除 OrielFolder 的所有資料（設定、我的最愛、標籤、工作區、連線與密碼、記錄、匯出的註解等）？
zhTW.DesktopShortcut=建立桌面捷徑
zhTW.LaunchApp=啟動 %1
zhTW.DataKept=您的資料仍保留在下列資料夾中。%n%1
zhTW.UnsafeDir=請選擇路徑可驗證且不含符號連結或目錄接合點的資料夾。
ja.CloseInstall=OrielFolder または付属プログラムが実行中です。終了してインストールを続けますか？
ja.CloseUninstall=OrielFolder または付属プログラムが実行中です。終了してアンインストールを続けますか？
ja.ExitRetry=OrielFolder を手動で終了してから、もう一度お試しください。
ja.Downgrade=バージョン %1 がインストールされています。古いバージョン %2 をインストールすると設定に影響する可能性があります。続けますか？
ja.DeleteData=OrielFolder のすべてのデータ（設定、お気に入り、タグ、ワークスペース、接続とパスワード、ログ、エクスポートした注釈など）も削除しますか？
ja.DesktopShortcut=デスクトップにショートカットを作成する
ja.LaunchApp=%1 を起動する
ja.DataKept=ユーザーデータは次のフォルダーに残っています。%n%1
ja.UnsafeDir=パスを確認でき、シンボリックリンクやジャンクションを含まないフォルダーを選択してください。
ko.CloseInstall=OrielFolder 또는 보조 프로그램이 실행 중입니다. 모두 종료하고 설치를 계속하시겠습니까?
ko.CloseUninstall=OrielFolder 또는 보조 프로그램이 실행 중입니다. 모두 종료하고 제거를 계속하시겠습니까?
ko.ExitRetry=OrielFolder를 직접 종료한 후 다시 시도하세요.
ko.Downgrade=버전 %1이 설치되어 있습니다. 이전 버전 %2을(를) 설치하면 설정에 영향을 줄 수 있습니다. 계속하시겠습니까?
ko.DeleteData=OrielFolder의 모든 데이터(설정, 즐겨찾기, 태그, 작업 영역, 연결 및 암호, 로그, 내보낸 주석 등)도 삭제하시겠습니까?
ko.DesktopShortcut=바탕 화면에 바로 가기 만들기
ko.LaunchApp=%1 실행
ko.DataKept=사용자 데이터는 다음 폴더에 남아 있습니다.%n%1
ko.UnsafeDir=경로를 확인할 수 있고 심볼릭 링크나 정션이 없는 폴더를 선택하세요.
de.CloseInstall=OrielFolder oder seine Hilfsprogramme werden ausgeführt. Alle schließen und die Installation fortsetzen?
de.CloseUninstall=OrielFolder oder seine Hilfsprogramme werden ausgeführt. Alle schließen und die Deinstallation fortsetzen?
de.ExitRetry=Beenden Sie OrielFolder manuell und versuchen Sie es erneut.
de.Downgrade=Version %1 ist installiert. Die ältere Version %2 kann Ihre Einstellungen beeinflussen. Fortfahren?
de.DeleteData=Auch alle Daten von OrielFolder löschen, einschließlich Einstellungen, Favoriten, Tags, Arbeitsbereichen, Verbindungen und Passwörtern, Protokollen und exportierten Anmerkungen?
de.DesktopShortcut=Desktopverknüpfung erstellen
de.LaunchApp=%1 starten
de.DataKept=Ihre Daten bleiben in diesem Ordner erhalten:%n%1
de.UnsafeDir=Wählen Sie einen Ordner mit einem überprüfbaren Pfad ohne symbolische Links oder Verzeichnisverbindungen.
fr.CloseInstall=OrielFolder ou ses programmes auxiliaires sont en cours d’exécution. Les fermer et poursuivre l’installation ?
fr.CloseUninstall=OrielFolder ou ses programmes auxiliaires sont en cours d’exécution. Les fermer et poursuivre la désinstallation ?
fr.ExitRetry=Quittez OrielFolder manuellement, puis réessayez.
fr.Downgrade=La version %1 est installée. Installer la version antérieure %2 peut affecter vos paramètres. Continuer ?
fr.DeleteData=Supprimer aussi toutes les données d’OrielFolder (paramètres, favoris, étiquettes, espaces de travail, connexions et mots de passe, journaux, annotations exportées, etc.) ?
fr.DesktopShortcut=Créer un raccourci sur le bureau
fr.LaunchApp=Lancer %1
fr.DataKept=Vos données sont conservées dans ce dossier :%n%1
fr.UnsafeDir=Choisissez un dossier dont le chemin peut être vérifié et ne contient ni lien symbolique ni jonction.
es.CloseInstall=OrielFolder o sus programas auxiliares están en ejecución. ¿Cerrarlos y continuar con la instalación?
es.CloseUninstall=OrielFolder o sus programas auxiliares están en ejecución. ¿Cerrarlos y continuar con la desinstalación?
es.ExitRetry=Cierra OrielFolder manualmente y vuelve a intentarlo.
es.Downgrade=Ya está instalada la versión %1. Instalar la versión anterior %2 puede afectar a la configuración. ¿Continuar?
es.DeleteData=¿Eliminar también todos los datos de OrielFolder (configuración, favoritos, etiquetas, espacios de trabajo, conexiones y contraseñas, registros, anotaciones exportadas, etc.)?
es.DesktopShortcut=Crear un acceso directo en el escritorio
es.LaunchApp=Iniciar %1
es.DataKept=Sus datos se conservan en esta carpeta:%n%1
es.UnsafeDir=Elija una carpeta cuya ruta se pueda verificar y no contenga enlaces simbólicos ni puntos de unión.
ptBR.CloseInstall=OrielFolder ou seus programas auxiliares estão em execução. Fechá-los e continuar a instalação?
ptBR.CloseUninstall=OrielFolder ou seus programas auxiliares estão em execução. Fechá-los e continuar a desinstalação?
ptBR.ExitRetry=Feche o OrielFolder manualmente e tente novamente.
ptBR.Downgrade=A versão %1 está instalada. Instalar a versão anterior %2 pode afetar as configurações. Continuar?
ptBR.DeleteData=Excluir também todos os dados do OrielFolder (configurações, favoritos, etiquetas, espaços de trabalho, conexões e senhas, logs, anotações exportadas etc.)?
ptBR.DesktopShortcut=Criar um atalho na área de trabalho
ptBR.LaunchApp=Iniciar %1
ptBR.DataKept=Seus dados foram mantidos nesta pasta:%n%1
ptBR.UnsafeDir=Escolha uma pasta cujo caminho possa ser verificado e não contenha links simbólicos nem junções.
pl.CloseInstall=OrielFolder lub programy pomocnicze są uruchomione. Zamknąć je i kontynuować instalację?
pl.CloseUninstall=OrielFolder lub programy pomocnicze są uruchomione. Zamknąć je i kontynuować odinstalowywanie?
pl.ExitRetry=Zamknij ręcznie OrielFolder i spróbuj ponownie.
pl.Downgrade=Zainstalowano wersję %1. Instalacja starszej wersji %2 może wpłynąć na ustawienia. Kontynuować?
pl.DeleteData=Czy usunąć również wszystkie dane OrielFolder (ustawienia, ulubione, tagi, obszary robocze, połączenia i hasła, dzienniki, wyeksportowane adnotacje itp.)?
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
  WinEClass = 'CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}';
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

type
  { SetupArchitecture=x64. PROCESSENTRY32W has padding at offsets 12 and 564. }
  TProcessEntry = record
    Size, Usage, PID, Padding: Cardinal;
    Heap: UINT_PTR;
    ModuleID, Threads, ParentPID, Priority, Flags: Cardinal;
    Name: array[0..259] of Char;
    Tail: Cardinal;
  end;

function Snapshot(Flags, PID: Cardinal): THandle;
  external 'CreateToolhelp32Snapshot@kernel32.dll stdcall';
function ProcessFirst(Snap: THandle; var Entry: TProcessEntry): BOOL;
  external 'Process32FirstW@kernel32.dll stdcall';
function ProcessNext(Snap: THandle; var Entry: TProcessEntry): BOOL;
  external 'Process32NextW@kernel32.dll stdcall';
function GetCurrentProcessId: Cardinal;
  external 'GetCurrentProcessId@kernel32.dll stdcall';
function ProcessIdToSessionId(PID: Cardinal; var Session: Cardinal): BOOL;
  external 'ProcessIdToSessionId@kernel32.dll stdcall';
function OpenProcess(Access: Cardinal; Inherit: BOOL; PID: Cardinal): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function WaitForSingleObject(Handle: THandle; Milliseconds: Cardinal): Cardinal;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function QueryImage(Process: THandle; Flags: Cardinal; Buffer: String; var Size: Cardinal): BOOL;
  external 'QueryFullProcessImageNameW@kernel32.dll stdcall';
function TerminateHost(Process: THandle; Code: Cardinal): BOOL;
  external 'TerminateProcess@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';
function FindHub(Parent, After: HWND; ClassName: String; Title: UINT_PTR): HWND;
  external 'FindWindowExW@user32.dll stdcall';
function RegisterExit(Name: String): Cardinal;
  external 'RegisterWindowMessageW@user32.dll stdcall';
function Ticks: Int64;
  external 'GetTickCount64@kernel32.dll stdcall';
function LongPath(Path, Buffer: String; Size: Cardinal): Cardinal;
  external 'GetLongPathNameW@kernel32.dll stdcall';

type
  TRetiredProxy = record
    Original, Retired: String;
  end;

var
  RetiredProxies: array of TRetiredProxy;
  SilentBlocked, KeptData: Boolean;
  UpdateMode, AppWasClosed, UpdateBackupReady, InstallCompleted: Boolean;
  UpdateAppDir, UpdateBackupDir: String;
#if Identity == "Dev"
  TestFailLock: TFileStream;
#endif

function SwitchPresent(Name: String): Boolean;
var
  I: Integer;
begin
  Result := True;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/' + Name) = 0 then Exit;
  Result := False;
end;

function Normalize(Path: String): String;
var
  N: Cardinal;
  Buffer: String;
begin
  StringChangeEx(Path, '/', '\', True);
  if CompareText(Copy(Path, 1, 8), '\\?\UNC\') = 0 then
    Path := '\\' + Copy(Path, 9, Length(Path))
  else if Copy(Path, 1, 4) = '\\?\' then Delete(Path, 1, 4);
  Result := ExpandFileName(Path);
  SetLength(Buffer, 32768);
  N := LongPath(Result, Buffer, Length(Buffer));
  if (N > 0) and (N < 32768) then Result := Copy(Buffer, 1, N);
end;

function SkipUnavailableProcess(PID, Err: Cardinal; const Operation: String;
  var Failure: String): Boolean;
begin
  Result := True;
  if Err = 87 then Exit; { PID no longer exists }
  if Err = 5 then begin { ERROR_ACCESS_DENIED }
    Log(Format('Skipping inaccessible process: %s PID=%d error=5', [Operation, PID]));
    Exit;
  end;
  Failure := Format('%s PID=%d error=%d', [Operation, PID, Err]);
  Result := False;
end;

function InspectProcess(const Entry: TProcessEntry; CurrentSession: Cardinal;
  const AppDir: String; StopHosts: Boolean; var MainRunning, HostRunning: Boolean;
  var Failure: String): Boolean;
var
  Image, Name: String;
  I: Integer;
  N, Access, Session, WaitResult: Cardinal;
  Handle: THandle;
  Main: Boolean;
begin
  Result := True;
  Name := '';
  for I := 0 to 259 do begin
    if Entry.Name[I] = #0 then Break;
    Name := Name + Entry.Name[I];
  end;
  Main := CompareText(Name, '{#MainExe}') = 0;
  if not Main and (CompareText(Name, '{#ThumbsExe}') <> 0) and
     (CompareText(Name, '{#PdfExe}') <> 0) and (CompareText(Name, '{#OfficeExe}') <> 0) and
     (CompareText(Name, '{#BrowserExe}') <> 0) then Exit;

  if not ProcessIdToSessionId(Entry.PID, Session) then begin
    Result := SkipUnavailableProcess(Entry.PID, DLLGetLastError, 'ProcessIdToSessionId', Failure);
    Exit;
  end;
  if Session <> CurrentSession then Exit;

  Access := $1000 or $00100000; { PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE }
  if StopHosts and not Main then Access := Access or 1;
  Handle := OpenProcess(Access, False, Entry.PID);
  if Handle = 0 then begin
    Result := SkipUnavailableProcess(Entry.PID, DLLGetLastError, 'OpenProcess', Failure);
    Exit;
  end;
  try
    WaitResult := WaitForSingleObject(Handle, 0);
    if WaitResult = 0 then Exit; { WAIT_OBJECT_0: exited, even if the handle is still valid }
    if WaitResult <> 258 then begin { WAIT_TIMEOUT is the only live result }
      Failure := Format('WaitForSingleObject PID=%d error=%d', [Entry.PID, DLLGetLastError]);
      Result := False;
      Exit;
    end;
    N := 32768;
    SetLength(Image, N);
    Result := QueryImage(Handle, 0, Image, N);
    if not Result then begin
      Failure := Format('QueryFullProcessImageNameW PID=%d error=%d', [Entry.PID, DLLGetLastError]);
      Exit;
    end;
    Image := Normalize(Copy(Image, 1, N));
    { Compare against the installed files on the very handle we may terminate.
      A reused PID or an identically named binary elsewhere must not be a target. }
    if (CompareText(Copy(Image, 1, Length(AppDir)), AppDir) <> 0) or
       (CompareText(ExtractFileName(Image), Name) <> 0) then Exit;
    if not SafeInstallDir(ExtractFileDir(Image)) then begin
      Failure := Format('Unsafe image directory PID=%d', [Entry.PID]);
      Result := False;
      Exit;
    end;
    if Main then MainRunning := True
    else begin
      HostRunning := True;
      if StopHosts and not MainRunning then begin
        Log('Closing remaining host: ' + Name);
        if not TerminateHost(Handle, 1) then Log('Host termination failed or already exited.');
      end;
    end;
  finally
    CloseHandle(Handle);
  end;
end;

function Running(StopHosts: Boolean; var Main, Hosts: Boolean; var Failure: String): Boolean;
var
  Snap: THandle;
  Entry: TProcessEntry;
  AppDir: String;
  CurrentSession, Err: Cardinal;
begin
  Result := False;
  if not ProcessIdToSessionId(GetCurrentProcessId, CurrentSession) then begin
    Failure := Format('Current ProcessIdToSessionId error=%d', [DLLGetLastError]);
    Exit;
  end;
  Main := CheckForMutexes('{#TargetMutex}');
  Hosts := False;
  AppDir := AddBackslash(Normalize(ExpandConstant('{app}')));
  Snap := Snapshot(2, 0);
  if Snap = THandle(-1) then begin
    Failure := Format('CreateToolhelp32Snapshot error=%d', [DLLGetLastError]);
    Exit;
  end;
  try
    Entry.Size := 568;
    if not ProcessFirst(Snap, Entry) then begin
      Failure := Format('Process32FirstW error=%d', [DLLGetLastError]);
      Exit;
    end;
    repeat
      if not InspectProcess(Entry, CurrentSession, AppDir, StopHosts, Main, Hosts, Failure) then Exit;
    until not ProcessNext(Snap, Entry);
    Err := DLLGetLastError;
    Result := Err = 18;
    if not Result then Failure := Format('Process32NextW error=%d', [Err]);
  finally
    CloseHandle(Snap);
  end;
end;

procedure RequestExit;
var
  Hub: HWND;
  Msg: Cardinal;
begin
  Msg := RegisterExit('{#ExitMessage}');
  if Msg = 0 then Exit;
  Hub := 0;
  repeat
    Hub := FindHub(HWND(-3), Hub, '{#TargetHub}', 0);
    if Hub <> 0 then PostMessage(Hub, Msg, 0, 0);
  until Hub = 0;
end;

function CloseForChange(Silent: Boolean; Prompt: String): Boolean;
var
  Main, Hosts, Requested, Verified: Boolean;
  Deadline: Int64;
  Failure, HostFailure: String;
begin
  Result := False;
  if not Running(False, Main, Hosts, Failure) then begin
    Log('Could not verify processes: ' + Failure);
    Exit;
  end;
  if Main or Hosts then begin
    if Silent then begin
      if not SwitchPresent('CLOSEAPP') then begin
        Log('Running application requires /CLOSEAPP.');
        Exit;
      end;
    end else if MsgBox(CustomMessage(Prompt), mbConfirmation, MB_YESNO) <> IDYES then Exit;
    Deadline := Ticks + 10000;
    Requested := False;
    Verified := True;
    repeat
      { Never act on partial results from a failed scan. }
      if Verified then begin
        if Main then RequestExit
        else if Hosts and not Requested then
          Requested := Running(True, Main, Hosts, HostFailure);
      end;
      Sleep(100);
      Verified := Running(False, Main, Hosts, Failure);
      if Verified and not Main and not Hosts then Break;
      if Ticks >= Deadline then begin
        if not Verified then Log('Timed out verifying processes: ' + Failure)
        else if Hosts and not Requested and (HostFailure <> '') then
          Log('Timed out verifying remaining hosts: ' + HostFailure)
        else Log('Timed out waiting for OrielFolder and hosts.');
        Exit;
      end;
    until False;
    AppWasClosed := True;
  end;
  Result := True;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  SilentBlocked := False;
  UpdateAppDir := RemoveBackslashUnlessRoot(ExpandConstant('{app}'));
  if not SafeInstallDir(UpdateAppDir) then
    Result := CustomMessage('UnsafeDir')
  else if not CloseForChange(WizardSilent, 'CloseInstall') then
    Result := CustomMessage('ExitRetry');
  if WizardSilent and (Result <> '') then begin
    Log(Result);
    { Inno otherwise shows even a silent preparation error unless /SUPPRESSMSGBOXES.
      Abort before any file operations in ssInstall. }
    SilentBlocked := True;
    Result := '';
  end;
end;

function InitializeUninstall: Boolean;
begin
  Result := CloseForChange(UninstallSilent, 'CloseUninstall');
  if not Result and not UninstallSilent then MsgBox(CustomMessage('ExitRetry'), mbError, MB_OK);
end;

function Triplet(Version: String; var Number: Int64): Boolean;
var
  Parts: TArrayOfString;
  I, J, Part: Integer;
begin
  Result := False;
  Parts := StringSplit(Version, ['.'], stAll);
  if GetArrayLength(Parts) <> 3 then Exit;
  Number := 0;
  for I := 0 to 2 do begin
    if Parts[I] = '' then Exit;
    for J := 1 to Length(Parts[I]) do
      if (Parts[I][J] < '0') or (Parts[I][J] > '9') then Exit;
    Part := StrToIntDef(Parts[I], -1);
    if (Part < 0) or (Part > 65535) then Exit;
    Number := Number * 65536 + Part;
  end;
  Result := True;
end;

function InitializeSetup: Boolean;
var
  Previous: String;
  Installed, Incoming: Int64;
begin
  Result := True;
  UpdateMode := WizardSilent and SwitchPresent('UPDATE');
  AppWasClosed := False;
  UpdateBackupReady := False;
  InstallCompleted := False;
  UpdateAppDir := '';
  UpdateBackupDir := '';
#if Identity == "Dev"
  TestFailLock := nil;
#endif
  if not RegQueryStringValue(HKCU,
      'Software\Microsoft\Windows\CurrentVersion\Uninstall\{{#ProductId}}_is1',
      'DisplayVersion', Previous) then Exit;
  if not Triplet(Previous, Installed) or not Triplet('{#AppVersion}', Incoming) then Exit;
  if Installed <= Incoming then Exit;
  Log('Downgrade from ' + Previous + ' to {#AppVersion}.');
  if WizardSilent then Result := SwitchPresent('ALLOWDOWNGRADE')
  else Result := MsgBox(FmtMessage(CustomMessage('Downgrade'), [Previous, '{#AppVersion}']),
    mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES;
end;

function RegularPath(const Root, Relative: String): Boolean;
var
  Parts: TArrayOfString;
  I: Integer;
  Path, Part: String;
  Attr: Cardinal;
begin
  Result := False;
  if (Relative = '') or (Copy(Relative, 1, 1) = '\') or (Pos('..', Relative) > 0) or (Pos(':', Relative) > 0) or
     (Pos('/', Relative) > 0) or (Pos('*', Relative) > 0) or (Pos('?', Relative) > 0) or
     (Pos(#0, Relative) > 0) then Exit;
  Parts := StringSplit(Relative, ['\'], stAll);
  Path := Root;
  for I := 0 to GetArrayLength(Parts)-1 do begin
    Part := Parts[I];
    if (Part = '') or (Trim(Part) <> Part) or (Copy(Part, Length(Part), 1) = '.') then Exit;
    Path := AddBackslash(Path) + Part;
    Attr := GetFileAttributes(Path);
    if (Attr = $FFFFFFFF) or ((Attr and $400) <> 0) then Exit;
    if ((Attr and $10) <> 0) <> (I < GetArrayLength(Parts)-1) then Exit;
  end;
  { Reject alternate short names, including an alias of a file in the new manifest. }
  Result := PathSame(Normalize(Path), Path);
end;

procedure RemoveStale;
var
  Old, Current: TArrayOfString;
  Root, FileName, Parent: String;
  I, J: Integer;
  Keep: Boolean;
begin
  Root := RemoveBackslashUnlessRoot(ExpandConstant('{app}'));
  if not SafeInstallDir(Root) or not RegularPath(Root, 'install-manifest.txt') then begin
    Log('No safe previous manifest; skipping stale files.');
    Exit;
  end;
  ExtractTemporaryFile('install-manifest.txt');
  if not LoadStringsFromFile(AddBackslash(Root) + 'install-manifest.txt', Old) or
     not LoadStringsFromFile(ExpandConstant('{tmp}\install-manifest.txt'), Current) or
     (GetArrayLength(Current) = 0) then begin
    Log('Cannot load manifests; skipping stale files.');
    Exit;
  end;
  for I := 0 to GetArrayLength(Old)-1 do begin
    Keep := False;
    for J := 0 to GetArrayLength(Current)-1 do
      if CompareText(Old[I], Current[J]) = 0 then begin
        Keep := True;
        Break;
      end;
    if Keep then Continue;
    if not RegularPath(Root, Old[I]) then begin
      Log('Skipping invalid, linked or missing stale file.');
      Continue;
    end;
    FileName := AddBackslash(Root) + Old[I];
    if not DeleteFile(FileName) then begin
      Log('Could not remove stale file: ' + FileName);
      Continue;
    end;
    Log('Removed stale file: ' + FileName);
    Parent := ExtractFileDir(FileName);
    while not PathSame(Parent, Root) do begin
      if not SafeInstallDir(Parent) or not RemoveDir(Parent) then Break;
      Log('Removed empty directory: ' + Parent);
      Parent := ExtractFileDir(Parent);
    end;
  end;
end;

function IsRetiredProxyName(Name: String): Boolean;
begin
  Result := (Pos('\', Name) = 0) and (
    (Pos(Lowercase('{#ProxyDll}.old-'), Lowercase(Name)) = 1) or
    (Pos(Lowercase('{#ProxyDll32}.old-'), Lowercase(Name)) = 1));
end;

procedure RetireProxy(Root, Name: String);
var
  Original, Base, Candidate: String;
  Attr, Err: Cardinal;
  I, N: Integer;
begin
  try
    Original := AddBackslash(Root) + Name;
    if not SafeInstallDir(Root) then begin
      Log('Skipping proxy in unsafe directory: ' + Root);
      Exit;
    end;
    Attr := GetFileAttributes(Original);
    if Attr = $FFFFFFFF then begin
      Err := DLLGetLastError;
      if (Err <> 2) and (Err <> 3) then Log('Cannot inspect proxy: ' + Original);
      Exit;
    end;
    if (Attr and $410) <> 0 then begin
      Log('Skipping unsafe proxy: ' + Original);
      Exit;
    end;
    Base := Original + '.old-' + GetDateTimeString('yyyymmddhhnnsszzz', '-', ':');
    Candidate := Base;
    N := 0;
    while GetFileAttributes(Candidate) <> $FFFFFFFF do begin
      N := N + 1;
      Candidate := Base + '-' + IntToStr(N);
    end;
    if not RenameFile(Original, Candidate) then begin
      Log('Could not retire proxy: ' + Original);
      Exit;
    end;
    I := GetArrayLength(RetiredProxies);
    SetArrayLength(RetiredProxies, I + 1);
    RetiredProxies[I].Original := Original;
    RetiredProxies[I].Retired := Candidate;
    Log('Retired proxy: ' + Candidate);
  except
    Log('Proxy retirement exception: ' + GetExceptionMessage);
  end;
end;

procedure FinishRetiredProxies(Success: Boolean);
var
  I: Integer;
  Original, Retired: String;
  Attr, Err: Cardinal;
begin
  for I := 0 to GetArrayLength(RetiredProxies)-1 do begin
    try
      Original := RetiredProxies[I].Original;
      Retired := RetiredProxies[I].Retired;
      if not SafeInstallDir(ExtractFileDir(Original)) or
         not RegularPath(ExtractFileDir(Retired), ExtractFileName(Retired)) then begin
        Log('Skipping unsafe or missing retired proxy: ' + Retired);
        Continue;
      end;
      Attr := GetFileAttributes(Original);
      if Attr = $FFFFFFFF then begin
        Err := DLLGetLastError;
        if (Err <> 2) and (Err <> 3) then Log('Cannot inspect proxy: ' + Original)
        else if RenameFile(Retired, Original) then Log('Restored proxy: ' + Original)
        else Log('Could not restore retired proxy: ' + Retired);
      end else if Success and ((Attr and $410) = 0) then begin
        if not DeleteFile(Retired) then Log('Keeping retired proxy: ' + Retired);
      end;
    except
      Log('Proxy completion exception: ' + GetExceptionMessage);
    end;
  end;
end;

procedure CleanupRetiredProxies(Root: String; Uninstalling: Boolean);
var
  Find: TFindRec;
  Path, TempDir, Target: String;
begin
  try
    if not SafeInstallDir(Root) then begin
      Log('Skipping proxy cleanup in unsafe directory: ' + Root);
      Exit;
    end;
    if not FindFirst(AddBackslash(Root) + '*', Find) then Exit;
    try
      repeat
        if not IsRetiredProxyName(Find.Name) or ((Find.Attributes and $410) <> 0) then Continue;
        Path := AddBackslash(Root) + Find.Name;
        if DeleteFile(Path) then begin
          Log('Deleted retired proxy: ' + Path);
          Continue;
        end;
        if Uninstalling then begin
          TempDir := GetEnv('TEMP');
          Target := AddBackslash(TempDir) + Find.Name;
          if (Copy(TempDir, 2, 2) = ':\') and
             (CompareText(ExtractFileDrive(TempDir), ExtractFileDrive(Root)) = 0) and
             SafeInstallDir(TempDir) and
             DirExists(TempDir) and (GetFileAttributes(Target) = $FFFFFFFF) and
             RenameFile(Path, Target) then begin
            Log('Moved retired proxy to TEMP: ' + Target);
            Continue;
          end;
        end;
        Log('Keeping retired proxy: ' + Path);
      until not FindNext(Find);
    finally
      FindClose(Find);
    end;
  except
    Log('Proxy cleanup exception: ' + GetExceptionMessage);
  end;
end;

function CopyTreeNoReparse(SrcDir, DstDir: String): Boolean;
var
  Attr, DstAttr: Cardinal;
  Find: TFindRec;
  SrcPath, DstPath: String;
begin
  Result := False;
  Attr := GetFileAttributes(SrcDir);
  if (Attr = $FFFFFFFF) or ((Attr and $10) = 0) or ((Attr and $400) <> 0) then begin
    Log('Update copy: unsafe or missing source directory: ' + SrcDir);
    Exit;
  end;
  if not DirExists(DstDir) then begin
    if not CreateDir(DstDir) then begin
      Log('Update copy: failed to create directory: ' + DstDir);
      Exit;
    end;
  end;
  DstAttr := GetFileAttributes(DstDir);
  if (DstAttr = $FFFFFFFF) or ((DstAttr and $10) = 0) or ((DstAttr and $400) <> 0) then begin
    Log('Update copy: unsafe destination directory: ' + DstDir);
    Exit;
  end;
  Result := True;
  if FindFirst(AddBackslash(SrcDir) + '*', Find) then begin
    try
      repeat
        if (Find.Name = '.') or (Find.Name = '..') then Continue;
        SrcPath := AddBackslash(SrcDir) + Find.Name;
        DstPath := AddBackslash(DstDir) + Find.Name;
        if (Find.Attributes and $400) <> 0 then begin
          Log('Update copy: skipping reparse point: ' + SrcPath);
          Continue;
        end;
        if (Find.Attributes and $10) <> 0 then begin
          if not CopyTreeNoReparse(SrcPath, DstPath) then begin
            Result := False;
            Break;
          end;
        end else begin
          if (PathSame(SrcDir, UpdateAppDir) or PathSame(SrcDir, UpdateBackupDir)) and
             IsRetiredProxyName(Find.Name) then begin
            Log('Update copy: skipping retired proxy: ' + SrcPath);
            Continue;
          end;
          DstAttr := GetFileAttributes(DstPath);
          if (DstAttr <> $FFFFFFFF) and (((DstAttr and $400) <> 0) or ((DstAttr and $10) <> 0)) then begin
            Log('Update copy: refusing to overwrite link or directory: ' + DstPath);
            Result := False;
            Break;
          end;
          if not FileCopy(SrcPath, DstPath, False) then begin
            Log('Update copy: FileCopy failed: ' + SrcPath + ' -> ' + DstPath);
            Result := False;
            Break;
          end;
        end;
      until not FindNext(Find);
    finally
      FindClose(Find);
    end;
  end;
end;

function PruneExtraFiles(AppDir, BackupDir: String): Boolean;
var
  Attr, BackupAttr: Cardinal;
  Find: TFindRec;
  AppPath, BackupPath: String;
begin
  Result := False;
  Attr := GetFileAttributes(AppDir);
  if (Attr = $FFFFFFFF) or ((Attr and $10) = 0) or ((Attr and $400) <> 0) then begin
    Log('Update restore: unsafe directory: ' + AppDir);
    Exit;
  end;
  Result := True;
  if FindFirst(AddBackslash(AppDir) + '*', Find) then begin
    try
      repeat
        if (Find.Name = '.') or (Find.Name = '..') then Continue;
        AppPath := AddBackslash(AppDir) + Find.Name;
        BackupPath := AddBackslash(BackupDir) + Find.Name;
        if (Find.Attributes and $400) <> 0 then begin
          Log('Update restore: skipping reparse point: ' + AppPath);
          Continue;
        end;
        if ((Find.Attributes and $10) = 0) and PathSame(AppDir, UpdateAppDir) and
           IsRetiredProxyName(Find.Name) then begin
          Log('Update restore: skipping retired proxy: ' + AppPath);
          Continue;
        end;
        BackupAttr := GetFileAttributes(BackupPath);
        if (Find.Attributes and $10) <> 0 then begin
          if BackupAttr = $FFFFFFFF then begin
            if not PruneExtraFiles(AppPath, BackupPath) then Result := False
            else if not RemoveDir(AppPath) then
              Log('Update restore: could not remove extra directory: ' + AppPath);
          end else if ((BackupAttr and $10) <> 0) and ((BackupAttr and $400) = 0) then begin
            if not PruneExtraFiles(AppPath, BackupPath) then Result := False;
          end;
        end else if BackupAttr = $FFFFFFFF then begin
          if not DeleteFile(AppPath) then begin
            Log('Update restore: failed to remove extra file: ' + AppPath);
            Result := False;
          end;
        end;
      until not FindNext(Find);
    finally
      FindClose(Find);
    end;
  end;
end;

procedure RemoveEntry(Path: String; AllowDirectory: Boolean);
var
  Attr, Err: Cardinal;
  Find: TFindRec;
  Deleted: Boolean;
begin
  Attr := GetFileAttributes(Path);
  if Attr = $FFFFFFFF then begin
    Err := DLLGetLastError;
    if (Err <> 2) and (Err <> 3) then Log('Cannot inspect: ' + Path);
    Exit;
  end;
  if (Attr and $10) <> 0 then begin
    { RemoveDirectory removes a junction or directory symlink itself. Never enumerate it. }
    if (Attr and $400) = 0 then begin
      if not AllowDirectory or not SafeInstallDir(Path) then begin
        Log('Skipping unsafe directory: ' + Path);
        Exit;
      end;
      if FindFirst(AddBackslash(Path) + '*', Find) then begin
        try
          repeat
            if (Find.Name <> '.') and (Find.Name <> '..') then
              RemoveEntry(AddBackslash(Path) + Find.Name, True);
          until not FindNext(Find);
        finally
          FindClose(Find);
        end;
      end;
    end;
    Deleted := RemoveDir(Path);
  end else Deleted := DeleteFile(Path);
  if not Deleted then Log('Cleanup failed: ' + Path);
end;

function CreateUpdateBackup: Boolean;
var
  Attr: Cardinal;
begin
  Result := False;
  if (UpdateAppDir = '') or not SafeInstallDir(UpdateAppDir) or
     not SafeInstallDir(ExtractFileDir(UpdateAppDir)) then begin
    Log('Update backup: unsafe install directory.');
    Exit;
  end;
  UpdateBackupDir := UpdateAppDir + '.update-backup';
  if GetFileAttributes(UpdateBackupDir) <> $FFFFFFFF then begin
    RemoveEntry(UpdateBackupDir, True);
    if GetFileAttributes(UpdateBackupDir) <> $FFFFFFFF then begin
      Log('Update backup: could not remove previous backup: ' + UpdateBackupDir);
      Exit;
    end;
  end;
  Attr := GetFileAttributes(UpdateAppDir);
  if Attr = $FFFFFFFF then begin
    Log('Update backup: target directory does not exist yet; skipping backup.');
    Result := True;
    Exit;
  end;
  if ((Attr and $10) = 0) or ((Attr and $400) <> 0) then begin
    Log('Update backup: target is not a regular directory.');
    Exit;
  end;
  if not CopyTreeNoReparse(UpdateAppDir, UpdateBackupDir) then begin
    if GetFileAttributes(UpdateBackupDir) <> $FFFFFFFF then
      RemoveEntry(UpdateBackupDir, True);
    Exit;
  end;
  UpdateBackupReady := True;
  Log('Update backup created: ' + UpdateBackupDir);
  Result := True;
end;

procedure RestoreUpdateBackup;
var
  Restored: Boolean;
begin
  if not UpdateBackupReady or (UpdateAppDir = '') or (UpdateBackupDir = '') then Exit;
  Log('Update did not complete; restoring backup from ' + UpdateBackupDir);
  Restored := False;
  if SafeInstallDir(UpdateAppDir) and SafeInstallDir(UpdateBackupDir) then begin
    if CopyTreeNoReparse(UpdateBackupDir, UpdateAppDir) then
      if PruneExtraFiles(UpdateAppDir, UpdateBackupDir) then
        Restored := True;
  end;
  if Restored then begin
    RemoveEntry(UpdateBackupDir, True);
    UpdateBackupReady := False;
    Log('Update backup restored and removed.');
  end else
    Log('Update restore failed; keeping backup at: ' + UpdateBackupDir);
end;

function UserData: String;
begin
#if Identity == "Dev"
  Result := '{#DataRoot}\{#DataDirName}';
#else
  Result := ExpandConstant('{localappdata}\{#DataDirName}');
#endif
end;

function OfferBrowserSetup: Boolean;
var
  FileName: String;
  Links: AnsiString;
begin
  Result := False;
  FileName := UserData + '\browser-link.json';
  if not SafeInstallDir(FileName) then Exit;
  { The host writes compact JSON. A prepared folder alone is not a handshake. }
  Result := not LoadStringFromFile(FileName, Links) or (Pos('"seen":', String(Links)) = 0);
end;

procedure RecordBrowserSetup;
var
  Pending: String;
begin
  Pending := UserData + '\browser-setup-pending';
  if not SafeInstallDir(Pending) then Exit;
  if WizardSilent or not WizardIsTaskSelected('browserextension') or not OfferBrowserSetup then begin
    if FileExists(Pending) then DeleteFile(Pending);
    Exit;
  end;
  if not ForceDirectories(UserData) or not SaveStringToFile(Pending, '', False) then
    Log('Could not record browser setup request.');
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then begin
    if SilentBlocked then Abort;
    if UpdateMode then begin
      if not CreateUpdateBackup then begin
        Log('Aborting update because backup failed.');
        Abort;
      end;
    end;
    RemoveStale;
    CleanupRetiredProxies(UpdateAppDir, False);
    RetireProxy(UpdateAppDir, '{#ProxyDll}');
    RetireProxy(UpdateAppDir, '{#ProxyDll32}');
  end else if CurStep = ssPostInstall then begin
    InstallCompleted := True;
    RecordBrowserSetup;
    FinishRetiredProxies(True);
    CleanupRetiredProxies(UpdateAppDir, False);
    if UpdateMode and UpdateBackupReady then begin
      RemoveEntry(UpdateBackupDir, True);
      UpdateBackupReady := False;
      Log('Update completed; removed backup directory.');
    end;
  end;
end;

procedure DeinitializeSetup;
var
  ExePath: String;
  ResultCode: Integer;
begin
#if Identity == "Dev"
  if TestFailLock <> nil then begin
    try
      TestFailLock.Free;
    except
      Log('M10TESTFAIL: release lock exception: ' + GetExceptionMessage);
    end;
    TestFailLock := nil;
    Log('M10TESTFAIL: released lock');
  end;
#endif
  if UpdateMode and UpdateBackupReady and not InstallCompleted then begin
    try
      RestoreUpdateBackup;
    except
      Log('Update restore exception: ' + GetExceptionMessage);
    end;
  end;
  if not InstallCompleted then FinishRetiredProxies(False);
  if not UpdateMode then Exit;
  if (AppWasClosed or InstallCompleted) and (UpdateAppDir <> '') then begin
    try
      ExePath := AddBackslash(UpdateAppDir) + '{#MainExe}';
      if FileExists(ExePath) then begin
        if not Exec(ExePath, '', UpdateAppDir, SW_SHOWNORMAL, ewNoWait, ResultCode) then
          Log(Format('Update relaunch failed for %s (code=%d).', [ExePath, ResultCode]))
        else
          Log('Update relaunched: ' + ExePath);
      end else
        Log('Update relaunch skipped; executable missing: ' + ExePath);
    except
      Log('Update relaunch exception: ' + GetExceptionMessage);
    end;
  end;
end;

#if Identity == "Dev"
procedure MaybeTestFailAfterMainExe;
var
  TargetPath: String;
begin
  if not (UpdateMode and SwitchPresent('M10TESTFAIL')) then Exit;
  if TestFailLock <> nil then begin
    try
      TestFailLock.Free;
    except
      Log('M10TESTFAIL: previous lock free exception: ' + GetExceptionMessage);
    end;
    TestFailLock := nil;
  end;
  TargetPath := ExpandConstant('{app}\{#PdfExe}');
  if not FileExists(TargetPath) then
    TargetPath := ExpandConstant('{app}\{#ThumbsExe}');
  if not FileExists(TargetPath) then begin
    Log('M10TESTFAIL: main exe replaced; no target helper exe found to lock');
    Exit;
  end;
  Log('M10TESTFAIL: main exe replaced; locking ' + TargetPath + ' so the next file copy fails');
  try
    TestFailLock := TFileStream.Create(TargetPath, fmOpenRead or fmShareExclusive);
  except
    Log('M10TESTFAIL: failed to lock ' + TargetPath + ': ' + GetExceptionMessage);
    TestFailLock := nil;
  end;
end;
#endif

function AbsoluteFolder(Path: String): Boolean;
begin
  Result := (Length(Path) > 3) and (Copy(Path, 2, 2) = ':\') and
    (Pos(Uppercase(Copy(Path, 1, 1)), 'ABCDEFGHIJKLMNOPQRSTUVWXYZ') > 0) and
    (Pos(':', Copy(Path, 3, Length(Path))) = 0) and
    (Pos('\..\', AddBackslash(Path)) = 0) and
    PathSame(RemoveBackslashUnlessRoot(ExpandFileName(Path)), Path);
#if Identity == "Dev"
  Result := Result and (
    (CompareText(Copy(Path, 1, Length('D:\project\Orielfolder\oriel-tests\runs\')), 'D:\project\Orielfolder\oriel-tests\runs\') = 0)
  );
#endif
end;

function SafeRoot(Path, Expected: String): Boolean;
begin
  Result := AbsoluteFolder(Path) and (CompareText(ExtractFileName(Path), Expected) = 0)
    and SafeInstallDir(ExtractFileDir(Path));
  if not Result then Log('Skipping unsafe cleanup root: ' + Path);
end;

procedure RemoveBrowserRegistration(Browser, Manifest: String);
var
  Key, Value: String;
begin
  Key := '{#BrowserRoot}\' + Browser + '\NativeMessagingHosts\{#BrowserHost}';
  if not RegQueryStringValue(HKCU, Key, '', Value) then Exit;
  if CompareText(Value, Manifest) <> 0 then Exit;
  if RegDeleteValue(HKCU, Key, '') then RegDeleteKeyIfEmpty(HKCU, Key);
end;

procedure CleanupBrowser;
var
  Root, Manifest: String;
begin
  Root := UserData;
  if not SafeRoot(Root, '{#DataDirName}') or not SafeInstallDir(Root) then Exit;
  Manifest := Root + '\browser-host.json';
  RemoveBrowserRegistration('Microsoft\Edge', Manifest);
  RemoveBrowserRegistration('Google\Chrome', Manifest);
  RemoveEntry(Root + '\browser-extension', True);
  RemoveEntry(Root + '\browser-extension.new', True);
  RemoveEntry(Root + '\browser-extension.old', True);
  RemoveEntry(Manifest, False);
  RemoveEntry(Root + '\browser-host.new', False);
  RemoveEntry(Root + '\browser-link.json', False);
  RemoveEntry(Root + '\browser-link.lock', False);
  RemoveEntry(Root + '\browser-setup-pending', False);
end;

procedure CleanupArchive;
var
  Root: String;
  Find: TFindRec;
begin
#if Identity == "Dev"
  Root := '{#TempRoot}';
#else
  Root := RemoveBackslashUnlessRoot(GetEnv('TEMP'));
#endif
  if not AbsoluteFolder(Root) or not SafeInstallDir(Root) then begin
    Log('Skipping unsafe TEMP root: ' + Root);
    Exit;
  end;
  if FindFirst(AddBackslash(Root) + '*', Find) then begin
    try
      repeat
        if ((Find.Attributes and $10) <> 0) and
          ((CompareText(Copy(Find.Name, 1, Length('{#ArchivePrefix}')), '{#ArchivePrefix}') = 0) or
           (CompareText(Find.Name, '{#ArchiveOpen}') = 0) or
           (CompareText(Find.Name, '{#ArchivePreview}') = 0)) then
          RemoveEntry(AddBackslash(Root) + Find.Name, True);
      until not FindNext(Find);
    finally
      FindClose(Find);
    end;
  end;
end;

procedure CleanupData;
var
  Root: String;
begin
  if UninstallSilent then KeptData := SwitchPresent('KEEPUSERDATA')
  else KeptData := MsgBox(CustomMessage('DeleteData'), mbConfirmation, MB_YESNO) <> IDYES;
  Root := UserData;
  if SafeRoot(Root, '{#DataDirName}') then begin
    if not KeptData then RemoveEntry(Root, True)
    else if SafeInstallDir(Root) then begin
      RemoveEntry(Root + '\ThumbCacheV2', True);
      RemoveEntry(Root + '\name-index.bin', False);
      RemoveEntry(Root + '\name-index.tmp', False);
      RemoveEntry(Root + '\name-index.bin.tmp', False);
      RemoveEntry(Root + '\preview-cache-v2', True);
      RemoveEntry(Root + '\favorites-snapshot.json', False);
      RemoveEntry(Root + '\updates', True);
    end else Log('Skipping caches under linked data directory.');
  end;
#if Identity == "Release"
  if not KeptData then begin
    Root := ExpandConstant('{userdocs}\{#DataDirName}');
    if SafeRoot(Root, '{#DataDirName}') and SafeInstallDir(Root) then begin
      RemoveEntry(Root + '\marked-files', True);
      if DirExists(Root) and not RemoveDir(Root) then Log('Documents folder retained.');
    end else Log('Skipping unsafe Documents directory.');
  end;
#endif
  CleanupArchive;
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

procedure RemoveStartupTask;
var
  Service, Folder, Task, Actions: Variant;
  Count: Integer;
  Path: String;
begin
  { autostart::current_task names the task after the Run value. }
  Service := CreateOleObject('Schedule.Service');
  Service.Connect;
  Folder := Service.GetFolder('\');
  try
    Task := Folder.GetTask(RunName + ' Startup');
  except
    Log('R1: no startup task.');
    Exit;
  end;
  Actions := Task.Definition.Actions;
  Count := Actions.Count;
  if Count <> 1 then begin
    Log('R1: startup task is not ours. Retained.');
    Exit;
  end;
  Path := Actions.Item(1).Path;
  if not IsInstalledExe(Path) then begin
    Log('R1: startup task points elsewhere. Retained.');
    Exit;
  end;
  Folder.DeleteTask(RunName + ' Startup', 0);
  Log('R1: removed startup task.');
end;

function OwnedCommand(Key: String; IsWinE: Boolean): Boolean;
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
  { default_fm::Verb.command omits the path argument for Win+E only. }
  if Copy(Command, 1, 1) <> '"' then Exit;
  if IsWinE then begin
    if Length(Command) < 3 then Exit;
    if Copy(Command, Length(Command), 1) <> '"' then Exit;
    Result := IsInstalledExe(Copy(Command, 2, Length(Command)-2));
  end else begin
    if Length(Command) < 8 then Exit;
    if Copy(Command, Length(Command)-5, 6) <> '" "%1"' then Exit;
    Result := IsInstalledExe(Copy(Command, 2, Length(Command)-7));
  end;
end;

procedure RestoreClass(Verb: String; var Changed: Boolean);
var
  VerbKey, CommandKey, ClassKey: String;
  IsWinE: Boolean;
begin
  VerbKey := ClassesKey + '\' + Verb;
  CommandKey := VerbKey + '\command';
  IsWinE := Verb = WinEClass + '\shell\opennewwindow';
  if not OwnedCommand(CommandKey, IsWinE) then begin
    Log('R2: command missing, unreadable or not owned for ' + Verb);
    Exit;
  end;
  { Never recurse, even if another process added a child after inspection. }
  if DeleteLeafKey(HKCU, CommandKey) <> 0 then begin
    Log('R2: failed to remove command for ' + Verb);
    Exit;
  end;
  Changed := True;
  Log('R2: removed command for ' + Verb);
  if not RegDeleteKeyIfEmpty(HKCU, VerbKey) then Exit;
  if IsWinE then begin
    ClassKey := ClassesKey + '\' + WinEClass;
    if RegDeleteKeyIfEmpty(HKCU, ClassKey + '\shell') then
      RegDeleteKeyIfEmpty(HKCU, ClassKey);
  end;
end;

procedure RestoreClasses;
var
  Classes: TArrayOfString;
  I: Integer;
  Changed: Boolean;
begin
  Changed := False;
  Classes := ['Folder\shell\open', 'Directory\shell\open', 'Drive\shell\open',
    'Folder\shell\explore', WinEClass + '\shell\opennewwindow'];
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

function ReadArchiveValue(Key, Name: String; var Value: String): Boolean;
var
  Status: Integer;
begin
  Result := RegQueryStringValue(HKCU, Key, Name, Value);
  if Result then Exit;
  Status := RegGetValue(HKCU, Key, Name, $1000FFFF, 0, 0, 0);
  if (Status <> 2) and (Status <> 3) then
    Log('Archive: cannot read ' + Key + '\' + Name + ' as a string, status ' + IntToStr(Status));
end;

procedure RemoveArchiveValue(Key, Name, Expected: String; Localized: Boolean; var Changed: Boolean);
var
  Value, SoftwareKey: String;
  Names: TArrayOfString;
begin
  try
    if not ReadArchiveValue(Key, Name, Value) then Exit;
    if not Localized and (CompareText(Value, Expected) <> 0) then Exit;
    if not RegDeleteValue(HKCU, Key, Name) then begin
      Log('Archive: failed to remove ' + Key + '\' + Name);
      Exit;
    end;
    Changed := True;
    SoftwareKey := ExtractFileDir(ClassesKey);
    while (Key <> '') and (Key <> SoftwareKey) and (Key <> ClassesKey) do begin
      if not RegGetSubkeyNames(HKCU, Key, Names) then begin
        Log('Archive: cannot inspect subkeys of ' + Key);
        Exit;
      end;
      if GetArrayLength(Names) <> 0 then Exit;
      if not RegGetValueNames(HKCU, Key, Names) then begin
        Log('Archive: cannot inspect values of ' + Key);
        Exit;
      end;
      if GetArrayLength(Names) <> 0 then Exit;
      if not RegDeleteKeyIfEmpty(HKCU, Key) then begin
        Log('Archive: failed to remove empty key ' + Key);
        Exit;
      end;
      Key := ExtractFileDir(Key);
    end;
  except
    Log('Archive: ' + Key + '\' + Name + ': ' + GetExceptionMessage);
  end;
end;

procedure RemoveArchiveAssociations;
var
  SoftwareKey, Prog, ClassKey, CommandKey, Caps, Exe, Command, Icon, AppName: String;
  Extensions: TArrayOfString;
  I: Integer;
  Changed: Boolean;
begin
  Changed := False;
  SoftwareKey := ExtractFileDir(ClassesKey);
  Prog := RunName + '.Archive';
  ClassKey := ClassesKey + '\' + Prog;
  CommandKey := ClassKey + '\shell\open\command';
  Caps := SoftwareKey + '\' + RunName + '\Capabilities';
  Exe := ExpandConstant('{app}\{#MainExe}');
  try
    if ReadArchiveValue(CommandKey, '', Command) then begin
      if (CompareText(Command, '"' + Exe + '" "%1"') <> 0) or
         not IsInstalledExe(Copy(Command, 2, Length(Command)-7)) then begin
        { Another copy owns the ProgID. Removing only its mappings would leave it half registered. }
        Log('Archive: ProgID command points elsewhere. Registration retained.');
        Exit;
      end;
      RemoveArchiveValue(ClassKey + '\DefaultIcon', '', '%SystemRoot%\system32\zipfldr.dll', False, Changed);
      RemoveArchiveValue(ClassKey, '', '', True, Changed);
      RemoveArchiveValue(CommandKey, '', Command, False, Changed);
    end;
  except
    Log('Archive ProgID: ' + GetExceptionMessage);
  end;
  Extensions := ['.zip', '.rar', '.7z'];
  for I := 0 to GetArrayLength(Extensions)-1 do begin
    RemoveArchiveValue(ClassesKey + '\' + Extensions[I] + '\OpenWithProgids', Prog, '', False, Changed);
    RemoveArchiveValue(Caps + '\FileAssociations', Extensions[I], Prog, False, Changed);
  end;
  RemoveArchiveValue(SoftwareKey + '\RegisteredApplications', RunName, Caps, False, Changed);
  try
    if ReadArchiveValue(Caps, 'ApplicationName', AppName) and
       (CompareText(AppName, '{#DisplayName}') = 0) and
       ReadArchiveValue(Caps, 'ApplicationIcon', Icon) and
       (CompareText(Icon, Exe + ',0') = 0) then begin
      RemoveArchiveValue(Caps, 'ApplicationDescription', '', True, Changed);
      RemoveArchiveValue(Caps, 'ApplicationIcon', Icon, False, Changed);
      RemoveArchiveValue(Caps, 'ApplicationName', AppName, False, Changed);
    end;
  except
    Log('Archive Capabilities: ' + GetExceptionMessage);
  end;
  if Changed then
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST or SHCNF_FLUSH, 0, 0);
end;

procedure RestoreDialogView(RootKey: Integer; DllName: String);
var
  Ids, Children: TArrayOfString;
  Parent, Leaf, Server: String;
  I: Integer;
begin
  Ids := ['{C0B4E2F3-BA21-4773-8DBA-335EC946EB8B}', '{DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7}'];
  for I := 0 to GetArrayLength(Ids)-1 do begin
    Parent := '{#ClassesRoot}\CLSID\' + Ids[I];
    Leaf := Parent + '\InProcServer32';
    if RegQueryStringValue(RootKey, Leaf, '', Server) and
       (CompareText(Server, AddBackslash(ExpandConstant('{app}')) + DllName) = 0) and
       RegGetSubkeyNames(RootKey, Leaf, Children) and (GetArrayLength(Children) = 0) then begin
      RegDeleteValue(RootKey, Leaf, 'ThreadingModel');
      RegDeleteValue(RootKey, Leaf, '');
      if RegDeleteKeyIfEmpty(RootKey, Leaf) then
        RegDeleteKeyIfEmpty(RootKey, Parent);
    end;
  end;
end;

procedure RestoreFileDialogProxy;
begin
  RestoreDialogView(HKCU64, '{#ProxyDll}');
  RestoreDialogView(HKCU32, '{#ProxyDll32}');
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
#if Identity == "Release"
var
  HelperResult: Integer;
#endif
begin
  if CurUninstallStep = usUninstall then begin
#if Identity == "Release"
    { Only the main program can verify and lock its companion before runas.
      Dev installer fixtures use an isolated scope and never own a real task. }
    try
      if not Exec(ExpandConstant('{app}\{#MainExe}'), '--remove-key-helper',
          ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, HelperResult) or
          (HelperResult <> 0) then
        Log('Keyboard helper cleanup declined or unavailable.');
    except
      Log('Keyboard helper cleanup failed. Continuing uninstall.');
    end;
#endif
    try
      CleanupBrowser;
    except
      Log('Browser cleanup failed. Continuing uninstall.');
    end;
    try
      RemoveStartup;
    except
      Log('R1: ' + GetExceptionMessage);
    end;
    try
      RemoveStartupTask;
    except
      Log('R1: startup task: ' + GetExceptionMessage);
    end;
    try
      RestoreClasses;
    except
      Log('R2: ' + GetExceptionMessage);
    end;
    try
      RemoveArchiveAssociations;
    except
      Log('Archive associations: ' + GetExceptionMessage);
    end;
    try
      RestoreFileDialogProxy;
    except
      Log('R2 file dialogs: ' + GetExceptionMessage);
    end;
    RetireProxy(ExpandConstant('{app}'), '{#ProxyDll}');
    RetireProxy(ExpandConstant('{app}'), '{#ProxyDll32}');
    CleanupRetiredProxies(ExpandConstant('{app}'), True);
    try
      RemoveJumpList;
    except
      Log('R3: ' + GetExceptionMessage);
    end;
    try
      CleanupData;
    except
      Log('Data cleanup: ' + GetExceptionMessage);
    end;
  end else if (CurUninstallStep = usDone) and KeptData and not UninstallSilent and
      SafeInstallDir(UserData) and DirExists(UserData) then
    MsgBox(FmtMessage(CustomMessage('DataKept'), [UserData]), mbInformation, MB_OK);
end;

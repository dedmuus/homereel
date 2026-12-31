; Makes Homereel-Setup.exe. See "Make the Installer" in the README.
; GStreamer and FFmpeg are downloaded from their own pages while installing, and kept in
; Homereel's folder, so nothing else on the PC changes and uninstalling removes them.

#ifndef App
  #define App "..\target\release\homereel.exe"
#endif
#define Version GetStringFileInfo(App, "ProductVersion")
#define GStreamer "1.28.10"
#define FFmpeg "9.1"

[Setup]
AppId={{6E0B3B0C-4B7E-4C55-9E0E-6D7B1F3A92C4}
AppName=Homereel
AppVersion={#Version}
AppPublisher=dedmuus
AppPublisherURL=https://github.com/dedmuus/homereel
UninstallDisplayIcon={app}\homereel.exe
UninstallDisplayName=Homereel
VersionInfoVersion={#Version}
; Only for this Windows user, so it needs no administrator and Homereel can update itself.
PrivilegesRequired=lowest
DefaultDirName={autopf}\Homereel
DisableProgramGroupPage=yes
DisableWelcomePage=no
DisableReadyPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
ArchiveExtraction=full
; GStreamer and FFmpeg.
ExtraDiskSpaceRequired=600000000
OutputDir=..\target\installer
OutputBaseFilename=Homereel-Setup
SolidCompression=yes
SetupIconFile=..\assets\icons\app.ico
WizardStyle=modern dark hidebevels
WizardBackColor=#1c1c1c
WizardImageFile=side.png
WizardSmallImageFile=icon.png
WizardSmallImageBackColor=#1c1c1c

[Messages]
SetupWindowTitle=Install Homereel
WelcomeLabel1=Welcome to Homereel
WelcomeLabel2=This installs Homereel {#Version}, with GStreamer to play videos and FFmpeg to make thumbnails and trim.%n%nUp to 650 MB is downloaded, so it can take a few minutes.%n%nYour videos are never changed.
FinishedHeadingLabel=Homereel is ready
FinishedLabel=Open it from the Start menu, then choose the folders with your videos.
FinishedLabelNoIcons=Open it, then choose the folders with your videos.
ClickFinish=

[Tasks]
Name: desktop; Description: "Add a shortcut to the desktop"; Flags: unchecked

[Files]
Source: "{#App}"; DestDir: "{app}"; DestName: "homereel.exe"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\fonts\RobotoSlab-Regular.ttf"; Flags: dontcopy

[Icons]
Name: "{autoprograms}\Homereel"; Filename: "{app}\homereel.exe"
Name: "{autodesktop}\Homereel"; Filename: "{app}\homereel.exe"; Tasks: desktop

[Run]
Filename: "{app}\homereel.exe"; Description: "Open Homereel"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\homereel.old.exe"
Type: filesandordirs; Name: "{app}\gstreamer"
Type: filesandordirs; Name: "{app}\ffmpeg"

[Code]
const
  { Homereel's colours, from ui/theme.slint, as $bbggrr. }
  Accent = $1c8af0;
  OnAccent = $081622;
  Track = $0c0c0c;
  FontName = 'Roboto Slab';
  { The folder in FFmpeg's zip. }
  FFmpegFolder = 'ffmpeg-{#FFmpeg}-essentials_build';

var
  MainButton, Bar, Fill, DownloadBar, DownloadFill: TPanel;
  Downloads: TDownloadWizardPage;

function AddFontResourceEx(Name: String; Flags, Reserved: Cardinal): Integer;
  external 'AddFontResourceExW@gdi32.dll stdcall setuponly';
function CreateRoundRectRgn(X1, Y1, X2, Y2, W, H: Integer): THandle;
  external 'CreateRoundRectRgn@gdi32.dll stdcall setuponly';
function SetTimer(Window: HWND; Id, Time: Cardinal; Call: Longword): Longword;
  external 'SetTimer@user32.dll stdcall setuponly';
function KillTimer(Window: HWND; Id: Longword): BOOL;
  external 'KillTimer@user32.dll stdcall setuponly';
function SetWindowRgn(Window: HWND; Region: THandle; Redraw: BOOL): Integer;
  external 'SetWindowRgn@user32.dll stdcall setuponly';

{ ---- what is there already ---- }

function GStreamerMark: String;
begin
  Result := ExpandConstant('{app}\gstreamer\homereel-{#GStreamer}.txt');
end;

function FFmpegMark: String;
begin
  Result := ExpandConstant('{app}\ffmpeg\homereel-{#FFmpeg}.txt');
end;

function NeedsGStreamer: Boolean;
begin
  Result := not FileExists(GStreamerMark);
end;

function NeedsFFmpeg: Boolean;
begin
  Result := not FileExists(FFmpegMark);
end;

function NeedsRuntime: Boolean;
begin
  Result := not FileExists(ExpandConstant('{sys}\vcruntime140_1.dll'));
end;

{ ---- the parts ---- }

{ Downloads what is missing before anything is changed. The text it returns is shown as a problem. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not (NeedsRuntime or NeedsGStreamer or NeedsFFmpeg) then
    Exit;
  Downloads.Clear;
  { Microsoft's link always gives the newest file, so there is no fixed checksum for it. }
  if NeedsRuntime then
    Downloads.Add('https://aka.ms/vs/17/release/vc_redist.x64.exe', 'Runtime.exe', '');
  if NeedsGStreamer then
    Downloads.Add('https://gstreamer.freedesktop.org/data/pkg/windows/{#GStreamer}/msvc/gstreamer-1.0-msvc-x86_64-{#GStreamer}.exe', 'GStreamer.exe', '7c43ad886d746267f818e84aeaddafca1f7d41099a35ef0762b7bef181d3df11');
  if NeedsFFmpeg then
    Downloads.Add('https://github.com/GyanD/codexffmpeg/releases/download/{#FFmpeg}/' + FFmpegFolder + '.zip', 'FFmpeg.zip', 'b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd');
  Downloads.Show;
  try
    try
      Downloads.Download;
    except
      if Downloads.AbortedByUser then
        Result := 'The download was stopped. Nothing was installed.'
      else
        Result := 'A download did not work. Check the internet connection and try again.' + #13#10#13#10 + GetExceptionMessage;
    end;
  finally
    Downloads.Hide;
  end;
end;

procedure InstallRuntime;
var
  Code: Integer;
begin
  WizardForm.StatusLabel.Caption := 'Installing the Visual C++ runtime. Windows may ask for permission.';
  Exec(ExpandConstant('{tmp}\Runtime.exe'), '/install /quiet /norestart', '', SW_SHOWNORMAL, ewWaitUntilTerminated, Code);
  if NeedsRuntime then
    RaiseException('The Visual C++ runtime was not installed. Homereel cannot run without it.');
end;

procedure InstallGStreamer;
var
  Folder: String;
  Code: Integer;
begin
  WizardForm.StatusLabel.Caption := 'Setting up GStreamer. This takes about a minute.';
  Folder := ExpandConstant('{app}\gstreamer');
  { An older version is replaced as a whole. }
  DelTree(Folder, True, True, True);
  { "portable" keeps it out of Windows' settings and list of apps. }
  if not Exec(ExpandConstant('{tmp}\GStreamer.exe'), '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER /NOICONS /portable=1 /TYPE=runtime /DIR="' + Folder + '"', '', SW_HIDE, ewWaitUntilTerminated, Code)
    or (Code <> 0) or not FileExists(Folder + '\bin\gstreamer-1.0-0.dll') then
    RaiseException('GStreamer could not be set up. Homereel cannot play videos without it.');
  { It examines all its plugins the first time it runs. Done here, the first video opens at once. }
  WizardForm.StatusLabel.Caption := 'Getting the player ready.';
  if not Exec(Folder + '\bin\gst-inspect-1.0.exe', 'playbin3', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
    Log('The plugins were not examined. The app does it when it first opens.');
  SaveStringToFile(GStreamerMark, 'Put here by the Homereel installer.', False);
end;

procedure InstallFFmpeg;
var
  From, Folder: String;
begin
  WizardForm.StatusLabel.Caption := 'Setting up FFmpeg.';
  From := ExpandConstant('{tmp}\') + FFmpegFolder;
  Folder := ExpandConstant('{app}\ffmpeg');
  ExtractArchive(ExpandConstant('{tmp}\FFmpeg.zip'), ExpandConstant('{tmp}'), '', True, nil);
  ForceDirectories(Folder);
  if not (FileCopy(From + '\bin\ffmpeg.exe', Folder + '\ffmpeg.exe', False)
    and FileCopy(From + '\bin\ffprobe.exe', Folder + '\ffprobe.exe', False)
    and FileCopy(From + '\LICENSE', Folder + '\LICENSE.txt', False)) then
    RaiseException('FFmpeg could not be set up. Homereel needs it for thumbnails and trimming.');
  SaveStringToFile(FFmpegMark, 'Put here by the Homereel installer.', False);
end;

{ ---- the look ---- }

function NewPanel(Parent: TWinControl; Color: TColor): TPanel;
begin
  Result := TPanel.Create(WizardForm);
  Result.Parent := Parent;
  Result.BevelOuter := bvNone;
  Result.ParentBackground := False;
  Result.StyleElements := [];
  Result.Color := Color;
end;

procedure RoundCorners(Panel: TPanel; Radius: Integer);
begin
  SetWindowRgn(Panel.Handle, CreateRoundRectRgn(0, 0, Panel.Width + 1, Panel.Height + 1, Radius, Radius), True);
end;

{ An orange bar over Windows' own one. }
function NewBar(Gauge: TNewProgressBar; var Fill: TPanel): TPanel;
begin
  Result := NewPanel(Gauge.Parent, Track);
  Result.SetBounds(Gauge.Left, Gauge.Top, Gauge.Width, Gauge.Height);
  Result.Anchors := Gauge.Anchors;
  Fill := NewPanel(Result, Accent);
  Fill.SetBounds(0, 0, 0, Result.Height);
  RoundCorners(Result, ScaleX(8));
end;

{ How wide the orange part of a bar is. }
function Part(Bar: TPanel; Done, All: Int64): Integer;
begin
  Result := Done * Bar.Width div All;
end;

function ShowDownload(const Url, FileName: String; const Progress, ProgressMax: Int64): Boolean;
begin
  if ProgressMax > 0 then
    DownloadFill.Width := Part(DownloadBar, Progress, ProgressMax);
  Result := True;
end;

{ For work whose end is not known: a piece that moves across the bar. }
procedure MoveFill(Window: HWND; Message: Cardinal; Id: Longword; Time: Cardinal);
begin
  Fill.Width := Bar.Width div 4;
  Fill.Left := Fill.Left + ScaleX(4);
  if Fill.Left > Bar.Width then
    Fill.Left := -Fill.Width;
end;

procedure MainButtonClick(Sender: TObject);
begin
  if WizardForm.NextButton.Enabled then
    WizardForm.NextButton.OnClick(WizardForm.NextButton);
end;

{ The real button stays below, so the keyboard and screen readers work as usual. }
procedure ShowMainButton;
begin
  MainButton.Caption := WizardForm.NextButton.Caption;
  MainButton.Visible := WizardForm.NextButton.Visible and WizardForm.NextButton.Enabled;
  MainButton.BringToFront;
end;

function InitializeSetup: Boolean;
begin
  ExtractTemporaryFile('RobotoSlab-Regular.ttf');
  { Only for this program. }
  AddFontResourceEx(ExpandConstant('{tmp}\RobotoSlab-Regular.ttf'), $10, 0);
  Result := True;
end;

procedure InitializeWizard;
begin
  WizardForm.Font.Name := FontName;
  WizardForm.WelcomeLabel1.Font.Name := FontName;
  WizardForm.FinishedHeadingLabel.Font.Name := FontName;
  WizardForm.PageNameLabel.Font.Name := FontName;
  WizardForm.PageNameLabel.Font.Style := [];

  MainButton := NewPanel(WizardForm.NextButton.Parent, Accent);
  MainButton.SetBounds(WizardForm.NextButton.Left, WizardForm.NextButton.Top, WizardForm.NextButton.Width, WizardForm.NextButton.Height);
  MainButton.Anchors := WizardForm.NextButton.Anchors;
  MainButton.Font.Color := OnAccent;
  MainButton.Cursor := crHand;
  MainButton.OnClick := @MainButtonClick;
  RoundCorners(MainButton, ScaleX(10));

  Bar := NewBar(WizardForm.ProgressGauge, Fill);
  Downloads := CreateDownloadPage('Downloading', 'GStreamer plays the videos. FFmpeg makes thumbnails and trims.', @ShowDownload);
  Downloads.ShowBaseNameInsteadOfUrl := True;
  DownloadBar := NewBar(Downloads.ProgressBar, DownloadFill);
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  ShowMainButton;
end;

{ Before Homereel's own files are copied, so a problem here leaves nothing half installed. }
procedure CurStepChanged(CurStep: TSetupStep);
var
  Timer: Longword;
begin
  if CurStep <> ssInstall then
    Exit;
  Timer := SetTimer(0, 0, 20, CreateCallback(@MoveFill));
  try
    if NeedsRuntime then
      InstallRuntime;
    if NeedsGStreamer then
      InstallGStreamer;
    if NeedsFFmpeg then
      InstallFFmpeg;
  finally
    KillTimer(0, Timer);
    Fill.Left := 0;
    Fill.Width := 0;
  end;
end;

procedure CurInstallProgressChanged(CurProgress, MaxProgress: Integer);
begin
  if MaxProgress > 0 then
    Fill.Width := Part(Bar, CurProgress, MaxProgress);
end;

{ ---- uninstalling ---- }

{ Takes out what "Set up..." in the app's settings wrote, unless it is for another copy. }
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Command: String;
  Ends: TArrayOfString;
  I: Integer;
begin
  if CurUninstallStep <> usUninstall then
    Exit;
  if not RegQueryStringValue(HKCU, 'Software\Classes\Homereel.Video\shell\open\command', '', Command)
    or (Pos(Lowercase(ExpandConstant('{app}\homereel.exe')), Lowercase(Command)) = 0) then
    Exit;
  RegDeleteValue(HKCU, 'Software\RegisteredApplications', 'Homereel');
  RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Homereel');
  RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\Homereel.Video');
  { The same list as VIDEO_TYPES in the app. }
  Ends := ['mp4', 'm4v', 'mov', 'mkv', 'webm', 'avi', 'wmv', 'mpg', 'mpeg', 'ts', 'm2ts', 'mts', 'flv', '3gp'];
  for I := 0 to GetArrayLength(Ends) - 1 do
    RegDeleteValue(HKCU, 'Software\Classes\.' + Ends[I] + '\OpenWithProgids', 'Homereel.Video');
end;

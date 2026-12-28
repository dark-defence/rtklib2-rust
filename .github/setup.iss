; Setup program of rtklib2 GUI for Windows, x86-64 and ARM64, for the current user.
; .github/packages.py builds it and gives Version, and Stage: a folder with the
; program of each CPU type and the license texts.

[Setup]
; Windows knows an installed program by this id. It never changes.
AppId=585F161B-47F7-4A09-984E-6A9BEB902A41
AppName=rtklib2 GUI
AppVersion={#Version}
AppPublisher=rtklib2 developers
AppPublisherURL=https://github.com/dark-defence/rtklib2-rust
; No administrator rights: the program goes into the folders of the user.
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible or arm64
ArchitecturesInstallIn64BitMode=x64compatible or arm64
DefaultDirName={autopf}\rtklib2 GUI
DisableDirPage=yes
DisableProgramGroupPage=yes
UninstallDisplayName=rtklib2 GUI
UninstallDisplayIcon={app}\rtklib2-gui.exe
WizardStyle=modern
SolidCompression=yes

[Files]
; ignoreversion: the program has no version block, so an update could keep the old file.
Source: "{#Stage}\x86_64\rtklib2-gui.exe"; DestDir: "{app}"; Flags: ignoreversion; Check: not IsArm64
Source: "{#Stage}\aarch64\rtklib2-gui.exe"; DestDir: "{app}"; Flags: ignoreversion; Check: IsArm64
Source: "{#Stage}\texts\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\rtklib2 GUI"; Filename: "{app}\rtklib2-gui.exe"; WorkingDir: "{%USERPROFILE}"

[Run]
; The box "Start rtklib2 GUI" on the last page. A silent install skips it.
Filename: "{app}\rtklib2-gui.exe"; Description: "Start rtklib2 GUI"; WorkingDir: "{%USERPROFILE}"; Flags: postinstall nowait skipifsilent

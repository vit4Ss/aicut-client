# CI: install the built installer silently, let the installed AICut update itself (the mock backend offers the
# same installer as version 99.0.0), check the updater ran the installer and AICut came back, then uninstall.
param([Parameter(Mandatory)][string]$Installer, [Parameter(Mandatory)][string]$Version)
$ErrorActionPreference = 'Stop'
$Installer = (Resolve-Path $Installer).Path
$dir = Join-Path $env:LOCALAPPDATA 'Programs\AICut'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{4C34FF09-88F2-4709-A58C-E630D04C86CA}_is1'
$work = Join-Path $PWD 'installer-test'
New-Item -ItemType Directory -Force -Path $work | Out-Null

function Stamp([string]$what) { Write-Host "[$((Get-Date).ToString('HH:mm:ss'))] $what" }

# Start-Process -Wait waits for every child process too, with no limit; this waits for the process itself, up to
# $seconds, and says what was still running if it did not finish.
# Every process this test starts writes to files, never to the step's own output: a child that inherits the
# step's pipes and outlives the script (an installer's helper, the relaunched AICut) keeps the step running
# forever — past its timeout — and the log is lost.
$script:n = 0
function Logs([string]$name) { $script:n++; @{ RedirectStandardOutput = "$work\$name-$($script:n).out.log"; RedirectStandardError = "$work\$name-$($script:n).err.log" } }

# Leftovers that could hold files or the step: AICut, its installer / uninstaller and their temporary copies.
function Sweep([string]$when) {
  $left = Get-Process | Where-Object { $_.ProcessName -match '^(aicut|unins\d+|_iu.*|AICut-Setup.*|is-.*)$' }
  foreach ($x in $left) { Write-Host "leftover after ${when}: $($x.ProcessName) $($x.Id) responding=$($x.Responding)"; Stop-Process -Id $x.Id -Force -ErrorAction SilentlyContinue }
  Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and -not $_.Responding } | ForEach-Object { Write-Host "not responding: $($_.ProcessName) $($_.Id) '$($_.MainWindowTitle)'" }
}

function RunAndWait([string]$file, [string]$argLine, [int]$seconds, [string]$what) {
  $o = Logs ([IO.Path]::GetFileNameWithoutExtension($file))
  $proc = Start-Process -FilePath $file -ArgumentList $argLine -PassThru @o
  if (-not $proc.WaitForExit($seconds * 1000)) {
    Sweep $what
    Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
    throw "timed out after $seconds s: $what"
  }
  $proc
}

function WaitFor([scriptblock]$cond, [int]$seconds, [string]$what) {
  $deadline = (Get-Date).AddSeconds($seconds)
  while (-not (& $cond)) {
    if ((Get-Date) -gt $deadline) { throw "timed out: $what" }
    Start-Sleep -Seconds 2
  }
}

# 1. first install, silent, per user, with the folders a user would pick on the 选择文件夹 page
$data = Join-Path $env:APPDATA 'AICut'
Remove-Item (Join-Path $data 'install.ini') -ErrorAction SilentlyContinue
if (Test-Path (Join-Path $data 'aicut.db')) { throw "this runner already has $data\aicut.db: not a first install" }
$wantProjects = Join-Path $work '我的项目'
$wantLibrary = Join-Path $work '素材 库'
Stamp 'installing'
$p = RunAndWait $Installer "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- `"/LOG=$work\install.log`" `"/PROJECTSDIR=$wantProjects`" `"/LIBRARYDIR=$wantLibrary`" /THEME=light" 240 'first install'
Stamp 'installed' 
if ($p.ExitCode -ne 0) { throw "installer exited with $($p.ExitCode)" }
# the choices wait in install.ini for AICut's first start
$ini = Get-Content (Join-Path $data 'install.ini') -Encoding UTF8
Write-Host "install.ini: $($ini -join ' | ')"
foreach ($want in "projects=$wantProjects", "library=$wantLibrary", 'theme=light', 'auto_update=1') {
  if ($ini -notcontains $want) { throw "install.ini lacks '$want'" }
}
if ((Get-ItemProperty 'HKCU:\Software\Classes\.aicut').'(default)' -ne 'AICut.Project') { throw '.aicut is not associated with AICut' }
$open = (Get-ItemProperty 'HKCU:\Software\Classes\AICut.Project\shell\open\command').'(default)'
Write-Host ".aicut opens with: $open"
if ($open -notlike '*aicut.exe*%1*') { throw "odd open command: $open" }
foreach ($f in 'aicut.exe', 'ffmpeg.exe', 'ffprobe.exe', 'unins000.exe') {
  if (-not (Test-Path (Join-Path $dir $f))) { throw "missing after install: $f" }
}
$dv = (Get-ItemProperty $key).DisplayVersion
Write-Host "installed AICut $dv in $dir"
if ($dv -ne $Version) { throw "DisplayVersion is $dv, want $Version" }
if (-not (Get-ChildItem $dir -Filter 'avcodec-*.dll')) { throw 'FFmpeg DLLs not installed next to aicut.exe' }
if (-not (Test-Path (Join-Path ([Environment]::GetFolderPath('Programs')) 'AICut.lnk'))) { throw 'no Start menu shortcut' }

# 2. the installed app updates itself: check → download → verify → run the installer → quit → started again
Stamp 'self-update' 
$mockArgs = "scripts\mock_backend.py --port 8790 --release `"$Installer`" --release-version 99.0.0"
$mock = Start-Process -FilePath python -ArgumentList $mockArgs -PassThru -RedirectStandardOutput "$work\mock.out.log" -RedirectStandardError "$work\mock.err.log"
Start-Sleep -Seconds 2
$env:AICUT_HOME = Join-Path $work 'home'
$env:AICUT_UPDATE_URL = 'http://127.0.0.1:8790'
$env:AICUT_UPDATE_LOG = Join-Path $work 'update.log'
$env:RUST_LOG = 'info'
$app = Start-Process -FilePath (Join-Path $dir 'aicut.exe') -ArgumentList '--update-now --update-install' -PassThru -RedirectStandardError "$work\app.log" -RedirectStandardOutput "$work\app.out.log"
try {
  WaitFor { $app.HasExited } 180 'AICut quitting for the update'
  Write-Host "AICut quit for the update (exit $($app.ExitCode))"
  WaitFor { (Test-Path $env:AICUT_UPDATE_LOG) -and (Select-String -Path $env:AICUT_UPDATE_LOG -Pattern 'Installation process succeeded' -Quiet) } 180 'the update install'
  Write-Host 'update installed'
  WaitFor { @(Get-Process aicut -ErrorAction SilentlyContinue).Count -gt 0 } 60 'AICut starting again'
  Write-Host 'AICut started again after the update'
  $downloaded = Get-ChildItem (Join-Path $env:AICUT_HOME 'cache\updates') -Filter 'AICut-Setup-99.0.0.exe'
  if (-not $downloaded) { throw 'no downloaded installer in cache\updates' }
  if ((Get-FileHash $downloaded.FullName).Hash -ne (Get-FileHash $Installer).Hash) { throw 'downloaded installer differs' }
} finally {
  Sweep 'the self-update'
  Stop-Process -Id $mock.Id -Force -ErrorAction SilentlyContinue
  Get-Content "$work\app.log" -ErrorAction SilentlyContinue | Select-String 'update|install' | ForEach-Object { Write-Host "app: $_" }
  Get-Content "$work\mock.out.log" -ErrorAction SilentlyContinue | ForEach-Object { Write-Host $_ }
}

# 3. uninstall: program gone, user data (AICUT_HOME) untouched
Start-Sleep -Seconds 2
Stamp 'uninstalling'
$p = RunAndWait (Join-Path $dir 'unins000.exe') '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' 180 'uninstall'
Stamp 'uninstaller done' 
WaitFor { -not (Test-Path (Join-Path $dir 'aicut.exe')) } 90 'uninstall'
if (Test-Path $key) { throw 'uninstall key left behind' }
if (Test-Path 'HKCU:\Software\Classes\AICut.Project') { throw '.aicut association left behind' }
Remove-Item (Join-Path $data 'install.ini') -ErrorAction SilentlyContinue
if (-not (Test-Path $env:AICUT_HOME)) { throw 'uninstall removed user data' }
Write-Host 'uninstalled; user data kept'
Sweep 'the uninstall'
Stamp 'done'

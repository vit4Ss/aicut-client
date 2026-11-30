# CI: drive the real AICut window with the mouse on the runner (runs on its own, before the installer is published):
#   - hover animations on a home card and on the close button (screenshots)
#   - the title bar buttons: maximize, restore, minimize, close
#   - double-clicking the empty title bar must NOT maximize
# Fails the build when a button does nothing.
$ErrorActionPreference = 'Stop'
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop } catch { Write-Host "Set-DisplayResolution failed: $_" }
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class W {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
}
"@

New-Item -ItemType Directory -Force -Path screenshots | Out-Null
$exe = Resolve-Path 'package\aicut.exe'
$env:AICUT_HOME = Join-Path $PWD 'aicut-window-test'
$env:AICUT_UPDATE_URL = 'http://127.0.0.1:9'

function Grab($name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $bmp.Save("screenshots\$name.png", [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose()
}

# (names avoid PowerShell aliases: `move` is Move-Item)
# client area on screen, and the scale (logical px → physical)
function Client($h) {
  $r = New-Object W+RECT
  [W]::GetClientRect($h, [ref]$r) | Out-Null
  $p = New-Object W+POINT
  [W]::ClientToScreen($h, [ref]$p) | Out-Null
  $s = [W]::GetDpiForWindow($h) / 96.0
  @{ X = $p.X; Y = $p.Y; W = $r.R; H = $r.B; S = $s }
}

# the title bar buttons are 46 px wide at the right end of the 44 px title bar
function Button($h, [int]$fromRight) {
  $c = Client $h
  @{ X = [int]($c.X + $c.W - (46 * $fromRight - 23) * $c.S); Y = [int]($c.Y + 22 * $c.S) }
}

function MouseTo($pt) { [W]::SetCursorPos($pt.X, $pt.Y) | Out-Null; Start-Sleep -Milliseconds 120; [W]::SetCursorPos($pt.X + 1, $pt.Y) | Out-Null }
function MouseClick($pt) {
  MouseTo $pt
  Start-Sleep -Milliseconds 250
  [W]::mouse_event(0x2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 80
  [W]::mouse_event(0x4, 0, 0, 0, [UIntPtr]::Zero)
}
function MouseDoubleClick($pt) {
  MouseTo $pt
  Start-Sleep -Milliseconds 250
  foreach ($i in 1, 2) {
    [W]::mouse_event(0x2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40
    [W]::mouse_event(0x4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 60
  }
}

$p = Start-Process -FilePath $exe -ArgumentList '--theme light --screen home' -PassThru -RedirectStandardError 'screenshots\window-test.log' -RedirectStandardOutput 'screenshots\window-test.out.log'
$failures = @()
try {
  $h = [IntPtr]::Zero
  for ($i = 0; $i -lt 30 -and $h -eq [IntPtr]::Zero; $i++) { Start-Sleep -Seconds 1; $p.Refresh(); $h = $p.MainWindowHandle }
  if ($h -eq [IntPtr]::Zero) { throw 'AICut window did not appear' }
  [W]::ShowWindow($h, 1) | Out-Null   # SW_SHOWNORMAL
  [W]::SetForegroundWindow($h) | Out-Null
  Start-Sleep -Seconds 4
  $c = Client $h
  Write-Host "client area: $($c.X),$($c.Y) $($c.W)x$($c.H) scale $($c.S)"

  # hover: the 新建宣传片 card (sidebar 232 + 40 padding, card top 140) and the close button
  MouseTo @{ X = [int]($c.X + 420 * $c.S); Y = [int]($c.Y + 214 * $c.S) }
  Start-Sleep -Milliseconds 700
  Grab 'hover-card-light'
  MouseTo (Button $h 1)
  Start-Sleep -Milliseconds 700
  Grab 'hover-close-light'

  # maximize, then restore, with the button
  MouseClick (Button $h 2)
  Start-Sleep -Seconds 2
  if (-not [W]::IsZoomed($h)) { $failures += 'maximize button did not maximize' } else { Write-Host 'maximize: ok' }
  Grab 'window-maximized'
  MouseClick (Button $h 2)
  Start-Sleep -Seconds 2
  if ([W]::IsZoomed($h)) { $failures += 'maximize button did not restore'; [W]::ShowWindow($h, 9) | Out-Null } else { Write-Host 'restore: ok' }

  # double-click on the empty middle of the title bar: stays as it is
  $c = Client $h
  MouseDoubleClick @{ X = [int]($c.X + $c.W / 2); Y = [int]($c.Y + 20 * $c.S) }
  Start-Sleep -Seconds 2
  if ([W]::IsZoomed($h)) { $failures += 'double-clicking the title bar maximized the window'; [W]::ShowWindow($h, 9) | Out-Null } else { Write-Host 'title bar double-click: stays (ok)' }

  # minimize, bring back
  MouseClick (Button $h 3)
  Start-Sleep -Seconds 2
  if (-not [W]::IsIconic($h)) { $failures += 'minimize button did not minimize' } else { Write-Host 'minimize: ok' }
  [W]::ShowWindow($h, 9) | Out-Null   # SW_RESTORE
  [W]::SetForegroundWindow($h) | Out-Null
  Start-Sleep -Seconds 2

  # close
  MouseClick (Button $h 1)
  $p.WaitForExit(15000) | Out-Null
  if (-not $p.HasExited) { $failures += 'close button did not close AICut' } else { Write-Host 'close: ok' }
} finally {
  if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
}
# The project's one page, in a project made here: a 24 s sample (three pictures, with sound) is imported and opens
# as 原片 (player) with the 片段条 under its picture. Then: click the middle of the strip, cut there with S, drag that
# cut 100 px, play with Space; add the segment to the timeline twice, drag the first clip up into a 画中画 track and
# back down; drag the left panel's strip onto the player — they swap —, drag the bar right of the left column
# 100 px, open the project menu, switch the player to 原片 and 成片 with its tabs, go home with the logo.
function MouseDrag($from, $to) {
  MouseTo $from
  Start-Sleep -Milliseconds 300
  [W]::mouse_event(0x2, 0, 0, 0, [UIntPtr]::Zero)
  for ($i = 1; $i -le 15; $i++) {
    Start-Sleep -Milliseconds 30
    [W]::SetCursorPos([int]($from.X + ($to.X - $from.X) * $i / 15), [int]($from.Y + ($to.Y - $from.Y) * $i / 15)) | Out-Null
  }
  Start-Sleep -Milliseconds 200
  [W]::mouse_event(0x4, 0, 0, 0, [UIntPtr]::Zero)
}
$env:AICUT_HOME = Join-Path $PWD 'aicut-window-home'
Remove-Item -Recurse -Force $env:AICUT_HOME -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $env:AICUT_HOME | Out-Null
$sample = Join-Path $env:AICUT_HOME 'sample.mp4'
& (Resolve-Path 'package\ffmpeg.exe') -hide_banner -loglevel error -y -f lavfi -i 'testsrc2=s=1280x720:d=8:r=30' -f lavfi -i 'smptebars=s=1280x720:d=8:r=30' `
  -f lavfi -i 'testsrc=s=1280x720:d=8:r=30' -f lavfi -i 'sine=f=330:d=24' -filter_complex '[0:v][1:v][2:v]concat=n=3:v=1:a=0[v]' `
  -map '[v]' -map 3:a -c:v mpeg4 -q:v 4 -c:a aac -shortest $sample
if (-not (Test-Path $sample)) { throw 'could not make the sample video' }
$env:RUST_LOG = 'info'
$p = Start-Process -FilePath $exe -ArgumentList "--theme dark --import `"$sample`"" -PassThru -RedirectStandardError 'screenshots\dock-test.log' -RedirectStandardOutput 'screenshots\dock-test.out.log'
try {
  $h = [IntPtr]::Zero
  for ($i = 0; $i -lt 30 -and $h -eq [IntPtr]::Zero; $i++) { Start-Sleep -Seconds 1; $p.Refresh(); $h = $p.MainWindowHandle }
  if ($h -eq [IntPtr]::Zero) { throw 'AICut window did not appear (panels)' }
  [W]::ShowWindow($h, 1) | Out-Null
  [W]::SetForegroundWindow($h) | Out-Null
  Start-Sleep -Seconds 15   # import + local analysis of the sample
  $c = Client $h
  Grab 'dock-default'
  # The 原片 player (centre, x 467–1088) with its 片段条 under the picture (default layout at 1440×900): the strip
  # spans x 481–1074 for the whole 24 s file — segment row ~y 436, picture row ~y 470 —, its tools ~y 552 (加入剪辑
  # ~x 657). Middle of the file (12 s): cut there with S, drag that cut 100 px, play with Space, stop.
  MouseClick @{ X = [int]($c.X + 778 * $c.S); Y = [int]($c.Y + 470 * $c.S) }
  Start-Sleep -Seconds 1
  [System.Windows.Forms.SendKeys]::SendWait('s')
  Start-Sleep -Seconds 2
  Grab 'source-cut'
  MouseDrag @{ X = [int]($c.X + 778 * $c.S); Y = [int]($c.Y + 436 * $c.S) } @{ X = [int]($c.X + 878 * $c.S); Y = [int]($c.Y + 436 * $c.S) }
  Start-Sleep -Seconds 2
  [System.Windows.Forms.SendKeys]::SendWait(' ')
  Start-Sleep -Seconds 3
  Grab 'source-playing'
  [System.Windows.Forms.SendKeys]::SendWait(' ')
  Start-Sleep -Seconds 1
  # 加入剪辑 twice: two clips on the one timeline (main track ~y 744–794, from x 117 at 80 px a second); a press on
  # an empty spot of the timeline brings the player back to 成片
  MouseClick @{ X = [int]($c.X + 657 * $c.S); Y = [int]($c.Y + 552 * $c.S) }
  Start-Sleep -Seconds 1
  MouseClick @{ X = [int]($c.X + 657 * $c.S); Y = [int]($c.Y + 552 * $c.S) }
  Start-Sleep -Seconds 2
  MouseClick @{ X = [int]($c.X + 1300 * $c.S); Y = [int]($c.Y + 700 * $c.S) }
  Start-Sleep -Seconds 1
  # like 剪映: the first clip dragged up a row becomes a 画中画 on a new track (~y 690–740) …
  MouseDrag @{ X = [int]($c.X + 600 * $c.S); Y = [int]($c.Y + 768 * $c.S) } @{ X = [int]($c.X + 600 * $c.S); Y = [int]($c.Y + 708 * $c.S) }
  Start-Sleep -Seconds 2
  Grab 'clip-to-pip'
  # … and dragged back down it goes into the main track
  MouseDrag @{ X = [int]($c.X + 600 * $c.S); Y = [int]($c.Y + 714 * $c.S) } @{ X = [int]($c.X + 600 * $c.S); Y = [int]($c.Y + 774 * $c.S) }
  Start-Sleep -Seconds 2
  Grab 'pip-to-main'
  # the timeline's zoom slider (toolbar, ~x 1246–1356, y 625): a press near its right end zooms right in
  MouseClick @{ X = [int]($c.X + 1350 * $c.S); Y = [int]($c.Y + 625 * $c.S) }
  Start-Sleep -Seconds 1
  Grab 'timeline-zoomed'
  # default layout: left column 32 % (461 px), centre 467–1088, strips 30 px under the 44 px title bar; the left
  # strip is grabbed by its grip at the far left (its tabs — 素材 … 宣传任务 — fill most of the strip)
  MouseDrag @{ X = [int]($c.X + 16 * $c.S); Y = [int]($c.Y + 59 * $c.S) } @{ X = [int]($c.X + 800 * $c.S); Y = [int]($c.Y + 300 * $c.S) }
  Start-Sleep -Seconds 2
  Grab 'dock-swapped'
  MouseDrag @{ X = [int]($c.X + 463 * $c.S); Y = [int]($c.Y + 300 * $c.S) } @{ X = [int]($c.X + 563 * $c.S); Y = [int]($c.Y + 300 * $c.S) }
  Start-Sleep -Seconds 2
  Grab 'dock-resized'
  # 菜单 in the title bar (right of the logo, in the title bar's drag area) opens the project menu
  MouseClick @{ X = [int]($c.X + 128 * $c.S); Y = [int]($c.Y + 22 * $c.S) }
  Start-Sleep -Seconds 2
  Grab 'project-menu'
  MouseClick @{ X = [int]($c.X + 420 * $c.S); Y = [int]($c.Y + 400 * $c.S) }   # closes the menu: right of it (x 104–404), on the player (now on the left, 0–563)
  Start-Sleep -Seconds 1
  # the player's 原片 tab, then 成片 (the player is on the left now: 原片 ~x 48, 成片 ~x 92 in its strip)
  MouseClick @{ X = [int]($c.X + 48 * $c.S); Y = [int]($c.Y + 58 * $c.S) }
  Start-Sleep -Seconds 1
  MouseClick @{ X = [int]($c.X + 92 * $c.S); Y = [int]($c.Y + 58 * $c.S) }
  Start-Sleep -Seconds 2
  Grab 'workspace-edit'
  # right-click the file in the 素材 panel (in the centre now, from x 566; its row ~y 181): the file's menu
  [W]::SetCursorPos([int]($c.X + 646 * $c.S), [int]($c.Y + 181 * $c.S)) | Out-Null
  Start-Sleep -Milliseconds 300
  [W]::mouse_event(0x8, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 80
  [W]::mouse_event(0x10, 0, 0, 0, [UIntPtr]::Zero)
  Start-Sleep -Seconds 1
  Grab 'asset-menu'
  MouseClick @{ X = [int]($c.X + 420 * $c.S); Y = [int]($c.Y + 400 * $c.S) }   # outside the menu: closes it
  Start-Sleep -Seconds 1
  # 布局 in the title bar (right, beside 任务中心): hide the timeline, then close the menu
  MouseClick @{ X = [int]($c.X + 1132 * $c.S); Y = [int]($c.Y + 22 * $c.S) }
  Start-Sleep -Seconds 1
  MouseClick @{ X = [int]($c.X + 1000 * $c.S); Y = [int]($c.Y + 162 * $c.S) }
  Start-Sleep -Seconds 1
  Grab 'layout-menu'
  MouseClick @{ X = [int]($c.X + 420 * $c.S); Y = [int]($c.Y + 400 * $c.S) }
  Start-Sleep -Seconds 1
  # the AICut logo in the title bar goes back to 首页 (it sits in the title bar's drag area)
  MouseClick @{ X = [int]($c.X + 45 * $c.S); Y = [int]($c.Y + 22 * $c.S) }
  Start-Sleep -Seconds 2
  Grab 'back-home'
  # the line right of the 首页 side bar (232 px): drag it 80 px wider, then far to the left (it folds to icons)
  MouseDrag @{ X = [int]($c.X + 232 * $c.S); Y = [int]($c.Y + 400 * $c.S) } @{ X = [int]($c.X + 312 * $c.S); Y = [int]($c.Y + 400 * $c.S) }
  Start-Sleep -Seconds 1
  Grab 'sidebar-wider'
  MouseDrag @{ X = [int]($c.X + 312 * $c.S); Y = [int]($c.Y + 400 * $c.S) } @{ X = [int]($c.X + 60 * $c.S); Y = [int]($c.Y + 400 * $c.S) }
  Start-Sleep -Seconds 1
  Grab 'sidebar-folded'
} finally {
  if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
}
Start-Sleep -Seconds 1
$log = Get-Content 'screenshots\dock-test.log' -ErrorAction SilentlyContinue
$log | Select-String 'layout' | ForEach-Object { Write-Host "app: $_" }
if (-not ($log | Select-String -SimpleMatch 'workspace: Source')) { $failures += 'the imported file did not open as 原片' } else { Write-Host 'opens on 原片: ok' }
if (-not ($log | Select-String -SimpleMatch 'layout workspace: ["player", "side", "inspect", "timeline"]')) { $failures += 'dragging the left panel onto the player did not swap them' } else { Write-Host 'panel swap: ok' }
if (-not ($log | Select-String -Pattern 'layout workspace resized: left 0\.3[89]')) { $failures += 'dragging the bar did not widen the left column' } else { Write-Host 'bar drag: ok' }
if (-not ($log | Select-String -SimpleMatch 'project menu')) { $failures += 'clicking the project name did not open the project menu' } else { Write-Host 'project menu: ok' }
$cuts = @($log | Select-String -Pattern 'segments of .*: (\d+) -> (\d+) \((\w+)\)' | ForEach-Object { , @([int]$_.Matches[0].Groups[1].Value, [int]$_.Matches[0].Groups[2].Value) })
if (-not ($cuts | Where-Object { $_[1] -eq $_[0] + 1 })) { $failures += 'S on the 片段条 did not cut the segment' } else { Write-Host 'source cut (S): ok' }
if (-not ($cuts | Where-Object { $_[1] -eq $_[0] })) { $failures += 'dragging a cut on the 片段条 did not move it' } else { Write-Host 'source cut drag: ok' }
if (-not ($log | Select-String -Pattern 'zoom slider: (\d{3,})\.')) { $failures += 'the timeline zoom slider did not zoom in' } else { Write-Host 'timeline zoom slider: ok' }
if (-not ($log | Select-String -SimpleMatch 'clip 0 → 画中画 track 1')) { $failures += 'dragging a main clip up did not make it a 画中画' } else { Write-Host 'main clip → 画中画: ok' }
if (-not ($log | Select-String -SimpleMatch '画中画 0 → main at')) { $failures += 'dragging the 画中画 down did not put it on the main track' } else { Write-Host '画中画 → main track: ok' }
if (-not ($log | Select-String -SimpleMatch 'source playback: first frame')) { $failures += 'Space did not play the 原片' } else { Write-Host 'source playback: ok' }
if (-not ($log | Select-String -Pattern 'source playback: first frame.*\(libmpv\)')) { $failures += 'the 原片 did not play with libmpv (libmpv-2.dll next to aicut.exe)' } else { Write-Host 'source playback with libmpv: ok' }
if (-not ($log | Select-String -SimpleMatch 'asset menu: sample.mp4')) { $failures += 'right-clicking the file did not open its menu' } else { Write-Host 'file right-click menu: ok' }
if (-not ($log | Select-String -SimpleMatch 'workspace: Edit')) { $failures += 'the timeline / the player''s 成片 tab did not switch to the cut' } else { Write-Host '成片 tab: ok' }
if (-not ($log | Select-String -Pattern 'sidebar: width 3[01]\d folded false')) { $failures += 'dragging the side bar''s edge did not widen it' } else { Write-Host 'side bar edge drag: ok' }
if (-not ($log | Select-String -Pattern 'split cursor shown \(\d+ px\)')) { $failures += 'the side bar''s edge did not show the split cursor' } else { Write-Host 'split cursor: ok' }
if (-not ($log | Select-String -Pattern 'sidebar: width \d+ folded true')) { $failures += 'dragging the side bar''s edge far left did not fold it' } else { Write-Host 'side bar edge fold: ok' }
if (-not ($log | Select-String -SimpleMatch 'layout menu: timeline hidden')) { $failures += 'the 布局 menu did not hide the timeline' } else { Write-Host '布局 menu: ok' }
if (-not ($log | Select-String -SimpleMatch 'home from the title bar')) { $failures += 'clicking the AICut logo did not go back to 首页' } else { Write-Host 'logo → 首页: ok' }

if ($failures.Count -gt 0) { throw ('window test: ' + ($failures -join '; ')) }
Write-Host 'window test passed'

# CI: drive the real AICut window with the mouse on the runner:
#   - hover animations on a home card and on the close button (screenshots)
#   - the title bar buttons: maximize, restore, minimize, close
#   - double-clicking the empty title bar must NOT maximize
# Fails the build when a button does nothing.
$ErrorActionPreference = 'Stop'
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

$p = Start-Process -FilePath $exe -ArgumentList '--theme light --screen home' -PassThru -RedirectStandardError 'screenshots\window-test.log'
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
if ($failures.Count -gt 0) { throw ('window test: ' + ($failures -join '; ')) }
Write-Host 'window test passed'

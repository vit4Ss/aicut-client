# Launch aicut.exe on the CI runner for a few screens/themes and save full-screen PNGs to ./screenshots.
$ErrorActionPreference = 'Continue'
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop } catch { Write-Host "Set-DisplayResolution failed: $_" }
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
New-Item -ItemType Directory -Force -Path screenshots | Out-Null
$exe = Resolve-Path 'target\release\aicut.exe'
$shots = @('export', 'export-progress', 'export-done', 'export-failed', 'editor-music')
foreach ($theme in @('dark', 'light')) {
  foreach ($screen in $shots) {
    $name = "$screen-$theme"
    $env:RUST_LOG = 'info'
    $p = Start-Process -FilePath $exe -ArgumentList @('--screen', $screen, '--theme', $theme) -PassThru `
         -RedirectStandardError "screenshots\$name.log" -RedirectStandardOutput "screenshots\$name.out.log"
    Start-Sleep -Seconds 12
    $alive = -not $p.HasExited
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $bmp.Save("screenshots\$name.png", [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
    Write-Host "$name : running=$alive screen=$($b.Width)x$($b.Height)"
    if ($alive) { Stop-Process -Id $p.Id -Force } else { Write-Host "  exited with code $($p.ExitCode)" }
    Start-Sleep -Seconds 1
  }
}

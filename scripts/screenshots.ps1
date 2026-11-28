# Runs package\aicut.exe on the CI runner and saves full-screen PNGs to .\screenshots.
# Real-data shots use a throwaway AICUT_HOME and sample footage made with the bundled FFmpeg.
$ErrorActionPreference = 'Continue'
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop } catch { Write-Host "Set-DisplayResolution failed: $_" }
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
New-Item -ItemType Directory -Force -Path screenshots, samples | Out-Null
$exe = Resolve-Path 'package\aicut.exe'
$ff = Resolve-Path 'package\ffmpeg.exe'
$env:AICUT_HOME = Join-Path $PWD 'aicut-home'
$env:RUST_LOG = 'info'
# keep the in-app updater away from the real server during screenshots (installer_test.ps1 covers it)
$env:AICUT_UPDATE_URL = 'http://127.0.0.1:9'

function Grab($name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $bmp.Save("screenshots\$name.png", [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose()
}

function Shot($name, [string[]]$argv, $wait) {
  # Quote every argument: Start-Process joins the array with spaces, which splits paths like "营地实拍 A.mp4".
  $line = ($argv | ForEach-Object { '"' + $_ + '"' }) -join ' '
  $p = Start-Process -FilePath $exe -ArgumentList $line -PassThru -RedirectStandardError "screenshots\$name.log" -RedirectStandardOutput "screenshots\$name.out.log"
  Start-Sleep -Seconds $wait
  $alive = -not $p.HasExited
  Grab $name
  Write-Host "$name : running=$alive"
  if ($alive) { Stop-Process -Id $p.Id -Force } else { Write-Host "  exited with code $($p.ExitCode)" }
  Start-Sleep -Seconds 1
}

# Sample footage: two clips with hard cuts (photos from the design) + a still image.
$img = 'assets\images'
& $ff -hide_banner -loglevel error -y -loop 1 -t 2 -i "$img\mountain_h.jpg" -loop 1 -t 2.5 -i "$img\pack_h.jpg" -loop 1 -t 3 -i "$img\cup_h.jpg" -f lavfi -i "sine=f=330:d=7.5" `
  -filter_complex "[0:v]scale=1280:720,setsar=1[a];[1:v]scale=1280:720,setsar=1[b];[2:v]scale=1280:720,setsar=1[c];[a][b][c]concat=n=3:v=1:a=0,fps=30[v]" `
  -map "[v]" -map 3:a -c:v mpeg4 -q:v 3 -c:a aac -shortest "samples\营地实拍 A.mp4"
& $ff -hide_banner -loglevel error -y -loop 1 -t 3 -i "$img\pour_h.jpg" -loop 1 -t 3 -i "$img\pour2_h.jpg" -loop 1 -t 4 -i "$img\beans_h.jpg" `
  -filter_complex "[0:v]scale=1280:720,setsar=1[a];[1:v]scale=1280:720,setsar=1[b];[2:v]scale=1280:720,setsar=1[c];[a][b][c]concat=n=3:v=1:a=0,fps=30[v]" `
  -map "[v]" -c:v mpeg4 -q:v 3 "samples\冲煮实拍 B.mp4"
Copy-Item "$img\detail_v.jpg" "samples\品牌图.jpg"
& $ff -hide_banner -loglevel error -y -f lavfi -i "sine=f=523:d=4,volume=0.5" "samples\配乐.wav"
# A 9:16 reference with six hard cuts (2 / 2.5 / 2.5 / 4 / 2 / 2 s) for 参考片复刻.
& $ff -hide_banner -loglevel error -y -loop 1 -t 2 -i "$img\ref_mountain_v.jpg" -loop 1 -t 2.5 -i "$img\ref_pack_v.jpg" -loop 1 -t 2.5 -i "$img\ref_pour_v.jpg" `
  -loop 1 -t 4 -i "$img\ref_steam_v.jpg" -loop 1 -t 2 -i "$img\ref_beans_v.jpg" -loop 1 -t 2 -i "$img\ref_detail_v.jpg" -f lavfi -i "sine=f=440:d=15" `
  -filter_complex "[0:v]scale=720:1280,setsar=1[a];[1:v]scale=720:1280,setsar=1[b];[2:v]scale=720:1280,setsar=1[c];[3:v]scale=720:1280,setsar=1[d];[4:v]scale=720:1280,setsar=1[e];[5:v]scale=720:1280,setsar=1[f];[a][b][c][d][e][f]concat=n=6:v=1:a=0,fps=30[v]" `
  -map "[v]" -map 6:a -c:v mpeg4 -q:v 3 -c:a aac -shortest "samples\参考 山野手冲.mp4"
# What the mock backend hands back for AI 补镜: 4 s, 9:16.
& $ff -hide_banner -loglevel error -y -loop 1 -t 4 -i "$img\ai_steam_v.jpg" -vf "scale=720:1280,setsar=1,fps=30" -c:v mpeg4 -q:v 3 "samples\ai_fill.mp4"
Get-ChildItem samples | ForEach-Object { Write-Host "sample: $($_.Name) $($_.Length) bytes" }

$samples = @((Resolve-Path 'samples\营地实拍 A.mp4').Path, (Resolve-Path 'samples\冲煮实拍 B.mp4').Path, (Resolve-Path 'samples\品牌图.jpg').Path)
Shot 'real-assets-dark' (@('--theme', 'dark', '--import') + $samples) 30
Shot 'real-home-dark' @('--theme', 'dark', '--screen', 'home') 8
Shot 'real-projects-light' @('--theme', 'light', '--screen', 'projects') 8
Get-ChildItem -Recurse $env:AICUT_HOME -Filter project.json | ForEach-Object {
  $p = Get-Content $_.FullName -Raw | ConvertFrom-Json
  Write-Host "project: $($p.name)"
  foreach ($a in $p.assets) { Write-Host "  asset $($a.name): $($a.status | ConvertTo-Json -Compress) segments=$($a.segments.Count) lib=$($a.lib)" }
}

# 素材库: what the project import put there, then a whole folder (with a subfolder and a duplicate) imported
# into the library only, the detail panel, and a search.
New-Item -ItemType Directory -Force -Path 'samples\拍摄\第二天' | Out-Null
Copy-Item 'samples\冲煮实拍 B.mp4' 'samples\拍摄\冲煮实拍 B 副本.mp4'
Copy-Item "$img\beans_h.jpg" 'samples\拍摄\第二天\磨豆.jpg'
Copy-Item 'samples\配乐.wav' 'samples\拍摄\第二天\配乐.wav'
Set-Content 'samples\拍摄\说明.txt' 'not media'
Get-ChildItem -Recurse 'samples\拍摄' | ForEach-Object { Write-Host "to import: $($_.FullName) $($_.Length)" }
Shot 'library-dark' @('--theme', 'dark', '--screen', 'library') 8
Shot 'library-import-light' @('--theme', 'light', '--lib-import', (Resolve-Path 'samples\拍摄').Path) 20
Shot 'library-detail-dark' @('--theme', 'dark', '--screen', 'library', '--lib-select') 8
Shot 'library-search-dark' @('--theme', 'dark', '--lib-search', '冲煮 3 秒以内') 8
python -c "import sqlite3,json,os,sys; sys.stdout.reconfigure(encoding='utf-8'); c=sqlite3.connect(os.path.join(os.environ['AICUT_HOME'],'素材库','library.db')); [print('library:', json.loads(d)['asset']['name'], json.dumps(json.loads(d)['asset']['status']), len(json.loads(d)['asset'].get('segments',[])), json.loads(d)['source'], json.loads(d)['license']['kind']) for (d,) in c.execute('select data from items')]"

Shot 'real-editor-dark' @('--theme', 'dark', '--open-latest', '--generate') 12
Shot 'real-editor-light' @('--theme', 'light', '--open-latest') 10
Shot 'real-editor-playing-dark' @('--theme', 'dark', '--open-latest', '--play') 6
Get-Content 'screenshots\real-editor-playing-dark.log' | Select-String -Pattern 'preview|audio' | ForEach-Object { Write-Host "  $_" }
# 剪辑 v0.13: multi-select, the 速度与声音 tab, then a look on the first clip (画面 tab + framed preview), played
Shot 'editor-multi-dark' @('--theme', 'dark', '--open-latest', '--ed-select-all') 8
Shot 'editor-speed-light' @('--theme', 'light', '--open-latest', '--ed-tab', '2') 8
Shot 'editor-look-dark' @('--theme', 'dark', '--open-latest', '--ed-look') 10
Shot 'editor-transition-light' @('--theme', 'light', '--open-latest', '--ed-transition') 8
Shot 'editor-text-dark' @('--theme', 'dark', '--open-latest', '--ed-text') 8
Shot 'editor-subtitles-light' @('--theme', 'light', '--open-latest', '--ed-subtitles') 8
Shot 'editor-look-playing-dark' @('--theme', 'dark', '--open-latest', '--play') 8
Shot 'settings-ai-dark' @('--theme', 'dark', '--screen', 'settings-ai') 8
Shot 'settings-general-light' @('--theme', 'light', '--screen', 'settings') 8
Shot 'settings-library-dark' @('--theme', 'dark', '--screen', 'settings-library') 8
Shot 'settings-export-light' @('--theme', 'light', '--screen', 'settings-export') 8
Shot 'settings-keys-light' @('--theme', 'light', '--screen', 'settings-keys') 8
Shot 'settings-about-dark' @('--theme', 'dark', '--screen', 'settings-about') 8
# real export, then report what came out
Shot 'real-export-dark' @('--theme', 'dark', '--open-latest', '--music', (Resolve-Path 'samples\配乐.wav').Path, '--export') 40
Get-ChildItem (Join-Path $env:AICUT_HOME '导出') -ErrorAction SilentlyContinue | ForEach-Object {
  Write-Host "exported: $($_.Name) $($_.Length) bytes"
  if ($_.Extension -eq '.mp4') {
    & (Resolve-Path 'package\ffprobe.exe') -v error -show_entries 'format=duration:stream=codec_name,width,height' -of compact $_.FullName
    & $ff -hide_banner -loglevel error -y -ss 3 -i $_.FullName -frames:v 1 -update 1 -vf 'scale=540:-2' "screenshots\export-frame.png"
  }
}
Get-Content 'screenshots\real-export-dark.log' -ErrorAction SilentlyContinue | Select-String 'encoder' | ForEach-Object { Write-Host "log: $_" }

Get-ChildItem -Recurse $env:AICUT_HOME -Filter project.json | ForEach-Object {
  $p = Get-Content $_.FullName -Raw | ConvertFrom-Json
  Write-Host "timeline: $($p.timeline.clips.Count) clips"
  foreach ($c in $p.timeline.clips) { Write-Host ("  clip {0:N2} -> {1:N2}" -f $c.src_in, $c.src_out) }
}

# 参考片复刻: import screen, local analysis + matching, light theme, then the cut built from it.
# Backend shots run against scripts/mock_backend.py (same contract as docs/后端接口.md).
$mockArgs = 'scripts\mock_backend.py --port 8765 --fill "' + (Resolve-Path 'samples\ai_fill.mp4').Path + '" --preview "' + (Resolve-Path 'samples\参考 山野手冲.mp4').Path + '" --sample "' + (Resolve-Path 'samples\冲煮实拍 B.mp4').Path + '" --cover "' + (Resolve-Path "$img\pour_v.jpg").Path + '"'
$mock = Start-Process -FilePath python -ArgumentList $mockArgs -PassThru -RedirectStandardOutput 'screenshots\mock.out.log' -RedirectStandardError 'screenshots\mock.err.log'
Start-Sleep -Seconds 2
function ShotApi($name, [string[]]$argv, $wait) {
  $env:AICUT_API_BASE = 'http://127.0.0.1:8765'; $env:AICUT_API_TOKEN = 'ci'
  Shot $name $argv $wait
  Remove-Item Env:AICUT_API_BASE; Remove-Item Env:AICUT_API_TOKEN
}
Shot 'real-reference-import-dark' @('--theme', 'dark', '--open-latest', '--ref-page') 8
ShotApi 'real-reference-badlink-dark' @('--theme', 'dark', '--open-latest', '--ref-link', 'https://v.douyin.com/bad-link/') 8
Shot 'real-reference-dark' @('--theme', 'dark', '--open-latest', '--reference', (Resolve-Path 'samples\参考 山野手冲.mp4').Path) 16
Shot 'real-reference-light' @('--theme', 'light', '--open-latest', '--ref-page') 8
Get-ChildItem -Recurse $env:AICUT_HOME -Filter project.json | ForEach-Object {
  $p = Get-Content $_.FullName -Raw | ConvertFrom-Json
  if ($p.reference) {
    Write-Host "reference: $($p.reference.title) $($p.reference.duration)s $($p.reference.width)x$($p.reference.height) shots=$($p.reference.shots.Count)"
    foreach ($s in $p.reference.shots) { Write-Host ("  shot {0:N2}-{1:N2} {2} fill={3}" -f $s.start, $s.end, $s.role, ($s.fill.segment_id)) }
  } else { Write-Host "reference: none" }
}
Shot 'real-ref-cut-dark' @('--theme', 'dark', '--open-latest', '--ref-generate') 10
Get-ChildItem -Recurse $env:AICUT_HOME -Filter project.json | ForEach-Object {
  $p = Get-Content $_.FullName -Raw | ConvertFrom-Json
  Write-Host "timeline after reference: $($p.timeline.clips.Count) clips"
}

# backend: read a link (shots described, preview downloaded), then AI 补镜 for shot 4 (generated, waiting to be adopted)
ShotApi 'real-reference-link-dark' @('--theme', 'dark', '--open-latest', '--ref-link', 'https://v.douyin.com/ci-test/') 14
ShotApi 'real-reference-ai-dark' @('--theme', 'dark', '--open-latest', '--ai-fill', '4') 20
ShotApi 'real-reference-ai-light' @('--theme', 'light', '--open-latest', '--ref-page') 8
Get-Content 'screenshots\mock.out.log' -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "  $_" }
Get-ChildItem -Recurse $env:AICUT_HOME -Filter project.json | ForEach-Object {
  $p = Get-Content $_.FullName -Raw | ConvertFrom-Json
  Write-Host "reference now: $($p.reference.title) ($($p.reference.platform)) described=$($p.reference.described) voice=$($p.reference.voice.Count)"
  foreach ($a in $p.assets) { if ($a.ai) { Write-Host "  AI asset: $($a.name) $($a.status | ConvertTo-Json -Compress) $($a.duration)s" } }
}

# 素材库 online: 抖音 links (two readable, one private, one deleted), keyword search, 任务中心.
$share = '7.43 复制打开抖音，看看【山野慢生活的作品】周末 https://v.douyin.com/iRk3x9Pq/ 3.21 https://v.douyin.com/iRm7Lw2A/ https://v.douyin.com/bad1/ https://www.douyin.com/video/gone7/'
ShotApi 'library-link-dark' @('--theme', 'dark', '--link-import', $share) 8
ShotApi 'library-link-import-light' @('--theme', 'light', '--link-import', $share, '--link-import-now') 14
ShotApi 'library-find-douyin-dark' @('--theme', 'dark', '--find', '露营咖啡') 10
ShotApi 'library-find-stock-light' @('--theme', 'light', '--find', 'coffee', '--find-stock', '--find-pick', '2') 14
ShotApi 'library-tasks-dark' @('--theme', 'dark', '--screen', 'tasks') 8
ShotApi 'library-after-online-dark' @('--theme', 'dark', '--screen', 'library', '--lib-select') 8
Shot 'library-playing-dark' @('--theme', 'dark', '--screen', 'library', '--lib-select', '--lib-play') 5
# AI 分析 (confirmation, then everything through the mock), prompt search, extraction, the project's
# 提取的片段, a first cut led by them, and the 授权检查 that holds the export of 抖音 footage.
ShotApi 'library-analyze-dialog-dark' @('--theme', 'dark', '--screen', 'analyze') 8
ShotApi 'library-analyze-run-light' @('--theme', 'light', '--lib-analyze-all', '--screen', 'tasks') 40
Shot 'library-prompt-search-dark' @('--theme', 'dark', '--lib-search', '杯口冒热气的特写，3 秒以内') 8
Shot 'library-prompt-search-light' @('--theme', 'light', '--lib-search', '远山日出') 8
Shot 'library-extract-dark' @('--theme', 'dark', '--lib-search', '杯口冒热气的特写，3 秒以内', '--lib-extract', '3') 8
Shot 'project-extracts-dark' @('--theme', 'dark', '--open-latest', '--extracts') 8
# 按提示词出初剪: three lines matched against the project's footage, then cut into the timeline.
Shot 'prompt-cut-dark' @('--theme', 'dark', '--open-latest', '--prompt-cut', '远山日出 2 秒|营地桌上的咖啡套装|热水绕圈注入滤杯') 10
Shot 'prompt-cut-go-light' @('--theme', 'light', '--open-latest', '--prompt-cut', '远山日出 2 秒|营地桌上的咖啡套装|热水绕圈注入滤杯', '--prompt-cut-go') 12
Shot 'editor-search-dark' @('--theme', 'dark', '--open-latest', '--ed-search', '咖啡', '--ed-search-all') 10
Shot 'project-cut-extracts-dark' @('--theme', 'dark', '--open-latest', '--generate') 12
Shot 'export-check-dark' @('--theme', 'dark', '--open-latest', '--export') 10
Get-ChildItem -Recurse $env:AICUT_HOME -Filter project.json | ForEach-Object {
  $p = Get-Content $_.FullName -Raw | ConvertFrom-Json
  if ($p.extracts) { Write-Host "extracts in $($p.name): $($p.extracts.Count)"; foreach ($x in $p.extracts) { Write-Host ("  {0} {1:N1}-{2:N1}" -f $x.label, $x.start, $x.end) } }
}
python -c "import sqlite3,json,os,sys; sys.stdout.reconfigure(encoding='utf-8'); c=sqlite3.connect(os.path.join(os.environ['AICUT_HOME'],'素材库','library.db')); [print('task:', json.loads(d)['title'], json.dumps(json.loads(d)['state'], ensure_ascii=False), json.loads(d)['detail']) for (d,) in c.execute('select data from tasks')]; [print('item:', json.loads(d)['asset']['name'], json.loads(d)['source'], json.loads(d)['license']['kind'], json.loads(d)['asset']['path']) for (d,) in c.execute('select data from items')]"
# A 1366×768 laptop (window 1366×728): the upper areas shrink with the window, nothing should be cut off.
Shot 'small-library-dark' @('--theme', 'dark', '--size', '1366x728', '--screen', 'library', '--lib-select') 8
Shot 'small-search-light' @('--theme', 'light', '--size', '1366x728', '--lib-search', '杯口冒热气的特写，3 秒以内') 8
Shot 'small-assets-dark' @('--theme', 'dark', '--size', '1366x728', '--open-latest', '--extracts') 8
Shot 'small-editor-dark' @('--theme', 'dark', '--size', '1366x728', '--open-latest') 8
Stop-Process -Id $mock.Id -Force -ErrorAction SilentlyContinue

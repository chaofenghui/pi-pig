Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class S {
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
}
"@

$EXE = "C:\WoS_AI\pi-agent\dist\PiPig.exe"
$EVO = "$env:APPDATA\pi-agent\evolution.json"

Get-Process PiPig -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Seconds 2

function Snap-Screen() {
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap($b.Width, $b.Height)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($b.X, $b.Y, 0, 0, $bmp.Size)
    $g.Dispose()
    return $bmp
}

function Find-Color($bmp, $r, $g_, $b_, $tol) {
    $w = $bmp.Width; $h = $bmp.Height
    $rect = New-Object System.Drawing.Rectangle(0,0,$w,$h)
    $d = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $bytes = New-Object byte[] ($d.Stride*$d.Height)
    [System.Runtime.InteropServices.Marshal]::Copy($d.Scan0, $bytes, 0, $bytes.Length)
    $bmp.UnlockBits($d)
    $count = 0; $minX=[int]::MaxValue; $maxX=-1; $minY=[int]::MaxValue; $maxY=-1
    for ($y=0; $y -lt $h; $y++) {
        $row = $y*$d.Stride
        for ($x=0; $x -lt $w; $x++) {
            $i = $row + $x*4
            $bb = $bytes[$i]; $gg = $bytes[$i+1]; $rr = $bytes[$i+2]
            if ([Math]::Abs($rr-$r) -le $tol -and [Math]::Abs($gg-$g_) -le $tol -and [Math]::Abs($bb-$b_) -le $tol) {
                $count++
                if ($x -lt $minX) { $minX=$x }; if ($x -gt $maxX) { $maxX=$x }
                if ($y -lt $minY) { $minY=$y }; if ($y -gt $maxY) { $maxY=$y }
            }
        }
    }
    return @{n=$count; x0=$minX; x1=$maxX; y0=$minY; y1=$maxY}
}

# ── Level 1 baseline ──────────────────────────────────────────
@'
{"xp":0,"level":1,"stats":{"chat_messages":0,"voice_turns":0,"quizzes_correct":0,"quizzes_total":0,"vocab_drills":0,"github_learned":0,"days_active":1},"last_active_date":"2026-11-17","hidden_accessories":[]}
'@ | Set-Content -Path $EVO -Encoding UTF8

Start-Process -FilePath $EXE -WorkingDirectory "C:\"
Start-Sleep -Seconds 6
$bmp = Snap-Screen
$gold1 = Find-Color $bmp 255 195 40 26
$bow1  = Find-Color $bmp 255 105 140 26
$spk1  = Find-Color $bmp 255 230 130 26
Write-Output "LEVEL 1: crown-gold=$($gold1.n)  bow-pink=$($bow1.n)  sparkle=$($spk1.n)"
$bmp.Dispose()
Get-Process PiPig | Stop-Process -Force
Start-Sleep -Seconds 2

# ── Level 30: crown + aura + bow ──────────────────────────────
@'
{"xp":99999,"level":30,"stats":{"chat_messages":100,"voice_turns":50,"quizzes_correct":20,"quizzes_total":25,"vocab_drills":9,"github_learned":4,"days_active":30},"last_active_date":"2026-11-17","hidden_accessories":[]}
'@ | Set-Content -Path $EVO -Encoding UTF8

Start-Process -FilePath $EXE -WorkingDirectory "C:\"
Start-Sleep -Seconds 6
$bmp = Snap-Screen
$gold30 = Find-Color $bmp 255 195 40 26
$bow30  = Find-Color $bmp 255 105 140 26
$spk30  = Find-Color $bmp 255 230 130 26
$wiz30  = Find-Color $bmp 120 80 190 26
Write-Output "LEVEL 30: crown-gold=$($gold30.n) bbox=($($gold30.x0),$($gold30.y0))-($($gold30.x1),$($gold30.y1))  bow-pink=$($bow30.n)  sparkle=$($spk30.n)  wizard=$($wiz30.n)"
$bmp.Dispose()

Write-Output ""
if ($gold30.n -gt ($gold1.n + 50)) { Write-Output "PASS: crown appears at level 30 (was $($gold1.n), now $($gold30.n))" } else { Write-Output "FAIL: crown not visible ($($gold1.n) -> $($gold30.n))" }
if ($bow30.n -gt ($bow1.n + 50)) { Write-Output "PASS: bow appears at level 30 (was $($bow1.n), now $($bow30.n))" } else { Write-Output "FAIL: bow not visible ($($bow1.n) -> $($bow30.n))" }
if ($spk30.n -gt ($spk1.n + 20)) { Write-Output "PASS: aura sparkles appear (was $($spk1.n), now $($spk30.n))" } else { Write-Output "FAIL: no aura ($($spk1.n) -> $($spk30.n))" }
if ($wiz30.n -lt 100) { Write-Output "PASS: wizard hat suppressed by crown (headwear exclusive)" } else { Write-Output "FAIL: wizard drawn too ($($wiz30.n))" }

Get-Process PiPig | Stop-Process -Force
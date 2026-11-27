Add-Type -AssemblyName System.Drawing
Add-Type -ReferencedAssemblies @('System.Drawing','System','System.Core') @"
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

public class Acc {
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint f);
  [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);

  public static int W = 1707, H = 1067;
  static byte[] last;

  public static bool Capture(IntPtr hwnd) {
    using (var bmp = new Bitmap(W, H, PixelFormat.Format32bppArgb)) {
      using (var gr = Graphics.FromImage(bmp)) {
        IntPtr hdc = gr.GetHdc();
        try { PrintWindow(hwnd, hdc, 2); } finally { gr.ReleaseHdc(hdc); }
      }
      var r = new Rectangle(0, 0, W, H);
      var d = bmp.LockBits(r, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
      last = new byte[d.Stride * d.Height];
      Marshal.Copy(d.Scan0, last, 0, last.Length);
      bmp.UnlockBits(d);
    }
    return true;
  }

  // Count pixels close to a target RGB, and return their bbox.
  // Colours are the ones accessory.rs paints with.
  public static string Count(int tr, int tg, int tb, int tol) {
    if (last == null) return "ERR";
    int n = 0, minX = int.MaxValue, maxX = -1, minY = int.MaxValue, maxY = -1;
    for (int y = 0; y < H; y++) {
      int row = y * W * 4;
      for (int x = 0; x < W; x++) {
        int i = row + x * 4;
        int B = last[i], G = last[i+1], R = last[i+2];
        if (Math.Abs(R-tr) <= tol && Math.Abs(G-tg) <= tol && Math.Abs(B-tb) <= tol) {
          n++;
          if (x < minX) minX = x; if (x > maxX) maxX = x;
          if (y < minY) minY = y; if (y > maxY) maxY = y;
        }
      }
    }
    if (n == 0) return "0 -1 -1 -1 -1";
    return n + " " + minX + " " + maxX + " " + minY + " " + maxY;
  }

  // Pig body bbox, to confirm accessories sit relative to it
  public static string PigBox() {
    if (last == null) return "ERR";
    int n = 0, minX = int.MaxValue, maxX = -1, minY = int.MaxValue, maxY = -1;
    for (int y = 0; y < H; y++) {
      int row = y * W * 4;
      for (int x = 0; x < W; x++) {
        int i = row + x * 4;
        int B = last[i], G = last[i+1], R = last[i+2];
        bool body = Math.Abs(R-248) < 14 && Math.Abs(G-216) < 16 && Math.Abs(B-208) < 16;
        bool line = Math.Abs(R-62) < 30 && Math.Abs(G-35) < 30 && Math.Abs(B-35) < 30;
        if (body || line) {
          n++;
          if (x < minX) minX = x; if (x > maxX) maxX = x;
          if (y < minY) minY = y; if (y > maxY) maxY = y;
        }
      }
    }
    return n + " " + minX + " " + maxX + " " + minY + " " + maxY;
  }
}
"@

$EXE = "C:\WoS_AI\pi-agent\dist\PiPig.exe"
$EVO = "$env:APPDATA\pi-agent\evolution.json"
$STATE = "$env:APPDATA\pi-agent\app_state.json"

Get-Process PiPig,pi-agent -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Seconds 2

function Launch {
  Start-Process -FilePath $EXE -WorkingDirectory "C:\"
  Start-Sleep -Seconds 7
  $p = Get-Process PiPig -ErrorAction SilentlyContinue | Select-Object -First 1
  if (-not $p) { Write-Output "FATAL: not running"; exit 1 }
  return $p
}

# 鈹€鈹€ Baseline: level 1, no accessories 鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€
if (Test-Path $EVO) { Remove-Item $EVO -Force }
$p = Launch
$hw = $p.MainWindowHandle
[Acc]::Capture($hw) | Out-Null
$pig0 = ([Acc]::PigBox()).Split(' ')
Write-Output "LEVEL 1  pig bbox x=$($pig0[1])..$($pig0[2]) y=$($pig0[3])..$($pig0[4])"
$bow0    = ([Acc]::Count(255,105,140,24)).Split(' ')
$glass0  = ([Acc]::Count(70,60,60,24)).Split(' ')
$gold0   = ([Acc]::Count(255,205,70,24)).Split(' ')
$wiz0    = ([Acc]::Count(120,80,190,24)).Split(' ')
Write-Output "  bow(255,105,140)  = $($bow0[0]) px"
Write-Output "  glass(70,60,60)    = $($glass0[0]) px"
Write-Output "  gold(255,205,70)   = $($gold0[0]) px"
Write-Output "  wizard(120,80,190) = $($wiz0[0]) px"
$base_ok = ([int]$bow0[0] -le 40) -and ([int]$wiz0[0] -le 40)
Write-Output $(if ($base_ok) { "PASS: level 1 wears nothing" } else { "FAIL: accessories drawn at level 1" })
Get-Process PiPig | Stop-Process -Force
Start-Sleep -Seconds 2

# 鈹€鈹€ Level 6: bow + glasses 鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€
@'
{"xp":900,"level":6,"stats":{"chat_messages":10,"voice_turns":2,"quizzes_correct":1,"quizzes_total":2,"vocab_drills":1,"github_learned":0,"days_active":3},"last_active_date":"2026-11-16","hidden_accessories":[]}
'@ | Set-Content -Path $EVO -Encoding UTF8
$p = Launch
$hw = $p.MainWindowHandle
[Acc]::Capture($hw) | Out-Null
$pig6 = ([Acc]::PigBox()).Split(' ')
$bow1 = ([Acc]::Count(255,105,140,24)).Split(' ')
$glass1 = ([Acc]::Count(70,60,60,24)).Split(' ')
Write-Output ""
Write-Output "LEVEL 6  pig bbox x=$($pig6[1])..$($pig6[2]) y=$($pig6[3])..$($pig6[4])"
Write-Output "  bow   = $($bow1[0]) px  bbox x=$($bow1[1])..$($bow1[2]) y=$($bow1[3])..$($bow1[4])"
Write-Output "  glass = $($glass1[0]) px  bbox x=$($glass1[1])..$($glass1[2]) y=$($glass1[3])..$($glass1[4])"
if ([int]$bow1[0] -gt 200) { Write-Output "PASS: bow rendered" } else { Write-Output "FAIL: bow not found" }
if ([int]$glass1[0] -gt 150) { Write-Output "PASS: glasses rendered" } else { Write-Output "FAIL: glasses not found" }

# Are they on the pig's head? Bow/glasses should be in the upper half.
$pigTop = [int]$pig6[3]; $pigBot = [int]$pig6[4]
$midY = ($pigTop + $pigBot) / 2
if ([int]$bow1[3] -lt $midY) { Write-Output "PASS: bow sits on the upper body (y=$($bow1[3]) < midY=$midY)" } else { Write-Output "FAIL: bow too low (y=$($bow1[3]) midY=$midY)" }
if ([int]$glass1[3] -lt $midY) { Write-Output "PASS: glasses sit on the upper body" } else { Write-Output "FAIL: glasses too low" }
Get-Process PiPig | Stop-Process -Force
Start-Sleep -Seconds 2

# 鈹€鈹€ Level 30: crown (headwear) + aura 鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€鈹€
@'
{"xp":99999,"level":30,"stats":{"chat_messages":100,"voice_turns":50,"quizzes_correct":20,"quizzes_total":25,"vocab_drills":9,"github_learned":4,"days_active":30},"last_active_date":"2026-11-16","hidden_accessories":[]}
'@ | Set-Content -Path $EVO -Encoding UTF8
$p = Launch
$hw = $p.MainWindowHandle
[Acc]::Capture($hw) | Out-Null
$pig30 = ([Acc]::PigBox()).Split(' ')
$crown = ([Acc]::Count(255,195,40,24)).Split(' ')
$wizard = ([Acc]::Count(120,80,190,24)).Split(' ')
$grad = ([Acc]::Count(45,45,55,30)).Split(' ')
$sparkle = ([Acc]::Count(255,230,130,26)).Split(' ')
Write-Output ""
Write-Output "LEVEL 30 pig bbox x=$($pig30[1])..$($pig30[2]) y=$($pig30[3])..$($pig30[4])"
Write-Output "  crown(255,195,40)   = $($crown[0]) px  bbox y=$($crown[3])..$($crown[4])"
Write-Output "  wizard(120,80,190)  = $($wizard[0]) px"
Write-Output "  grad_cap(45,45,55)  = $($grad[0]) px"
Write-Output "  sparkle(255,230,130)= $($sparkle[0]) px"
if ([int]$crown[0] -gt 150) { Write-Output "PASS: crown rendered" } else { Write-Output "FAIL: crown not found" }
if ([int]$wizard[0] -le 60) { Write-Output "PASS: wizard hat correctly suppressed (headwear slot exclusive)" } else { Write-Output "FAIL: wizard hat drawn alongside crown (slot not exclusive)" }
if ([int]$sparkle[0] -gt 20) { Write-Output "PASS: aura sparkles rendered" } else { Write-Output "FAIL: no aura sparkles" }

# Aura must twinkle: two frames 400ms apart should differ
[Acc]::Capture($hw) | Out-Null
$a1 = ([Acc]::Count(255,230,130,26)).Split(' ')
Start-Sleep -Milliseconds 400
[Acc]::Capture($hw) | Out-Null
$a2 = ([Acc]::Count(255,230,130,26)).Split(' ')
Write-Output "  sparkle frame1=$($a1[0]) frame2=$($a2[0])"
if ($a1[0] -ne $a2[0]) { Write-Output "PASS: aura is animating (pixel count changes)" } else { Write-Output "WARN: sparkle count identical in both frames" }
Add-Type -AssemblyName System.Drawing
Add-Type -ReferencedAssemblies @('System.Drawing','System','System.Core') @"
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

public class Probe {
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint f);
  [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);

  public static int W = 1707, H = 1067;
  static byte[] last;

  // Capture the layered window into a byte[] (BGRA) and cache it.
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

  // Sprite body light pink ~(248,216,208); outline dark brown ~(62,35,35).
  // Returns "bodyPixels outlinePixels minX maxX minY maxY".
  public static string PigBox() {
    if (last == null) return "ERR";
    int body = 0, outline = 0;
    int minX = int.MaxValue, maxX = -1, minY = int.MaxValue, maxY = -1;
    for (int y = 0; y < H; y++) {
      int row = y * W * 4;
      for (int x = 0; x < W; x++) {
        int i = row + x * 4;
        int B = last[i], G = last[i + 1], R = last[i + 2];
        bool isBody = Math.Abs(R - 248) < 14 && Math.Abs(G - 216) < 16 && Math.Abs(B - 208) < 16;
        bool isLine = Math.Abs(R - 62) < 30 && Math.Abs(G - 35) < 30 && Math.Abs(B - 35) < 30;
        if (isBody || isLine) {
          if (isBody) body++; else outline++;
          if (x < minX) minX = x;
          if (x > maxX) maxX = x;
          if (y < minY) minY = y;
          if (y > maxY) maxY = y;
        }
      }
    }
    return body + " " + outline + " " + minX + " " + maxX + " " + minY + " " + maxY;
  }

  // Count near-white pixels (chat bubble background) in a rect.
  public static int WhiteIn(int x0, int y0, int x1, int y1) {
    if (last == null) return -1;
    if (x0 < 0) x0 = 0;
    if (y0 < 0) y0 = 0;
    if (x1 > W - 1) x1 = W - 1;
    if (y1 > H - 1) y1 = H - 1;
    int c = 0;
    for (int y = y0; y <= y1; y++) {
      int row = y * W * 4;
      for (int x = x0; x <= x1; x++) {
        int i = row + x * 4;
        if (last[i] > 245 && last[i + 1] > 245 && last[i + 2] > 245) c++;
      }
    }
    return c;
  }

  // Whole-frame white count plus the bbox of the white region, so we can see
  // WHERE the bubble landed (it flips below the pig when it would clip the top).
  // Returns "count minX maxX minY maxY".
  public static string WhiteAll() {
    if (last == null) return "ERR";
    int c = 0;
    int minX = int.MaxValue, maxX = -1, minY = int.MaxValue, maxY = -1;
    for (int y = 0; y < H; y++) {
      int row = y * W * 4;
      for (int x = 0; x < W; x++) {
        int i = row + x * 4;
        if (last[i] > 245 && last[i + 1] > 245 && last[i + 2] > 245) {
          c++;
          if (x < minX) minX = x;
          if (x > maxX) maxX = x;
          if (y < minY) minY = y;
          if (y > maxY) maxY = y;
        }
      }
    }
    if (c == 0) return "0 -1 -1 -1 -1";
    return c + " " + minX + " " + maxX + " " + minY + " " + maxY;
  }

  // Pixels differing between the cached frame and a freshly captured one,
  // within the pig's bounding box (proves animation).
  public static int ChangedInPigRegion() {
    if (last == null) return -1;
    var parts = PigBox().Split(' ');
    int minX = int.Parse(parts[2]), maxX = int.Parse(parts[3]);
    int minY = int.Parse(parts[4]), maxY = int.Parse(parts[5]);
    var prev = last;
    Capture(curHwnd);
    int diff = 0;
    for (int y = Math.Max(0, minY - 10); y <= Math.Min(H - 1, maxY + 10); y++) {
      int row = y * W * 4;
      for (int x = Math.Max(0, minX - 10); x <= Math.Min(W - 1, maxX + 10); x++) {
        int i = row + x * 4;
        if (prev[i] != last[i] || prev[i + 1] != last[i + 1] || prev[i + 2] != last[i + 2]) diff++;
      }
    }
    return diff;
  }

  public static IntPtr curHwnd;
}
"@

$EXE = "C:\WoS_AI\pi-agent\dist\PiPig.exe"
$CFG = "$env:APPDATA\pi-agent\config.json"
$ID_VOCAB = 2008
$ID_LANG = 2013
$ID_QUIZ = 2007
$WM_COMMAND = 0x0111

$pass = 0; $fail = 0
function Check($name, $cond, $detail) {
  if ($cond) { $script:pass++; Write-Output "PASS  $name  $detail" }
  else { $script:fail++; Write-Output "FAIL  $name  $detail" }
}

Get-Process PiPig -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Seconds 2
if (Test-Path $CFG) { Remove-Item $CFG -Force }

Start-Process -FilePath $EXE -WorkingDirectory "C:\"
Start-Sleep -Seconds 6
$proc = Get-Process PiPig -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $proc) { Write-Output "FATAL: process not running"; exit 1 }
$hw = $proc.MainWindowHandle
[Probe]::curHwnd = $hw
Check "process alive" ([Probe]::IsWindow($hw)) "pid=$($proc.Id) hwnd=$hw"

Write-Output "`n--- TEST 1: sprite renders ---"
[void][Probe]::Capture($hw)
$box = [Probe]::PigBox()
$bp = $box.Split(' ')
Check "sprite body pixels" ([int]$bp[0] -gt 2000) "body=$($bp[0]) outline=$($bp[1])"
Check "sprite bbox sane" (([int]$bp[3] - [int]$bp[2]) -gt 40) "x=$($bp[2])..$($bp[3]) y=$($bp[4])..$($bp[5])"

Write-Output "`n--- TEST 2: animation active ---"
Start-Sleep -Seconds 2
$diff = [Probe]::ChangedInPigRegion()
Check "pixels change over 2s" ($diff -gt 200) "changed=$diff"

Write-Output "`n--- TEST 3: language toggle persists config ---"
Check "no config before first save" (-not (Test-Path $CFG)) ""
[void][Probe]::PostMessageW($hw, $WM_COMMAND, [IntPtr]$ID_LANG, [IntPtr]::Zero)
Start-Sleep -Seconds 2
if (Test-Path $CFG) {
  $j = Get-Content $CFG -Raw | ConvertFrom-Json
  Check "language -> English" ($j.language -eq "English") "language=$($j.language)"
  Check "voice defaults persisted" ($j.tts_voice -eq "longanyang" -and $j.tts_model -eq "cosyvoice-v3-flash") "tts=$($j.tts_voice)/$($j.tts_model)"
  Check "asr default persisted" ($j.asr_model -eq "qwen-audio-3.0-asr-flash") "asr=$($j.asr_model)"
  [void][Probe]::PostMessageW($hw, $WM_COMMAND, [IntPtr]$ID_LANG, [IntPtr]::Zero)
  Start-Sleep -Seconds 2
  $j2 = Get-Content $CFG -Raw | ConvertFrom-Json
  Check "language -> Chinese" ($j2.language -eq "Chinese") "language=$($j2.language)"
} else { Check "config written" $false "config.json missing" }

Write-Output "`n--- TEST 4: /vocab shows a bubble (offline, no API key) ---"
[void][Probe]::Capture($hw)
$wa0 = ([Probe]::WhiteAll()).Split(' ')
Write-Output "  white BEFORE: count=$($wa0[0])"
[void][Probe]::PostMessageW($hw, $WM_COMMAND, [IntPtr]$ID_VOCAB, [IntPtr]::Zero)
Start-Sleep -Seconds 3
[void][Probe]::Capture($hw)
$wa1 = ([Probe]::WhiteAll()).Split(' ')
$pb = ([Probe]::PigBox()).Split(' ')
Write-Output "  white AFTER:  count=$($wa1[0]) bbox x=$($wa1[1])..$($wa1[2]) y=$($wa1[3])..$($wa1[4])"
Write-Output "  pig bbox:     x=$($pb[2])..$($pb[3]) y=$($pb[4])..$($pb[5])"
Check "bubble appeared" ([int]$wa1[0] -gt ([int]$wa0[0] + 2000)) "delta=$([int]$wa1[0] - [int]$wa0[0])"

Write-Output "`n--- TEST 5: /quiz shows a bubble ---"
[void][Probe]::PostMessageW($hw, $WM_COMMAND, [IntPtr]$ID_QUIZ, [IntPtr]::Zero)
Start-Sleep -Seconds 3
[void][Probe]::Capture($hw)
$wa2 = ([Probe]::WhiteAll()).Split(' ')
Write-Output "  white: count=$($wa2[0]) bbox x=$($wa2[1])..$($wa2[2]) y=$($wa2[3])..$($wa2[4])"
Check "bubble still shown" ([int]$wa2[0] -gt 2000) "white=$($wa2[0])"

Write-Output "`n--- TEST 6: stability after all commands ---"
$p6 = Get-Process PiPig -ErrorAction SilentlyContinue
Check "still running" ($null -ne $p6) "mem=$([math]::Round($p6.WorkingSet64/1MB,1))MB threads=$($p6.Threads.Count)"

Write-Output "`n=============================="
Write-Output "PASSED: $pass   FAILED: $fail"
Write-Output "=============================="


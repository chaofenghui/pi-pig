Add-Type @"
using System;
using System.Runtime.InteropServices;
public class V {
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
}
"@

$EXE = "C:\WoS_AI\pi-agent\dist\PiPig.exe"
$CFG = "$env:APPDATA\pi-agent\config.json"
$EVO = "$env:APPDATA\pi-agent\evolution.json"
$WM_COMMAND = 0x0111
$ID_HANDS_FREE = 2015

Get-Process PiPig -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Seconds 2

# Write config WITHOUT a BOM so the key is definitely picked up
$cfgObj = @{
  provider = "DashScope"
  deepseek_api_key = ""
  dashscope_api_key = "sk-fake-key-for-testing"
  custom_base_url = ""
  custom_model = ""
  always_on_top = $true
  pig_size = 150
  language = "Chinese"
  memory_enabled = $true
  auto_read = $false
  tts_voice = "longanyang"
  tts_model = "cosyvoice-v3-flash"
  asr_model = "qwen-audio-3.0-asr-flash"
  voice_backend = "Local"
  local_voice_url = "http://127.0.0.1:8080"
} | ConvertTo-Json
[System.IO.File]::WriteAllText($CFG, $cfgObj, (New-Object System.Text.UTF8Encoding $false))

Start-Process -FilePath $EXE -WorkingDirectory "C:\"
Start-Sleep -Seconds 6
$p = Get-Process PiPig -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $p) { Write-Output "FAIL: app did not start"; exit 1 }
$hw = $p.MainWindowHandle
Write-Output "started pid=$($p.Id) hwnd=$hw mem=$([math]::Round($p.WorkingSet64/1MB,1))MB"

$threads0 = $p.Threads.Count
$gdi0 = $null

# Toggle hands-free ON
[void][V]::PostMessageW($hw, $WM_COMMAND, [IntPtr]$ID_HANDS_FREE, [IntPtr]::Zero)
Start-Sleep -Seconds 3
$p1 = Get-Process PiPig -ErrorAction SilentlyContinue
if (-not $p1) { Write-Output "FAIL: crashed when enabling hands-free"; exit 1 }
Write-Output "after ON : alive, threads=$($p1.Threads.Count) mem=$([math]::Round($p1.WorkingSet64/1MB,1))MB"

# Let the VAD poll for a few seconds (it reads the mic; no speech should be detected)
Start-Sleep -Seconds 5
$p2 = Get-Process PiPig -ErrorAction SilentlyContinue
if (-not $p2) { Write-Output "FAIL: crashed while listening"; exit 1 }
Write-Output "listening: alive, threads=$($p2.Threads.Count) mem=$([math]::Round($p2.WorkingSet64/1MB,1))MB"

# Toggle OFF
[void][V]::PostMessageW($hw, $WM_COMMAND, [IntPtr]$ID_HANDS_FREE, [IntPtr]::Zero)
Start-Sleep -Seconds 3
$p3 = Get-Process PiPig -ErrorAction SilentlyContinue
if (-not $p3) { Write-Output "FAIL: crashed when disabling"; exit 1 }
Write-Output "after OFF: alive, threads=$($p3.Threads.Count) mem=$([math]::Round($p3.WorkingSet64/1MB,1))MB"

Write-Output ""
if ($p3.WorkingSet64 -lt 250MB) { Write-Output "PASS: memory stable (no runaway)" } else { Write-Output "WARN: memory high" }
if ($p1.Threads.Count -le ($threads0 + 6)) { Write-Output "PASS: thread count sane (one worker, not a leak)" } else { Write-Output "WARN: threads grew $threads0 -> $($p1.Threads.Count)" }

Get-Process PiPig | Stop-Process -Force
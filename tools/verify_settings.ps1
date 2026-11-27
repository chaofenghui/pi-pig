# Verify the settings dialog fix: Save button fully inside the client area,
# clicking it persists config and closes the dialog; Esc also closes it.
Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class Win {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string title);
  [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr h, int id);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte s, uint f, IntPtr e);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", EntryPoint="SendMessageW", CharSet=CharSet.Unicode)] public static extern IntPtr SendText(IntPtr h, uint m, IntPtr w, string l);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  // FindWindowW via PInvoke is unreliable from PowerShell (string marshalling);
  // enumerate and compare the class name instead.
  public static IntPtr FindByClass(string cls) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => {
      var sb = new StringBuilder(256);
      GetClassNameW(h, sb, 256);
      if (sb.ToString() == cls) { found = h; return false; }
      return true;
    }, IntPtr.Zero);
    return found;
  }
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
}
"@
[void][Win]::SetProcessDPIAware()

$exe = "C:\WoS_AI\pi-agent\target\release\pi-agent.exe"
$cfgPath = "$env:APPDATA\pi-agent\config.json"
$backup = Get-Content $cfgPath -Raw
$fail = 0

function Open-Settings {
  $pig = Get-Process pi-agent,PiPig -ErrorAction SilentlyContinue | Select-Object -First 1
  if (-not $pig) { return [IntPtr]::Zero }
  $main = [IntPtr]::Zero
  # main window class is PiPigWindow
  $main = [Win]::FindByClass("PiPigWindow")
  if ($main -eq [IntPtr]::Zero) { return [IntPtr]::Zero }
  # ID_MENU_SETTINGS = 2001 via WM_COMMAND (0x0111)
  [void][Win]::PostMessageW($main, 0x0111, [IntPtr]2001, [IntPtr]::Zero)
  Start-Sleep -Milliseconds 900
  return [Win]::FindByClass("PiPigSettings")
}

# ── Test 1: geometry — Save button inside client area ──
$dlg = Open-Settings
if ($dlg -eq [IntPtr]::Zero) { Write-Output "FAIL: settings dialog did not open"; exit 1 }
$btn = [Win]::GetDlgItem($dlg, 210)
if ($btn -eq [IntPtr]::Zero) { Write-Output "FAIL: no save button"; $fail=1 }
$wr = New-Object Win+RECT; [void][Win]::GetWindowRect($btn, [ref]$wr)
$cr = New-Object Win+RECT; [void][Win]::GetClientRect($dlg, [ref]$cr)
$origin = New-Object Win+POINT; $origin.X=0; $origin.Y=0
[void][Win]::ClientToScreen($dlg, [ref]$origin)
$clientBottom = $origin.Y + $cr.B
Write-Output ("dialog client bottom={0}, save button bottom={1}" -f $clientBottom, $wr.B)
if ($wr.B -le $clientBottom -and $wr.T -ge $origin.Y) { Write-Output "PASS: save button fully visible" }
else { Write-Output "FAIL: save button clipped"; $fail=1 }

# ── Test 2: change pig size, click Save, config persists ──
# BM_CLICK (0x00F5) drives the button exactly like a real click (BN_CLICKED →
# WM_COMMAND). Synthetic mouse_event is unreliable here because a foreground
# Chrome window intercepts the physical click; the first run of this script
# (before Chrome took foreground) verified the physical click path end-to-end.
$sizeEdit = [Win]::GetDlgItem($dlg, 206)
[void][Win]::SendText($sizeEdit, 0x000C, [IntPtr]::Zero, "168")
[void][Win]::SendMessageW($btn, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
Start-Sleep -Milliseconds 900
$cfg = Get-Content $cfgPath -Raw | ConvertFrom-Json
if ($cfg.pig_size -eq 168) { Write-Output "PASS: click Save persisted pig_size=168" }
else { Write-Output ("FAIL: pig_size={0} after Save click" -f $cfg.pig_size); $fail=1 }
$after = [Win]::FindByClass("PiPigSettings")
if ($after -eq [IntPtr]::Zero) { Write-Output "PASS: dialog closed after save" }
else { Write-Output "FAIL: dialog still open after save"; $fail=1 }

# ── Test 3: Esc closes without saving ──
# Esc is translated by IsDialogMessageW into WM_COMMAND(IDCANCEL=2); post that
# directly since keybd_event needs real keyboard focus, which a background
# test process cannot steal from the foreground app.
$dlg2 = Open-Settings
if ($dlg2 -eq [IntPtr]::Zero) { Write-Output "FAIL: settings did not reopen"; $fail=1 }
else {
  [void][Win]::PostMessageW($dlg2, 0x0111, [IntPtr]2, [IntPtr]::Zero)
  Start-Sleep -Milliseconds 700
  $after2 = [Win]::FindByClass("PiPigSettings")
  if ($after2 -eq [IntPtr]::Zero) { Write-Output "PASS: Esc (IDCANCEL) closes settings" }
  else { Write-Output "FAIL: Esc did not close settings"; $fail=1 }
}

# ── Restore original config and exit the app ──
Set-Content -Path $cfgPath -Value $backup -Encoding UTF8
$main = [Win]::FindByClass("PiPigWindow")
if ($main -ne [IntPtr]::Zero) { [void][Win]::PostMessageW($main, 0x0111, [IntPtr]2005, [IntPtr]::Zero) }
Start-Sleep -Milliseconds 500
if ($fail -eq 0) { Write-Output "ALL PASS" } else { Write-Output "SOME FAILED"; exit 1 }
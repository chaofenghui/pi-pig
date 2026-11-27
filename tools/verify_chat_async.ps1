# Verify the chat dialog stays responsive while a (keyless, failing) LLM turn
# runs on the worker: send /help (instant command) then a plain message (worker
# path), and confirm the transcript receives the reply and input re-enables.
Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class W2 {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr h, int id);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr SendMessageW(IntPtr h, uint m, IntPtr w, string l);
  [DllImport("user32.dll", EntryPoint="SendMessageW")] public static extern IntPtr SendPtr(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern int GetWindowTextLengthW(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  public static IntPtr FindByClass(string cls) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => {
      var sb = new StringBuilder(256); GetClassNameW(h, sb, 256);
      if (sb.ToString() == cls) { found = h; return false; }
      return true;
    }, IntPtr.Zero);
    return found;
  }
  // GetWindowTextLengthW returns 0 cross-process on this build; read the text
  // via WM_GETTEXT into our own buffer instead.
  public static string Text(IntPtr h) {
    IntPtr buf = Marshal.AllocHGlobal(65536);
    SendPtr(h, 0x000D, (IntPtr)32768, buf);
    string s = Marshal.PtrToStringUni(buf);
    Marshal.FreeHGlobal(buf);
    return s ?? "";
  }
}
"@
$fail = 0
$main = [W2]::FindByClass("PiPigWindow")
if ($main -eq [IntPtr]::Zero) { Write-Output "FAIL: pig not running"; exit 1 }

# Open chat: ID_MENU_CHAT = 2006
[void][W2]::PostMessageW($main, 0x0111, [IntPtr]2006, [IntPtr]::Zero)
Start-Sleep -Milliseconds 900
$dlg = [W2]::FindByClass("PiPigInput")
if ($dlg -eq [IntPtr]::Zero) { Write-Output "FAIL: chat dialog did not open"; exit 1 }
Write-Output "PASS: chat dialog opened"

$edit = [W2]::GetDlgItem($dlg, 101)
$hist = [W2]::GetDlgItem($dlg, 103)

# 1. Instant command through the worker path: /help
[void][W2]::SendMessageW($edit, 0x000C, [IntPtr]::Zero, "/help")
[void][W2]::PostMessageW($dlg, 0x0111, [IntPtr]102, [IntPtr]::Zero)   # ID_SEND
Start-Sleep -Milliseconds 1200
$t = [W2]::Text($hist)
if ($t -match "Pi Pig") { Write-Output "PASS: /help reply arrived via worker" }
else { Write-Output ("FAIL: no /help reply in transcript: [" + $t + "]"); $fail=1 }
if ([W2]::IsWindowEnabled($edit)) { Write-Output "PASS: input re-enabled after reply" }
else { Write-Output "FAIL: input still disabled"; $fail=1 }

# 2. Plain message with no API key -> friendly guidance, UI must stay alive.
[void][W2]::SendMessageW($edit, 0x000C, [IntPtr]::Zero, "你好")
[void][W2]::PostMessageW($dlg, 0x0111, [IntPtr]102, [IntPtr]::Zero)
# While the turn is in flight the main window must still answer a synchronous
# broadcast (SendMessageTimeout with 300ms): a blocked UI thread would time out.
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class W3 {
  [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeoutW(IntPtr h, uint m, IntPtr w, IntPtr l, uint flags, uint ms, out IntPtr res);
}
"@
$res = [IntPtr]::Zero
$alive = [W3]::SendMessageTimeoutW($main, 0x0000, [IntPtr]::Zero, [IntPtr]::Zero, 2, 300, [ref]$res)
if ($alive -ne [IntPtr]::Zero) { Write-Output "PASS: main UI thread responsive during turn" }
else { Write-Output "FAIL: main UI thread blocked"; $fail=1 }
Start-Sleep -Milliseconds 1500
$t2 = [W2]::Text($hist)
if ($t2 -match "API Key") { Write-Output "PASS: friendly no-key guidance shown" }
else { Write-Output "FAIL: expected no-key guidance, transcript tail: " + $t2.Substring([Math]::Max(0,$t2.Length-120)); $fail=1 }

# Close chat (WM_CLOSE), then exit app (ID_MENU_EXIT=2005)
[void][W2]::PostMessageW($dlg, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
Start-Sleep -Milliseconds 400
[void][W2]::PostMessageW($main, 0x0111, [IntPtr]2005, [IntPtr]::Zero)
Start-Sleep -Milliseconds 400
if ($fail -eq 0) { Write-Output "ALL PASS" } else { Write-Output "SOME FAILED"; exit 1 }
# Enumerate ALL top-level windows belonging to a process, to detect the popup menu.
Add-Type @"
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public class Enum2 {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumThreadWindows(uint tid, EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);

  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  public const uint RDOWN = 0x0008, RUP = 0x0010;

  public static List<string> ForPid(uint target) {
    var list = new List<string>();
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (pid == target) {
        var cls = new StringBuilder(256); GetClassNameW(h, cls, 256);
        var txt = new StringBuilder(256); GetWindowTextW(h, txt, 256);
        list.Add(cls.ToString() + "|" + txt.ToString() + "|" + IsWindowVisible(h));
      }
      return true;
    }, IntPtr.Zero);
    return list;
  }
}
"@
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
[void][Enum2]::SetProcessDPIAware()

$pig = Get-Process PiPig -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $pig) { Write-Output "FAIL: pig not running"; exit 1 }
$pigPid = [uint32]$pig.Id

# Locate pig by colour (DPI aware, physical pixels)
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap($b.Width, $b.Height)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen(0, 0, 0, 0, $bmp.Size); $g.Dispose()
$rect = New-Object System.Drawing.Rectangle(0,0,$bmp.Width,$bmp.Height)
$d = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
$bytes = New-Object byte[] ($d.Stride*$d.Height)
[System.Runtime.InteropServices.Marshal]::Copy($d.Scan0, $bytes, 0, $bytes.Length)
$stride = $d.Stride; $W = $bmp.Width; $H = $bmp.Height
$bmp.UnlockBits($d); $bmp.Dispose()

$band = [int]($H*0.55)
$bx=0;$by=0;$bn=0
for ($y=$band; $y -lt $H; $y++) {
  $row=$y*$stride
  for ($x=0; $x -lt $W; $x++) {
    $i=$row+$x*4
    $bb=$bytes[$i]; $gg=$bytes[$i+1]; $rr=$bytes[$i+2]
    if ([Math]::Abs($rr-252) -le 8 -and [Math]::Abs($gg-217) -le 10 -and [Math]::Abs($bb-211) -le 10) { $bx+=$x; $by+=$y; $bn++ }
  }
}
if ($bn -lt 2000) { Write-Output "FAIL: pig not found (n=$bn)"; exit 1 }
$cx=[int]($bx/$bn); $cy=[int]($by/$bn)
Write-Output "pig centre=($cx,$cy) n=$bn"

# Hover to freeze it, then re-locate
[void][Enum2]::SetCursorPos($cx,$cy)
Start-Sleep -Milliseconds 800
Write-Output ("windows before click: " + (([Enum2]::ForPid($pigPid)) -join ' ; '))

# Right-click and KEEP it simple: down+up, menu should stay open
[void][Enum2]::SetCursorPos($cx,$cy)
Start-Sleep -Milliseconds 150
[Enum2]::mouse_event([Enum2]::RDOWN,0,0,0,[IntPtr]::Zero)
Start-Sleep -Milliseconds 100
[Enum2]::mouse_event([Enum2]::RUP,0,0,0,[IntPtr]::Zero)
Start-Sleep -Milliseconds 900

$after = [Enum2]::ForPid($pigPid)
Write-Output ("windows after click : " + ($after -join ' ; '))
$menu = $after | Where-Object { # Enumerate ALL top-level windows belonging to a process, to detect the popup menu.
Add-Type @"
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public class Enum2 {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumThreadWindows(uint tid, EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);

  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  public const uint RDOWN = 0x0008, RUP = 0x0010;

  public static List<string> ForPid(uint target) {
    var list = new List<string>();
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (pid == target) {
        var cls = new StringBuilder(256); GetClassNameW(h, cls, 256);
        var txt = new StringBuilder(256); GetWindowTextW(h, txt, 256);
        list.Add(cls.ToString() + "|" + txt.ToString() + "|" + IsWindowVisible(h));
      }
      return true;
    }, IntPtr.Zero);
    return list;
  }
}
"@
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
[void][Enum2]::SetProcessDPIAware()

$pig = Get-Process PiPig -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $pig) { Write-Output "FAIL: pig not running"; exit 1 }
$pigPid = [uint32]$pig.Id

# Locate pig by colour (DPI aware, physical pixels)
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap($b.Width, $b.Height)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen(0, 0, 0, 0, $bmp.Size); $g.Dispose()
$rect = New-Object System.Drawing.Rectangle(0,0,$bmp.Width,$bmp.Height)
$d = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
$bytes = New-Object byte[] ($d.Stride*$d.Height)
[System.Runtime.InteropServices.Marshal]::Copy($d.Scan0, $bytes, 0, $bytes.Length)
$stride = $d.Stride; $W = $bmp.Width; $H = $bmp.Height
$bmp.UnlockBits($d); $bmp.Dispose()

$band = [int]($H*0.55)
$bx=0;$by=0;$bn=0
for ($y=$band; $y -lt $H; $y++) {
  $row=$y*$stride
  for ($x=0; $x -lt $W; $x++) {
    $i=$row+$x*4
    $bb=$bytes[$i]; $gg=$bytes[$i+1]; $rr=$bytes[$i+2]
    if ([Math]::Abs($rr-252) -le 8 -and [Math]::Abs($gg-217) -le 10 -and [Math]::Abs($bb-211) -le 10) { $bx+=$x; $by+=$y; $bn++ }
  }
}
if ($bn -lt 2000) { Write-Output "FAIL: pig not found (n=$bn)"; exit 1 }
$cx=[int]($bx/$bn); $cy=[int]($by/$bn)
Write-Output "pig centre=($cx,$cy) n=$bn"

# Hover to freeze it, then re-locate
[void][Enum2]::SetCursorPos($cx,$cy)
Start-Sleep -Milliseconds 800
Write-Output ("windows before click: " + (([Enum2]::ForPid($pigPid)) -join ' ; '))

# Right-click and KEEP it simple: down+up, menu should stay open
[void][Enum2]::SetCursorPos($cx,$cy)
Start-Sleep -Milliseconds 150
[Enum2]::mouse_event([Enum2]::RDOWN,0,0,0,[IntPtr]::Zero)
Start-Sleep -Milliseconds 100
[Enum2]::mouse_event([Enum2]::RUP,0,0,0,[IntPtr]::Zero)
Start-Sleep -Milliseconds 900

$after = [Enum2]::ForPid($pigPid)
Write-Output ("windows after click : " + ($after -join ' ; '))
$menu = $after | Where-Object { $_ -like "#32768*" }
if ($menu) { Write-Output "PASS: MENU WINDOW EXISTS -> $menu" }
else { Write-Output "FAIL: no #32768 menu window for this process" }

# Capture while the menu is (hopefully) open
$bmp2 = New-Object System.Drawing.Bitmap($W, $H)
$g2 = [System.Drawing.Graphics]::FromImage($bmp2)
$g2.CopyFromScreen(0,0,0,0, $bmp2.Size); $g2.Dispose()
$bmp2.Save("$env:TEMP\pipig_menu_open.png", [System.Drawing.Imaging.ImageFormat]::Png)
$bmp2.Dispose()
Write-Output "screenshot: $env:TEMP\pipig_menu_open.png"

# Dismiss by pressing ESC, then verify the menu closed
Add-Type @"
using System; using System.Runtime.InteropServices;
public class KK2 { [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte s, uint f, IntPtr e); }
"@
[KK2]::keybd_event(0x1B,0,0,[IntPtr]::Zero)
Start-Sleep -Milliseconds 500
$after2 = [Enum2]::ForPid($pigPid)
$menu2 = $after2 | Where-Object { $_ -like "#32768*" }
if ($menu2) { Write-Output "WARN: menu still open after ESC" } else { Write-Output "PASS: menu dismissed with ESC" } -like "#*" }
if ($menu) { Write-Output "PASS: MENU WINDOW EXISTS -> $menu" }
else { Write-Output "FAIL: no #32768 menu window for this process" }

# Capture while the menu is (hopefully) open
$bmp2 = New-Object System.Drawing.Bitmap($W, $H)
$g2 = [System.Drawing.Graphics]::FromImage($bmp2)
$g2.CopyFromScreen(0,0,0,0, $bmp2.Size); $g2.Dispose()
$bmp2.Save("$env:TEMP\pipig_menu_open.png", [System.Drawing.Imaging.ImageFormat]::Png)
$bmp2.Dispose()
Write-Output "screenshot: $env:TEMP\pipig_menu_open.png"

# Dismiss by pressing ESC, then verify the menu closed
Add-Type @"
using System; using System.Runtime.InteropServices;
public class KK2 { [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte s, uint f, IntPtr e); }
"@
[KK2]::keybd_event(0x1B,0,0,[IntPtr]::Zero)
Start-Sleep -Milliseconds 500
$after2 = [Enum2]::ForPid($pigPid)
$menu2 = $after2 | Where-Object { # Enumerate ALL top-level windows belonging to a process, to detect the popup menu.
Add-Type @"
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public class Enum2 {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumThreadWindows(uint tid, EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);

  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  public const uint RDOWN = 0x0008, RUP = 0x0010;

  public static List<string> ForPid(uint target) {
    var list = new List<string>();
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (pid == target) {
        var cls = new StringBuilder(256); GetClassNameW(h, cls, 256);
        var txt = new StringBuilder(256); GetWindowTextW(h, txt, 256);
        list.Add(cls.ToString() + "|" + txt.ToString() + "|" + IsWindowVisible(h));
      }
      return true;
    }, IntPtr.Zero);
    return list;
  }
}
"@
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
[void][Enum2]::SetProcessDPIAware()

$pig = Get-Process PiPig -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $pig) { Write-Output "FAIL: pig not running"; exit 1 }
$pigPid = [uint32]$pig.Id

# Locate pig by colour (DPI aware, physical pixels)
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap($b.Width, $b.Height)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen(0, 0, 0, 0, $bmp.Size); $g.Dispose()
$rect = New-Object System.Drawing.Rectangle(0,0,$bmp.Width,$bmp.Height)
$d = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
$bytes = New-Object byte[] ($d.Stride*$d.Height)
[System.Runtime.InteropServices.Marshal]::Copy($d.Scan0, $bytes, 0, $bytes.Length)
$stride = $d.Stride; $W = $bmp.Width; $H = $bmp.Height
$bmp.UnlockBits($d); $bmp.Dispose()

$band = [int]($H*0.55)
$bx=0;$by=0;$bn=0
for ($y=$band; $y -lt $H; $y++) {
  $row=$y*$stride
  for ($x=0; $x -lt $W; $x++) {
    $i=$row+$x*4
    $bb=$bytes[$i]; $gg=$bytes[$i+1]; $rr=$bytes[$i+2]
    if ([Math]::Abs($rr-252) -le 8 -and [Math]::Abs($gg-217) -le 10 -and [Math]::Abs($bb-211) -le 10) { $bx+=$x; $by+=$y; $bn++ }
  }
}
if ($bn -lt 2000) { Write-Output "FAIL: pig not found (n=$bn)"; exit 1 }
$cx=[int]($bx/$bn); $cy=[int]($by/$bn)
Write-Output "pig centre=($cx,$cy) n=$bn"

# Hover to freeze it, then re-locate
[void][Enum2]::SetCursorPos($cx,$cy)
Start-Sleep -Milliseconds 800
Write-Output ("windows before click: " + (([Enum2]::ForPid($pigPid)) -join ' ; '))

# Right-click and KEEP it simple: down+up, menu should stay open
[void][Enum2]::SetCursorPos($cx,$cy)
Start-Sleep -Milliseconds 150
[Enum2]::mouse_event([Enum2]::RDOWN,0,0,0,[IntPtr]::Zero)
Start-Sleep -Milliseconds 100
[Enum2]::mouse_event([Enum2]::RUP,0,0,0,[IntPtr]::Zero)
Start-Sleep -Milliseconds 900

$after = [Enum2]::ForPid($pigPid)
Write-Output ("windows after click : " + ($after -join ' ; '))
$menu = $after | Where-Object { $_ -like "#32768*" }
if ($menu) { Write-Output "PASS: MENU WINDOW EXISTS -> $menu" }
else { Write-Output "FAIL: no #32768 menu window for this process" }

# Capture while the menu is (hopefully) open
$bmp2 = New-Object System.Drawing.Bitmap($W, $H)
$g2 = [System.Drawing.Graphics]::FromImage($bmp2)
$g2.CopyFromScreen(0,0,0,0, $bmp2.Size); $g2.Dispose()
$bmp2.Save("$env:TEMP\pipig_menu_open.png", [System.Drawing.Imaging.ImageFormat]::Png)
$bmp2.Dispose()
Write-Output "screenshot: $env:TEMP\pipig_menu_open.png"

# Dismiss by pressing ESC, then verify the menu closed
Add-Type @"
using System; using System.Runtime.InteropServices;
public class KK2 { [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte s, uint f, IntPtr e); }
"@
[KK2]::keybd_event(0x1B,0,0,[IntPtr]::Zero)
Start-Sleep -Milliseconds 500
$after2 = [Enum2]::ForPid($pigPid)
$menu2 = $after2 | Where-Object { $_ -like "#32768*" }
if ($menu2) { Write-Output "WARN: menu still open after ESC" } else { Write-Output "PASS: menu dismissed with ESC" } -like "#*" }
if ($menu2) { Write-Output "WARN: menu still open after ESC" } else { Write-Output "PASS: menu dismissed with ESC" }
# DPI-aware: coordinates below are all physical pixels.
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class Dpi { [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); }
"@
[void][Dpi]::SetProcessDPIAware()

Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class RC {
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  public const uint RIGHTDOWN = 0x0008, RIGHTUP = 0x0010;
  public static string Cls(IntPtr h) { var sb=new StringBuilder(256); GetClassNameW(h,sb,256); return sb.ToString(); }
}
"@
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms

$pigProc = Get-Process PiPig -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $pigProc) { Write-Output "FAIL: pig not running"; exit 1 }
$pigPid = $pigProc.Id

$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap($b.Width, $b.Height)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($b.X, $b.Y, 0, 0, $bmp.Size)
$g.Dispose()
$rect = New-Object System.Drawing.Rectangle(0,0,$bmp.Width,$bmp.Height)
$d = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
$bytes = New-Object byte[] ($d.Stride*$d.Height)
[System.Runtime.InteropServices.Marshal]::Copy($d.Scan0, $bytes, 0, $bytes.Length)
$stride = $d.Stride; $W = $bmp.Width; $H = $bmp.Height
$bmp.UnlockBits($d); $bmp.Dispose()

function IsBody([int]$i) {
    $bb=$bytes[$i]; $gg=$bytes[$i+1]; $rr=$bytes[$i+2]
    return ([Math]::Abs($rr-252) -le 8) -and ([Math]::Abs($gg-217) -le 10) -and ([Math]::Abs($bb-211) -le 10)
}

# Find the LARGEST connected component of body-colour pixels (the pig's torso).
# A plain centroid over every matching pixel gets dragged around by unrelated
# skin-toned pixels elsewhere on screen, which is what broke the first attempt.
$bandTop = [int]($H * 0.55)
$visited = New-Object 'bool[]' ($W*$H)
$bestPts = $null

for ($y=$bandTop; $y -lt $H; $y++) {
    for ($x=0; $x -lt $W; $x++) {
        $idx = $y*$W + $x
        if ($visited[$idx]) { continue }
        $i = $y*$stride + $x*4
        if (-not (IsBody $i)) { $visited[$idx] = $true; continue }

        # BFS this component
        $queue = New-Object System.Collections.Queue
        $queue.Enqueue(@($x,$y))
        $visited[$idx] = $true
        $pts = New-Object System.Collections.ArrayList

        while ($queue.Count -gt 0) {
            $cur = $queue.Dequeue()
            $px = $cur[0]; $py = $cur[1]
            [void]$pts.Add($cur)
            foreach ($delta in @(@(1,0),@(-1,0),@(0,1),@(0,-1))) {
                $nx = $px + $delta[0]; $ny = $py + $delta[1]
                if ($nx -lt 0 -or $nx -ge $W -or $ny -lt $bandTop -or $ny -ge $H) { continue }
                $nidx = $ny*$W + $nx
                if ($visited[$nidx]) { continue }
                $ni = $ny*$stride + $nx*4
                if (IsBody $ni) {
                    $visited[$nidx] = $true
                    $queue.Enqueue(@($nx,$ny))
                } else {
                    $visited[$nidx] = $true
                }
            }
        }

        if ($null -eq $bestPts -or $pts.Count -gt $bestPts.Count) { $bestPts = $pts }
    }
}

if ($null -eq $bestPts -or $bestPts.Count -lt 800) {
    Write-Output "FAIL: pig body not found (largest component=$($bestPts.Count))"
    exit 1
}

$sumX=0; $sumY=0
foreach ($p in $bestPts) { $sumX += $p[0]; $sumY += $p[1] }
$cx = [int]($sumX / $bestPts.Count)
$cy = [int]($sumY / $bestPts.Count)
Write-Output "pig torso: n=$($bestPts.Count) centre=($cx,$cy)"

# Click the CENTRE OF THE HEAD band, not the torso centre: the torso centroid can
# land low on the belly, still inside the rect, but the head is where a user aims.
$headY = $cy - 45
if ($headY -lt $bandTop) { $headY = $cy }

# Act like a person: hover onto the pig first. Hovering freezes it
# (paused_by_hover), so the target stops moving before we click.
[void][RC]::SetCursorPos($cx, $headY)
Start-Sleep -Milliseconds 700

# Re-locate after the freeze, since it may have drifted while we hovered
function FindPigCentre {
    $bmp3 = New-Object System.Drawing.Bitmap($W, $H)
    $g3 = [System.Drawing.Graphics]::FromImage($bmp3)
    $g3.CopyFromScreen(0, 0, 0, 0, $bmp3.Size)
    $g3.Dispose()
    $r3 = New-Object System.Drawing.Rectangle(0,0,$W,$H)
    $d3 = $bmp3.LockBits($r3, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $by3 = New-Object byte[] ($d3.Stride*$d3.Height)
    [System.Runtime.InteropServices.Marshal]::Copy($d3.Scan0, $by3, 0, $by3.Length)
    $st3 = $d3.Stride
    $bmp3.UnlockBits($d3); $bmp3.Dispose()
    $sx3=0;$sy3=0;$n3=0
    for ($y=$bandTop; $y -lt $H; $y++) {
        $row = $y*$st3
        for ($x=0; $x -lt $W; $x++) {
            $i = $row + $x*4
            $bb=$by3[$i]; $gg=$by3[$i+1]; $rr=$by3[$i+2]
            if ([Math]::Abs($rr-252) -le 8 -and [Math]::Abs($gg-217) -le 10 -and [Math]::Abs($bb-211) -le 10) {
                $sx3+=$x; $sy3+=$y; $n3++
            }
        }
    }
    if ($n3 -lt 500) { return $null }
    return @{x=[int]($sx3/$n3); y=[int]($sy3/$n3)}
}

$re = FindPigCentre
if ($re) {
    $cx = $re.x; $headY = $re.y - 45
    if ($headY -lt $bandTop) { $headY = $re.y }
    Write-Output "re-located after hover: ($cx,$headY)"
    [void][RC]::SetCursorPos($cx, $headY)
    Start-Sleep -Milliseconds 250
}

$pt = New-Object RC+POINT
$pt.X = $cx; $pt.Y = $headY
$under = [RC]::WindowFromPoint($pt)
$opid = 0
[void][RC]::GetWindowThreadProcessId($under, [ref]$opid)
Write-Output "WindowFromPoint at ($cx,$headY) -> class='$([RC]::Cls($under))' pid=$opid (pig=$pigPid)"

if ($opid -eq $pigPid) {
    Write-Output "PASS: hit-test routes clicks to the pig overlay"
} else {
    Write-Output "FAIL: click falls through to pid $opid"
    exit 1
}

[RC]::mouse_event([RC]::RIGHTDOWN, 0, 0, 0, [IntPtr]::Zero)
Start-Sleep -Milliseconds 90
[RC]::mouse_event([RC]::RIGHTUP, 0, 0, 0, [IntPtr]::Zero)
Start-Sleep -Milliseconds 1200

$fg = [RC]::GetForegroundWindow()
$fcls = [RC]::Cls($fg)
Write-Output "Foreground after right-click: class='$fcls'"
if ($fcls -eq "#32768") { Write-Output "PASS: CONTEXT MENU OPENED" } else { Write-Output "FAIL: no context menu" }

$b2 = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp2 = New-Object System.Drawing.Bitmap($b2.Width, $b2.Height)
$g2 = [System.Drawing.Graphics]::FromImage($bmp2)
$g2.CopyFromScreen($b2.X, $b2.Y, 0, 0, $bmp2.Size)
$g2.Dispose()
$bmp2.Save("$env:TEMP\pipig_menu.png", [System.Drawing.Imaging.ImageFormat]::Png)
$bmp2.Dispose()
Write-Output "screenshot: $env:TEMP\pipig_menu.png"

Add-Type @"
using System;
using System.Runtime.InteropServices;
public class KK { [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte s, uint f, IntPtr e); }
"@
[KK]::keybd_event(0x1B, 0, 0, [IntPtr]::Zero)
Start-Sleep -Milliseconds 300
if (Get-Process PiPig -ErrorAction SilentlyContinue) { Write-Output "PASS: process survived" } else { Write-Output "FAIL: crashed" }
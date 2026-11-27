Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public class PW4 { [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint f); }
"@
$p = Get-Process PiPig -ErrorAction SilentlyContinue | Select-Object -First 1
$h = $p.MainWindowHandle
$w = 1707; $ht = 1067

function Grab {
  $bmp = New-Object System.Drawing.Bitmap $w, $ht
  $gr = [System.Drawing.Graphics]::FromImage($bmp)
  $hdc = $gr.GetHdc()
  [void][PW4]::PrintWindow($h, $hdc, 2)
  $gr.ReleaseHdc($hdc); $gr.Dispose()
  $r = New-Object System.Drawing.Rectangle 0,0,$w,$ht
  $d = $bmp.LockBits($r,[System.Drawing.Imaging.ImageLockMode]::ReadOnly,[System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
  $a = New-Object byte[] ($d.Stride*$d.Height)
  [System.Runtime.InteropServices.Marshal]::Copy($d.Scan0,$a,0,$a.Length)
  $bmp.UnlockBits($d); $bmp.Dispose()
  return ,$a
}

function Stats($a) {
  # sprite body light pink ~ (248,216,208); outline dark brown ~ (62,35,35)
  $body=0; $outline=0
  $minX=[int]::MaxValue;$maxX=-1;$minY=[int]::MaxValue;$maxY=-1
  for ($y=0;$y -lt $ht;$y++) { $row=$y*$w*4
    for ($x=0;$x -lt $w;$x++) { $i=$row+$x*4
      $R=$a[$i+2];$G=$a[$i+1];$B=$a[$i]
      $isBody = [math]::Abs($R-248) -lt 14 -and [math]::Abs($G-216) -lt 16 -and [math]::Abs($B-208) -lt 16
      $isLine = [math]::Abs($R-62) -lt 30 -and [math]::Abs($G-35) -lt 30 -and [math]::Abs($B-35) -lt 30
      if ($isBody -or $isLine) {
        if ($isBody) { $body++ } else { $outline++ }
        if($x -lt $minX){$minX=$x}; if($x -gt $maxX){$maxX=$x}
        if($y -lt $minY){$minY=$y}; if($y -gt $maxY){$maxY=$y}
      } } }
  return @{body=$body; outline=$outline; minX=$minX; maxX=$maxX; minY=$minY; maxY=$maxY}
}

$a1 = Grab
$s1 = Stats $a1
Write-Output ("t0: body={0} outline={1} bbox x={2}..{3} y={4}..{5}  size={6}x{7}" -f $s1.body,$s1.outline,$s1.minX,$s1.maxX,$s1.minY,$s1.maxY,($s1.maxX-$s1.minX+1),($s1.maxY-$s1.minY+1))
Start-Sleep -Seconds 2
$a2 = Grab
$s2 = Stats $a2
Write-Output ("t2: body={0} outline={1} bbox x={2}..{3}" -f $s2.body,$s2.outline,$s2.minX,$s2.maxX)

# pose/position change between frames
$diff = 0
for ($y=[Math]::Max(0,$s1.minY-10); $y -le [Math]::Min($ht-1,$s1.maxY+10); $y++) {
  $row = $y*$w*4
  for ($x=[Math]::Max(0,$s1.minX-10); $x -le [Math]::Min($w-1,$s1.maxX+10); $x++) {
    $i=$row+$x*4
    if ($a1[$i] -ne $a2[$i] -or $a1[$i+1] -ne $a2[$i+1] -or $a1[$i+2] -ne $a2[$i+2]) { $diff++ } } }
Write-Output "changed pixels in pig region over 2s: $diff"
if ($s1.body -gt 2000 -and $s1.outline -gt 300) { Write-Output "RESULT: sprite renders (body + outline present)" } else { Write-Output "RESULT: sprite NOT rendering" }
if ($diff -gt 200) { Write-Output "RESULT: animation active (pose/movement changing)" } else { Write-Output "RESULT: animation looks static" }

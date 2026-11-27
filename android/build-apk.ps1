# Build Pi Pig APK without Gradle: kotlinc (from Android Studio) + d8 + aapt2.
# Usage: powershell -ExecutionPolicy Bypass -File android\build-apk.ps1
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path          # ...\pi-agent\android
$Repo = Split-Path -Parent $Root
$Sdk = "$env:LOCALAPPDATA\Android\Sdk"
$BT = "$Sdk\build-tools\35.0.0"
$Platform = "$Sdk\platforms\android-35\android.jar"
$Java = "C:\Program Files\Android\Android Studio\jbr\bin\java.exe"
$env:JAVA_HOME = "C:\Program Files\Android\Android Studio\jbr"
$env:PATH = "$env:JAVA_HOME\bin;$env:PATH"
$Kotlinc = "C:\Program Files\Android\Android Studio\plugins\Kotlin\kotlinc"
$Out = "$Root\build"
New-Item -ItemType Directory -Force -Path $Out, "$Out\obj", "$Out\apk" | Out-Null

Write-Host "[1/7] Rust .so" -ForegroundColor Cyan
$So = "$Root\target\aarch64-linux-android\release\libpi_pig_android.so"
if (-not (Test-Path $So)) { throw "missing $So — run cargo build --release --target aarch64-linux-android first" }

Write-Host "[2/7] kotlinc" -ForegroundColor Cyan
& "$Kotlinc\bin\kotlinc.bat" "$Root\java\com\pipig\app\PigNative.kt" "$Root\java\com\pipig\app\MainActivity.kt" "$Root\java\com\pipig\app\PigService.kt" `
    -classpath "$Platform;$Kotlinc\lib\kotlin-stdlib.jar" -no-stdlib -d "$Out\classes" -jvm-target 17 -nowarn
if ($LASTEXITCODE -ne 0) { throw "kotlinc failed" }

Write-Host "[3/7] d8 (dex)" -ForegroundColor Cyan
$ClassFiles = Get-ChildItem "$Out\classes" -Recurse -Filter *.class | ForEach-Object { $_.FullName }
$KotlinStdlib = "$Kotlinc\lib\kotlin-stdlib.jar"
& "$BT\d8.bat" --release --lib $Platform --output "$Out\apk" $ClassFiles $KotlinStdlib
if ($LASTEXITCODE -ne 0) { throw "d8 failed" }

Write-Host "[4/7] aapt2 compile+link" -ForegroundColor Cyan
$Manifest = "$Root\AndroidManifest.xml"
& "$BT\aapt2.exe" link -o "$Out\apk\base.apk" -I $Platform --manifest $Manifest `
    -A "$Root\assets" --auto-add-overlay --min-sdk-version 26 --target-sdk-version 34 `
    --version-code 1 --version-name 0.1.0
if ($LASTEXITCODE -ne 0) { throw "aapt2 link failed" }

Write-Host "[5/7] package dex + native lib" -ForegroundColor Cyan
# aapt2 produced resources+manifest; add classes.dex and lib/arm64-v8a/*.so via zip
Add-Type -AssemblyName System.IO.Compression.FileSystem
$Zip = [System.IO.Compression.ZipFile]::Open("$Out\apk\base.apk", "Update")
function Add-Entry($zip, $file, $entryName) {
    $old = $zip.GetEntry($entryName); if ($old) { $old.Delete() }
    [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $file, $entryName) | Out-Null
}
Add-Entry $Zip "$Out\apk\classes.dex" "classes.dex"
Add-Entry $Zip $So "lib/arm64-v8a/libpi_pig_android.so"
$Zip.Dispose()

Write-Host "[6/7] zipalign" -ForegroundColor Cyan
& "$BT\zipalign.exe" -f 4 "$Out\apk\base.apk" "$Out\apk\aligned.apk"
if ($LASTEXITCODE -ne 0) { throw "zipalign failed" }

Write-Host "[7/7] sign" -ForegroundColor Cyan
$Ks = "$Root\debug.keystore"
if (-not (Test-Path $Ks)) {
    & "C:\Program Files\Android\Android Studio\jbr\bin\keytool.exe" -genkeypair -keystore $Ks `
        -storepass android -keypass android -alias pipig -keyalg RSA -keysize 2048 -validity 10000 `
        -dname "CN=Pi Pig, O=PiPig, C=CN" | Out-Null
}
& "$BT\apksigner.bat" sign --ks $Ks --ks-pass pass:android --key-pass pass:android `
    --out "$Repo\dist\PiPig-android.apk" "$Out\apk\aligned.apk"
if ($LASTEXITCODE -ne 0) { throw "apksigner failed" }

Write-Host "DONE: $Repo\dist\PiPig-android.apk" -ForegroundColor Green
Get-Item "$Repo\dist\PiPig-android.apk" | Select-Object Name, Length
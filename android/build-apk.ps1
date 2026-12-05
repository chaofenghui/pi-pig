# Build Pi Pig APK without Gradle: kotlinc (from Android Studio) + d8 + aapt2.
# Usage: powershell -ExecutionPolicy Bypass -File android\build-apk.ps1
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path          # ...\pi-agent\android
$Repo = Split-Path -Parent $Root
$Sdk = if ($env:PIPIG_SDK) { $env:PIPIG_SDK } else { "$env:LOCALAPPDATA\Android\Sdk" }
$BT = "$Sdk\build-tools\35.0.0"
$Platform = "$Sdk\platforms\android-35\android.jar"
$JavaHome = if ($env:PIPIG_JAVA_HOME) { $env:PIPIG_JAVA_HOME } else { "C:\Program Files\Android\Android Studio\jbr" }
$Java = "$JavaHome\bin\java.exe"
$env:JAVA_HOME = $JavaHome
$env:PATH = "$env:JAVA_HOME\bin;$env:PATH"
$Kotlinc = if ($env:PIPIG_KOTLINC) { $env:PIPIG_KOTLINC } else { "C:\Program Files\Android\Android Studio\plugins\Kotlin\kotlinc" }
$Out = "$Root\build"
New-Item -ItemType Directory -Force -Path $Out, "$Out\obj", "$Out\apk", "$Repo\dist" | Out-Null

Write-Host "[1/7] Rust .so" -ForegroundColor Cyan
$So = "$Root\target\aarch64-linux-android\release\libpi_pig_android.so"
if (-not (Test-Path $So)) { throw "missing $So — run cargo build --release --target aarch64-linux-android first" }

Write-Host "[2/7] kotlinc" -ForegroundColor Cyan
$GenieX = "$Repo\tools\geniex"
$GxJar = "$GenieX\aar\classes.jar"
$CoroutinesCore = "$GenieX\kotlinx-coroutines-core-jvm-1.8.1.jar"
$CoroutinesAndroid = "$GenieX\kotlinx-coroutines-android-1.8.1.jar"
$StdlibNew = "$GenieX\kotlin-stdlib-2.2.20.jar"
$Annotations = "$GenieX\annotations-24.0.1.jar"
foreach ($j in @($GxJar, $CoroutinesCore, $CoroutinesAndroid, $StdlibNew, $Annotations)) {
    if (-not (Test-Path $j)) { throw "missing $j — download GenieX AAR + deps into tools\geniex first" }
}
$env:JAVA_OPTS = "-Xmx1g -Dfile.encoding=UTF-8"
# Invoke the compiler jar directly: kotlinc.bat mangles multi-entry -classpath
# values that contain ';' (each jar after the first is treated as a source file).
$KotlinCompilerJar = "$Kotlinc\lib\kotlin-compiler.jar"
& $Java -Xmx1g "-Dfile.encoding=UTF-8" -cp $KotlinCompilerJar org.jetbrains.kotlin.cli.jvm.K2JVMCompiler `
    "$Root\java\com\pipig\app\PigNative.kt" "$Root\java\com\k2fsa\sherpa\onnx\Speaker.kt" "$Root\java\com\k2fsa\sherpa\onnx\Tts.kt" "$Root\java\com\pipig\app\VoicePrint.kt" "$Root\java\com\pipig\app\NeuralVoice.kt" "$Root\java\com\pipig\app\DeviceTier.kt" "$Root\java\com\pipig\app\SecurePrefs.kt" "$Root\java\com\pipig\app\ChildSafety.kt" "$Root\java\com\pipig\app\StudyReminder.kt" "$Root\java\com\pipig\app\WeeklyReport.kt" "$Root\java\com\pipig\app\LocalBrain.kt" "$Root\java\com\pipig\app\AudioBrain.kt" "$Root\java\com\pipig\app\VisionBrain.kt" "$Root\java\com\pipig\app\CloudBrain.kt" "$Root\java\com\pipig\app\MicRecorder.kt" "$Root\java\com\pipig\app\VoiceBox.kt" "$Root\java\com\pipig\app\KnowledgeUpdater.kt" "$Root\java\com\pipig\app\AppUpdater.kt" "$Root\java\com\pipig\app\CaptureActivity.kt" "$Root\java\com\pipig\app\MainActivity.kt" "$Root\java\com\pipig\app\PigService.kt" `
    -cp "$Platform;$Kotlinc\lib\kotlin-stdlib.jar;$GxJar;$CoroutinesCore;$CoroutinesAndroid;$Annotations" -no-stdlib -d "$Out\classes" -jvm-target 17 -nowarn
if ($LASTEXITCODE -ne 0) { throw "kotlinc failed" }

Write-Host "[3/7] d8 (dex)" -ForegroundColor Cyan
$ClassFiles = Get-ChildItem "$Out\classes" -Recurse -Filter *.class | ForEach-Object { $_.FullName }
$KotlinStdlib = $StdlibNew
# jar the classes first: passing hundreds of .class paths overflows the
# Windows command-line limit once the app grows
$ClassesJar = "$Out\obj\classes.jar"
& "$JavaHome\bin\jar.exe" cf $ClassesJar -C "$Out\classes" .
if ($LASTEXITCODE -ne 0) { throw "jar failed" }
& "$BT\d8.bat" --release --lib $Platform --min-api 27 --output "$Out\apk" $ClassesJar $KotlinStdlib $GxJar $CoroutinesCore $CoroutinesAndroid
if ($LASTEXITCODE -ne 0) { throw "d8 failed" }

Write-Host "[4/7] aapt2 compile+link" -ForegroundColor Cyan
$Manifest = "$Root\AndroidManifest.xml"
# compile mipmap resources (launcher icon)
$ResDir = "$Root\res"
$CompiledRes = "$Out\res"
New-Item -ItemType Directory -Force -Path $CompiledRes | Out-Null
if (Test-Path $ResDir) {
    Get-ChildItem $ResDir -Recurse -Filter *.png | ForEach-Object {
        & "$BT\aapt2.exe" compile $_.FullName -o $CompiledRes
        if ($LASTEXITCODE -ne 0) { throw "aapt2 compile failed: $($_.Name)" }
    }
}
$ResFlags = @()
Get-ChildItem $CompiledRes -Filter *.flat | ForEach-Object { $ResFlags += @("-R", $_.FullName) }
& "$BT\aapt2.exe" link -o "$Out\apk\base.apk" -I $Platform --manifest $Manifest `
    -A "$Root\assets" --auto-add-overlay --min-sdk-version 27 --target-sdk-version 34 `
    --version-code 18 --version-name 0.16.0 @ResFlags
if ($LASTEXITCODE -ne 0) { throw "aapt2 link failed" }

Write-Host "[5/7] package dex + native lib" -ForegroundColor Cyan
# aapt2 produced resources+manifest; add classes.dex and lib/arm64-v8a/*.so via zip
Add-Type -AssemblyName System.IO.Compression.FileSystem
$Zip = [System.IO.Compression.ZipFile]::Open("$Out\apk\base.apk", "Update")
# aapt2 on Windows writes asset entries with backslashes (assets\frames\idle.png)
# which Android's AssetManager cannot open — normalize every entry to forward slashes
$bad = $Zip.Entries | Where-Object { $_.FullName.Contains("\") }
foreach ($e in @($bad)) {
    $fixed = $e.FullName.Replace("\", "/")
    $tmp = Join-Path $env:TEMP ("asset_" + [guid]::NewGuid().ToString("N"))
    [System.IO.Compression.ZipFileExtensions]::ExtractToFile($e, $tmp, $true)
    $e.Delete()
    [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($Zip, $tmp, $fixed) | Out-Null
    Remove-Item $tmp -Force
}
function Add-Entry($zip, $file, $entryName) {
    $old = $zip.GetEntry($entryName); if ($old) { $old.Delete() }
    [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $file, $entryName) | Out-Null
}
Add-Entry $Zip "$Out\apk\classes.dex" "classes.dex"
# d8 may emit multiple dex files once GenieX + coroutines are included
Get-ChildItem "$Out\apk" -Filter "classes*.dex" | ForEach-Object { Add-Entry $Zip $_.FullName $_.Name }
Add-Entry $Zip $So "lib/arm64-v8a/libpi_pig_android.so"
# GenieX native runtime (QNN HTP v79/v81 skels included → SM8850 supported)
Get-ChildItem "$GenieX\aar\jni\arm64-v8a" -Filter *.so | ForEach-Object {
    Add-Entry $Zip $_.FullName "lib/arm64-v8a/$($_.Name)"
}
# sherpa-onnx speaker-embedding runtime (CPU) for voiceprint identification
$SherpaLibs = "$Repo\tools\sherpa-libs"
if (Test-Path $SherpaLibs) {
    Get-ChildItem $SherpaLibs -Filter *.so | ForEach-Object {
        Add-Entry $Zip $_.FullName "lib/arm64-v8a/$($_.Name)"
    }
}
$Zip.Dispose()

Write-Host "[6/7] zipalign" -ForegroundColor Cyan
& "$BT\zipalign.exe" -f 4 "$Out\apk\base.apk" "$Out\apk\aligned.apk"
if ($LASTEXITCODE -ne 0) { throw "zipalign failed" }

Write-Host "[7/7] sign" -ForegroundColor Cyan
$Ks = "$Root\debug.keystore"
if (-not (Test-Path $Ks)) {
    & "$JavaHome\bin\keytool.exe" -genkeypair -keystore $Ks `
        -storepass android -keypass android -alias pipig -keyalg RSA -keysize 2048 -validity 10000 `
        -dname "CN=Pi Pig, O=PiPig, C=CN" | Out-Null
}
& "$BT\apksigner.bat" sign --ks $Ks --ks-pass pass:android --key-pass pass:android `
    --out "$Repo\dist\PiPig-android.apk" "$Out\apk\aligned.apk"
if ($LASTEXITCODE -ne 0) { throw "apksigner failed" }

Write-Host "DONE: $Repo\dist\PiPig-android.apk" -ForegroundColor Green
Get-Item "$Repo\dist\PiPig-android.apk" | Select-Object Name, Length
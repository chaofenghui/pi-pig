<#
.SYNOPSIS
  启动 Pi Pig 的端侧语音服务 + 小猪本体。

.DESCRIPTION
  端侧语音需要两个进程：
    1. voice-service (python server.py)  — 常驻，加载 whisper-small + piper，约 600MB 内存
    2. PiPig.exe                          — 桌面宠物，通过 HTTP 调用上面的服务

  本脚本会：
    * 清理占用 8765 端口的僵尸 python 进程（服务被强杀后常见，会导致新实例绑定失败）
    * 启动服务并等待 /health 就绪（模型加载 + 预热约 5~8 秒）
    * 启动小猪

.NOTES
  模型下载需要 HF_ENDPOINT=https://hf-mirror.com（huggingface.co 在本机不可达）。
  首次运行前请先执行一次 install.ps1 之外的模型下载，或让服务自动下载。
#>
param(
    [int]$Port = 8765,
    [switch]$ServiceOnly,   # 只起服务，不起小猪
    [switch]$SkipWait       # 不等待健康检查（调试用）
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path
$VenvPython = Join-Path $Root ".venv\Scripts\python.exe"
$Server = Join-Path $Root "server.py"
$PigExe = Join-Path (Split-Path -Parent $Root) "dist\PiPig.exe"
$LogFile = Join-Path $Root "voice-service.log"

function Write-Step($msg) { Write-Host "[voice] $msg" -ForegroundColor Cyan }
function Write-Ok($msg)   { Write-Host "[  ok ] $msg" -ForegroundColor Green }
function Write-Warn2($msg){ Write-Host "[warn ] $msg" -ForegroundColor Yellow }

# ── 前置检查 ──────────────────────────────────────────────
if (-not (Test-Path $VenvPython)) {
    Write-Error "找不到 venv: $VenvPython`n请先创建虚拟环境并安装依赖。"
}
if (-not (Test-Path $Server)) {
    Write-Error "找不到 server.py: $Server"
}

# ── 清理占用端口的僵尸进程 ────────────────────────────────
# 服务被强杀时，PowerShell 包装进程死了但 python 子进程会活下来继续占端口，
# 导致新实例报 [WinError 10048] 绑定失败。这里主动清理。
$conns = Get-NetTCPConnection -LocalPort $Port -State Listen -ErrorAction SilentlyContinue
if ($conns) {
    foreach ($c in $conns) {
        $proc = Get-Process -Id $c.OwningProcess -ErrorAction SilentlyContinue
        if ($proc -and $proc.Name -eq "python") {
            Write-Warn2 "端口 $Port 被 python (PID $($proc.Id)) 占用，正在清理"
            Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
        } else {
            Write-Error "端口 $Port 被非 python 进程占用: $($proc.Name) (PID $($c.OwningProcess))。请手动处理。"
        }
    }
    Start-Sleep -Seconds 2
}

# ── 启动服务 ──────────────────────────────────────────────
Write-Step "启动端侧语音服务 (端口 $Port)…"

# 用 WMI 创建进程，而不是 Start-Process：
#   Start-Process 的子进程挂在本脚本的 Job Object 下，脚本一退出
#   整个进程树被连带终止——常驻服务活不过几秒。
#   WMI 创建的进程由 WmiPrvSE 托管，彻底脱离父进程树。
# 副作用：WMI 进程不继承 PowerShell 会话级环境变量，所以这里不设 $env:。
#   server.py 内部已用 os.environ.setdefault 设好 HF_ENDPOINT 等默认值。
$cmd = "`"$VenvPython`" -X utf8 `"$Server`" --port $Port --log-file `"$LogFile`""
$wmi = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{
    CommandLine      = $cmd
    CurrentDirectory = $Root
}
if ($wmi.ReturnValue -ne 0) {
    Write-Error "WMI 创建服务进程失败 (ReturnValue=$($wmi.ReturnValue))"
}
$svcPid = $wmi.ProcessId

# 日志由 server.py 自己写（--log-file）。不用 -RedirectStandardOutput：
# 那个参数会让 PowerShell 持有文件句柄直到子进程退出，而服务是常驻的，
# 结果就是本脚本永不返回。
Write-Ok "服务进程已启动 (PID $svcPid)，日志: $LogFile"

# ── 等待就绪 ──────────────────────────────────────────────
if (-not $SkipWait) {
    Write-Step "等待模型加载与预热（首次约 5~10 秒）…"
    $ready = $false
    for ($i = 0; $i -lt 60; $i++) {
        Start-Sleep -Seconds 1
        if (-not (Get-Process -Id $svcPid -ErrorAction SilentlyContinue)) {
            Write-Error "服务进程意外退出。请查看 $LogFile"
        }
        try {
            $h = Invoke-RestMethod -Uri "http://127.0.0.1:$Port/health" -TimeoutSec 3
            if ($h.status -eq "ok") {
                Write-Ok ("服务就绪: ASR={0}  TTS={1}" -f $h.asr, $h.tts)
                $ready = $true
                break
            }
        } catch { }
    }
    if (-not $ready) { Write-Warn2 "等待超时，服务可能仍在加载。可用 GET /health 复查。" }
}

# ── 启动小猪 ──────────────────────────────────────────────
if ($ServiceOnly) {
    Write-Ok "仅服务模式，未启动小猪。"
    return
}

if (Get-Process -Name "PiPig" -ErrorAction SilentlyContinue) {
    Write-Warn2 "小猪已在运行，跳过启动。"
} elseif (Test-Path $PigExe) {
    Start-Process -FilePath $PigExe
    Write-Ok "小猪已启动: $PigExe"
} else {
    Write-Warn2 "找不到 $PigExe，请先 cargo build --release 并复制到 dist\。"
}

Write-Host ""
Write-Host "提示：右键小猪 → ⚙ 设置，确认「语音后端」为「本地端侧」。" -ForegroundColor DarkGray
Write-Host "      停止服务：Stop-Process -Id $svcPid" -ForegroundColor DarkGray

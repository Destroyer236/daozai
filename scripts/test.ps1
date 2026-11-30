param([switch]$UiOnly, [switch]$OtherOnly)
# 全量单测默认固定串行：多数测试共享进程级状态（egui 上下文、ENV_LOCK、%APPDATA% 配置目录、
# Win32 窗口句柄、私有内存统计），并行会随机假失败。
# 实测 -OtherThreads 4：其余组 51~94 秒，但每次失败的 2~3 项都不同
# （layered::tests::presenting_many_frames_does_not_leak、messenger::desktop::*、
# system::avoidance_tests::registered_3ds_max_*、quota::doubao::* 等），单个串行跑均通过。
# 串行基线：UI 组 479 秒 + 其余组 242 秒，约 12 分钟。
# 分组开关只为分段排查，不改变并发度。
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path $PSScriptRoot -Parent
$toolchainBin = Join-Path $env:USERPROFILE '.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin'
$cargoExe = $env:CARGO
if (-not $cargoExe -and (Test-Path -LiteralPath (Join-Path $toolchainBin 'cargo.exe'))) { $cargoExe = Join-Path $toolchainBin 'cargo.exe' }
if (-not $cargoExe) { $cargoExe = 'cargo' }
if ((Test-Path -LiteralPath (Join-Path $toolchainBin 'cargo.exe')) -and (($env:PATH -split ';') -notcontains $toolchainBin)) { $env:PATH = $toolchainBin + ';' + $env:PATH }
$common = @('test', '--lib', '--features', 'record,sdk-js,sdk-material', '--target', 'x86_64-pc-windows-msvc')
Push-Location $projectRoot
$clock = [Diagnostics.Stopwatch]::StartNew()
try {
    if (-not $OtherOnly) {
        Write-Output '== UI 测试 =='
        $uiArgs = $common + @('--', 'ui_tests::', 'doubao_ui_tests::', '--test-threads=1')
        & $cargoExe @uiArgs
        if ($LASTEXITCODE -ne 0) { throw 'UI 测试失败' }
    }
    if (-not $UiOnly) {
        Write-Output '== 其余测试 =='
        $otherArgs = $common + @('--', '--test-threads=1', '--skip', 'ui_tests::', '--skip', 'doubao_ui_tests::')
        & $cargoExe @otherArgs
        if ($LASTEXITCODE -ne 0) { throw '其余测试失败' }
    }
} finally {
    Pop-Location
    Write-Output ("总耗时 {0:N1} 秒" -f $clock.Elapsed.TotalSeconds)
}

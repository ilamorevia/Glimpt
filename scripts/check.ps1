#requires -Version 7.0
<#
.SYNOPSIS
    在仓库根目录执行与 CI 相同的 Windows 检查，写入 Cargo 构建目录。任一步失败即抛错。
.PARAMETER Toolchain
    rustup 工具链名（如 stable-gnu），不带 +。留空时沿用当前 Cargo 工具链。
.PARAMETER Portable
    验证便携版并向打包脚本返回通过校验的 EXE。便携 Release 使用独立构建目录。
#>
[CmdletBinding()]
param([string]$Toolchain = '', [switch]$Portable)

$ErrorActionPreference = 'Stop'

function Invoke-Cargo([string[]]$CargoArgs) {
    if ($Toolchain) {
        $CargoArgs = @("+$Toolchain") + $CargoArgs
    }
    Write-Host "==> cargo $CargoArgs"
    & cargo @CargoArgs
    # PowerShell 7 默认不会把原生进程的非零退出码转换为异常。
    if ($LASTEXITCODE -ne 0) {
        throw "cargo $CargoArgs 失败，退出码：$LASTEXITCODE"
    }
}

$previousEncoding = [Console]::OutputEncoding
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    # Cargo 输出 UTF-8 JSON，不能用本机旧代码页解码中文描述或路径。
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
    $features = @()
    $build = @('build', '--release', '--locked', '--message-format=json-render-diagnostics')
    if ($Portable) {
        $features = @('--features', 'portable')
        $build += @('--target-dir', 'target/portable')
    }
    Invoke-Cargo (@('test', '--locked') + $features + @('--', '--color', 'never')) |
        Tee-Object -Variable results | Out-Host
    # 避免测试被改名、忽略或移除后仍将未经校验的配置作为默认模板分发。
    if ($Portable -and $results -cnotcontains 'test config::tests::distribution_template_matches_defaults ... ok') {
        throw '便携版必须通过默认配置模板测试。'
    }
    Invoke-Cargo (@('clippy', '--locked', '--all-targets') + $features + @('--', '-D', 'warnings')) | Out-Host

    $metadata = Invoke-Cargo @('metadata', '--locked', '--no-deps', '--format-version', '1') | ConvertFrom-Json
    $package = $metadata.packages | Where-Object name -ceq 'Glimpt'
    if (!$package.version -or !$package.description) {
        throw 'Cargo.toml 缺少 Glimpt 包、版本或描述。'
    }

    # 按包 ID 取本次构建的实际产物，避免自定义 target 目录时误验旧版 EXE。
    $exe = Invoke-Cargo ($build + $features) |
        ConvertFrom-Json | Where-Object {
            $_.reason -eq 'compiler-artifact' -and $_.package_id -ceq $package.id -and
            $_.target.name -ceq 'Glimpt' -and $_.executable
        } | Select-Object -ExpandProperty executable
    if (!$exe) { throw 'Cargo 未返回 Glimpt.exe 的构建路径。' }

    $binary = Get-Item -LiteralPath $exe
    if ($binary.Length -gt 5MB) {
        throw "Glimpt.exe 为 $($binary.Length) 字节，超过 5 MiB 上限。"
    }
    # 便携包名标注了 x64；自定义 Cargo target 不应生成架构与文件名不符的包。
    if ($Portable) {
        $reader = [IO.BinaryReader]::new($binary.OpenRead())
        try {
            $reader.BaseStream.Position = 0x3c
            $reader.BaseStream.Position = $reader.ReadUInt32()
            if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) {
                throw '便携包需要 Windows x64 EXE。'
            }
        } finally { $reader.Dispose() }
    }
    $info = $binary.VersionInfo
    $expected = @{
        ProductName      = $package.name
        InternalName     = $package.name
        OriginalFilename = 'Glimpt.exe'
        FileDescription  = $package.description
        ProductVersion   = $package.version
        FileVersion      = $package.version
    }
    foreach ($key in $expected.Keys) {
        if ($info.$key -cne $expected[$key]) {
            throw "Glimpt.exe 的 $key 与 Cargo.toml 不一致：期望「$($expected[$key])」，实际「$($info.$key)」。"
        }
    }
    Write-Host "已通过 Windows 文件信息与大小校验：$exe ($($binary.Length) 字节)"
    if ($Portable) { return $binary }
} finally {
    Pop-Location
    [Console]::OutputEncoding = $previousEncoding
}

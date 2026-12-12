#requires -Version 7.0
<#
.SYNOPSIS
    在仓库根目录执行与 CI 相同的 Windows 检查，写入 Cargo 构建目录。任一步失败即抛错。
.PARAMETER Toolchain
    rustup 工具链名（如 stable-gnu），不带 +。留空时沿用当前 Cargo 工具链。
#>
[CmdletBinding()]
param([string]$Toolchain = '')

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
    Invoke-Cargo @('test', '--locked')
    Invoke-Cargo @('clippy', '--locked', '--all-targets', '--', '-D', 'warnings')

    $metadata = Invoke-Cargo @('metadata', '--locked', '--no-deps', '--format-version', '1') | ConvertFrom-Json
    $package = $metadata.packages | Where-Object name -ceq 'Glimpt'
    if (!$package.version -or !$package.description) {
        throw 'Cargo.toml 缺少 Glimpt 包、版本或描述。'
    }

    # 按包 ID 取本次构建的实际产物，避免自定义 target 目录时误验旧版 EXE。
    $exe = Invoke-Cargo @('build', '--release', '--locked', '--message-format=json-render-diagnostics') |
        ConvertFrom-Json | Where-Object {
            $_.reason -eq 'compiler-artifact' -and $_.package_id -ceq $package.id -and
            $_.target.name -ceq 'Glimpt' -and $_.executable
        } | Select-Object -ExpandProperty executable
    if (!$exe) { throw 'Cargo 未返回 Glimpt.exe 的构建路径。' }

    $info = (Get-Item -LiteralPath $exe).VersionInfo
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
    Write-Host "已通过 Windows 文件信息校验：$exe"
} finally {
    Pop-Location
    [Console]::OutputEncoding = $previousEncoding
}

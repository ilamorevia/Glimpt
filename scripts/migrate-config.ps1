#requires -Version 7.4
<#
.SYNOPSIS
    仅供本机开发者显式执行一次。退出旧版后把当前用户的 Glimpt 设置迁到项目根，回读验证后将原件移入回收站。
#>
[CmdletBinding(SupportsShouldProcess)]
param([string]$Toolchain = '')

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$source = Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'Glimpt/config.toml'
$destination = Join-Path $root 'config.toml'
$template = Join-Path $root 'config.example.toml'

function Assert-Exited {
    if (Get-Process -Name Glimpt -ErrorAction SilentlyContinue) {
        throw 'Glimpt 仍在运行。请从托盘退出后重试；未回收旧配置。'
    }
}

function Assert-RegularFile([string]$Path) {
    $file = Get-Item -LiteralPath $Path -Force
    if ($file.PSIsContainer -or $file.LinkType -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "不是普通文件，已停止迁移：$Path"
    }
}

Assert-Exited
Assert-RegularFile $source
if ((Get-Item -LiteralPath (Split-Path -Parent $source) -Force).LinkType) {
    throw '旧版配置目录是链接，已停止迁移。'
}
if (Test-Path -LiteralPath $destination) {
    Assert-RegularFile $destination
    if ((Get-FileHash -LiteralPath $destination).Hash -cne (Get-FileHash -LiteralPath $template).Hash) {
        throw '根目录已有非默认配置，请先手动比对两份文件。两份均保留。'
    }
}
if (!$PSCmdlet.ShouldProcess($source, "迁移到 $destination 并在校验成功后将原件移入回收站")) { return }

$original = (Get-FileHash -LiteralPath $source).Hash
$previous = $env:GLIMPT_MIGRATE_SOURCE
Push-Location -LiteralPath $root
try {
    $env:GLIMPT_MIGRATE_SOURCE = $source
    $argsList = @('test', '--locked', 'config::tests::migrate_local_config_once', '--', '--ignored', '--exact', '--color', 'never')
    if ($Toolchain) { $argsList = @("+$Toolchain") + $argsList }
    $result = & cargo @argsList
    if ($LASTEXITCODE -ne 0 -or $result -cnotcontains 'test config::tests::migrate_local_config_once ... ok') {
        throw '未通过迁移与回读校验，旧文件已保留。请检查旧配置格式和项目目录写入权限。'
    }
    Assert-Exited
    Assert-RegularFile $destination
    Assert-RegularFile $source
    if ((Get-FileHash -LiteralPath $source).Hash -cne $original) {
        throw '迁移期间原件发生变化，已保留两份文件。'
    }
    # 显式使用 Windows 回收站，失败时不尝试任何永久删除操作。
    [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($source,
        [Microsoft.VisualBasic.FileIO.UIOption]::OnlyErrorDialogs,
        [Microsoft.VisualBasic.FileIO.RecycleOption]::SendToRecycleBin,
        [Microsoft.VisualBasic.FileIO.UICancelOption]::ThrowException)
    Write-Host "配置已迁移并校验：$destination。旧配置已移入回收站。"
} finally {
    $env:GLIMPT_MIGRATE_SOURCE = $previous
    Pop-Location
}

#requires -Version 7.4
<#
.SYNOPSIS
    校验并生成仅含 Glimpt.exe 和默认 config.toml 的 Windows x64 便携包，不上传或发布。
.PARAMETER Toolchain
    传给 check.ps1 的 rustup 工具链名，如 stable-gnu。留空使用当前工具链。
#>
[CmdletBinding()]
param([string]$Toolchain = '')

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$template = Join-Path $root 'config.example.toml'
$dist = Join-Path $root 'dist'
$folder = Join-Path $dist 'Glimpt'
$exe = Join-Path $folder 'Glimpt.exe'
$config = Join-Path $folder 'config.toml'
$exeChecksum = Join-Path $dist 'Glimpt.exe.sha256'

# 拒绝目录联接、符号链接和硬链接，避免写到打包目录以外的个人文件。
function Assert-PlainPath([string]$Path, [bool]$Directory = $false) {
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.PSIsContainer -ne $Directory -or $item.LinkType -or
        ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "非预期的文件类型或链接，请先移走：$Path"
    }
}

function Get-ChecksumLine([string]$File) {
    $hash = (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash.ToLowerInvariant()
    return "$hash  $([IO.Path]::GetFileName($File))"
}

# 首次生成允许两者都不存在；再次打包必须能确认原产物与其外置校验文件一致。
function Assert-GeneratedFile([string]$File, [string]$Checksum) {
    if (!(Test-Path -LiteralPath $File) -and !(Test-Path -LiteralPath $Checksum)) { return }
    Assert-PlainPath $File
    Assert-PlainPath $Checksum
    if ((Get-Content -LiteralPath $Checksum -Raw).TrimEnd() -cne (Get-ChecksumLine $File)) {
        throw "已有产物校验失败，请先另存并移走：$File"
    }
}

function Assert-PackageContents([string]$Archive, [hashtable]$Hashes) {
    $zip = [IO.Compression.ZipFile]::OpenRead($Archive)
    try {
        if ($zip.Entries.Count -ne $Hashes.Count) { throw 'ZIP 文件数量错误。' }
        foreach ($name in $Hashes.Keys) {
            $entry = $zip.GetEntry($name)
            if (!$entry) { throw "ZIP 缺少 $name。" }
            $stream = $entry.Open()
            try {
                $hash = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash
            } finally { $stream.Dispose() }
            $path = Join-Path $folder $name
            if ($hash -cne $Hashes[$name] -or (Get-FileHash -LiteralPath $path).Hash -cne $hash) {
                throw "ZIP、便携目录与源文件的 $name 内容不一致。"
            }
        }
    } finally { $zip.Dispose() }
}

Assert-PlainPath $template
# 在默认值测试和归档之间禁止改写模板。绝不把项目根的个人配置或 dist 内文件用作打包来源。
$templateLock = [IO.File]::OpenRead($template)
try {
    $binary = & "$PSScriptRoot/check.ps1" -Toolchain $Toolchain -Portable
    $version = $binary.VersionInfo.ProductVersion
    $archive = Join-Path $dist "Glimpt-windows-x64-v$version.zip"
    $sources = @{ 'Glimpt.exe' = $binary.FullName; 'config.toml' = $template }
    $hashes = @{}
    foreach ($name in $sources.Keys) {
        $hashes[$name] = (Get-FileHash -LiteralPath $sources[$name]).Hash
    }

    foreach ($path in $dist, $folder) {
        if (!(Test-Path -LiteralPath $path)) { [void][IO.Directory]::CreateDirectory($path) }
        Assert-PlainPath $path $true
    }
    $existing = @(Get-ChildItem -LiteralPath $folder -Force)
    if ($existing.Count -ne 0) {
        if ($existing.Count -ne 2 -or $existing.Name -cnotcontains 'config.toml' -or
            $existing.Name -cnotcontains 'Glimpt.exe') {
            throw 'dist/Glimpt 含有非预期文件，请先另存并移走该目录。'
        }
        Assert-PlainPath $config
        if ((Get-FileHash -LiteralPath $config).Hash -cne $hashes['config.toml']) {
            throw 'dist/Glimpt/config.toml 与默认模板不同。为保护个人配置，请先移走整个便携目录及其校验文件。'
        }
    }
    Assert-GeneratedFile $exe $exeChecksum
    Assert-GeneratedFile $archive "$archive.sha256"

    # 即使重复打包，也不覆盖已存在的配置；仅更新已验证的构建产物。
    if ($existing.Count -eq 0) { [IO.File]::Copy($template, $config) }
    [IO.File]::Copy($binary.FullName, $exe, $true)
    $output = [IO.File]::Create($archive)
    try {
        $zip = [IO.Compression.ZipArchive]::new($output, [IO.Compression.ZipArchiveMode]::Create)
        try {
            foreach ($name in $sources.Keys) {
                [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $sources[$name], $name)
            }
        } finally { $zip.Dispose() }
    } finally { $output.Dispose() }

    Assert-PackageContents $archive $hashes
    foreach ($file in $exe, $archive) {
        $checksum = Join-Path $dist "$([IO.Path]::GetFileName($file)).sha256"
        Get-ChecksumLine $file | Set-Content -LiteralPath $checksum -Encoding ascii
        Assert-GeneratedFile $file $checksum
        Write-Host (Get-Content -LiteralPath $checksum)
    }
    Write-Host "已验证便携目录 $folder 和压缩包 $archive。"
} finally {
    $templateLock.Dispose()
}

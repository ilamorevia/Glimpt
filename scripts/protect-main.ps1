<#
.SYNOPSIS
    Configures local Git hook protection and GitHub branch protection rules for `main`.

.DESCRIPTION
    1. Optionally configures `git config --local core.hooksPath .githooks` to block accidental local commits
       and direct pushes to `main`.
    2. Applies GitHub Branch Protection Rules to `main` via `gh api`:
       - Require a Pull Request (no approving review required by default)
       - Require the `verify` check from GitHub Actions to pass before merging
       - Enforce rules for repository administrators
       - Block force pushes and branch deletions

.PARAMETER Repo
    Optional GitHub repository slug in `owner/repo` format. If omitted, the script
    attempts to detect it from `git remote get-url origin`.

.PARAMETER Branch
    Protected branch name. Defaults to `main`.

.PARAMETER RequiredApprovals
    Number of required Pull Request approvals. Defaults to 0 for solo development.

.PARAMETER EnableLocalHooks
    Also enable the repository's optional pre-commit and pre-push hooks.

.EXAMPLE
    .\scripts\protect-main.ps1
    .\scripts\protect-main.ps1 -Repo "ilamorevia/glimpt" -EnableLocalHooks
#>
[CmdletBinding()]
param(
    [string]$Repo = "",
    [string]$Branch = "main",
    [ValidateRange(0, 6)]
    [int]$RequiredApprovals = 0,
    [switch]$EnableLocalHooks
)

$ErrorActionPreference = "Stop"

function Invoke-NativeAllowFail {
    param([scriptblock]$Command)
    $prev = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        & $Command 2>$null
    } finally {
        $ErrorActionPreference = $prev
    }
}

function Resolve-RepoSlugFromOrigin {
    $originUrl = Invoke-NativeAllowFail { & git remote get-url origin }
    if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($originUrl)) {
        return ""
    }
    $url = ($originUrl | Out-String).Trim()
    if ($url -match "github\.com[:/](?<owner>[^/]+)/(?<name>[^/]+?)(?:\.git)?$") {
        return "$($Matches['owner'])/$($Matches['name'])"
    }
    return ""
}

Write-Host "==> [1/2] 检查本地 Git 环境..." -ForegroundColor Cyan

$gitCmd = Get-Command git -ErrorAction SilentlyContinue
if (-not $gitCmd) {
    Write-Error "未检测到 git 命令，请先安装 Git for Windows。"
    exit 1
}

Invoke-NativeAllowFail { & git rev-parse --is-inside-work-tree } | Out-Null
if ($LASTEXITCODE -ne 0) {
    Write-Warning "当前目录尚未初始化为 Git 仓库。请先运行 'git init' 并关联远端后再次执行本脚本。"
    exit 1
}

if ($EnableLocalHooks) {
    & git config --local core.hooksPath .githooks
    if ($LASTEXITCODE -ne 0) {
        Write-Error "设置 git config core.hooksPath .githooks 失败。"
        exit 1
    }
    Write-Host "    已启用本地钩子：.githooks/pre-commit 与 .githooks/pre-push（拦截直接提交/推送至 main）。" -ForegroundColor Green
}

Write-Host "==> [2/2] 配置 GitHub 远端分支保护规则 ($Branch)..." -ForegroundColor Cyan

if ([string]::IsNullOrWhiteSpace($Repo)) {
    $Repo = Resolve-RepoSlugFromOrigin
}

if ([string]::IsNullOrWhiteSpace($Repo)) {
    Write-Warning "未能从 git remote origin 自动解析 GitHub 仓库名 (owner/repo)。"
    Write-Host "请手动传入 -Repo 参数重试，例如：" -ForegroundColor Yellow
    Write-Host "  .\scripts\protect-main.ps1 -Repo `"ilamorevia/glimpt`"" -ForegroundColor Yellow
    exit 0
}

$ghCmd = Get-Command gh -ErrorAction SilentlyContinue
if (-not $ghCmd) {
    Write-Warning "未安装 GitHub CLI (gh)，无法自动写入 GitHub 分支保护规则。"
    Write-Host "请按以下步骤安装并登录 gh 后重新运行：" -ForegroundColor Yellow
    Write-Host "  1. scoop install gh" -ForegroundColor Yellow
    Write-Host "  2. gh auth login" -ForegroundColor Yellow
    Write-Host "  3. .\scripts\protect-main.ps1 -Repo `"$Repo`"" -ForegroundColor Yellow
    exit 0
}

Invoke-NativeAllowFail { & gh auth status } | Out-Null
if ($LASTEXITCODE -ne 0) {
    Write-Warning "GitHub CLI (gh) 尚未登录，无法自动写入 GitHub 分支保护规则。"
    Write-Host "请先执行登录并重试：" -ForegroundColor Yellow
    Write-Host "  1. gh auth login" -ForegroundColor Yellow
    Write-Host "  2. .\scripts\protect-main.ps1 -Repo `"$Repo`"" -ForegroundColor Yellow
    exit 0
}

$payload = [ordered]@{
    required_status_checks = [ordered]@{
        strict   = $true
        # github.com 的 GitHub Actions App ID；其他来源的同名状态不能替代 CI。
        checks   = @(@{ context = "verify"; app_id = 15368 })
    }
    enforce_admins = $true
    required_pull_request_reviews = [ordered]@{
        dismiss_stale_reviews           = $true
        require_code_owner_reviews      = $false
        required_approving_review_count = $RequiredApprovals
    }
    restrictions        = $null
    allow_force_pushes  = $false
    allow_deletions     = $false
} | ConvertTo-Json -Depth 6

Write-Host "    正在向 repos/$Repo/branches/$Branch/protection 应用保护规则..." -ForegroundColor Cyan
$payload | & gh api -X PUT "repos/$Repo/branches/$Branch/protection" `
    -H "Accept: application/vnd.github+json" `
    --input -

if ($LASTEXITCODE -ne 0) {
    Write-Error "调用 gh api 设置分支保护失败。请确认当前账号拥有 $Repo 的 Admin 权限且分支 '$Branch' 已推送到远端。"
    exit 1
}

Write-Host "    GitHub 分支保护规则已生效 ($Repo@$Branch)：" -ForegroundColor Green
Write-Host "      - 必须通过 Pull Request 合并（至少 $RequiredApprovals 人 Approve，且新提交自动作废旧审批）" -ForegroundColor Green
Write-Host "      - 必须通过 CI 状态检查: verify" -ForegroundColor Green
Write-Host "      - 管理员同样受保护规则约束 (enforce_admins = true)" -ForegroundColor Green
Write-Host "      - 禁止强推 (allow_force_pushes = false) 与删除分支 (allow_deletions = false)" -ForegroundColor Green

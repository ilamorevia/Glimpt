#requires -Version 7.4
<#
.SYNOPSIS
    检查已签名的开发分支，推送到 Glimpt 并创建或复用 PR。不暂存、不提交、不删除分支。
.PARAMETER AutoMerge
    显式授权 GitHub 在必需检查通过后以 Merge Commit 合并。检查已通过时可能立即合并。
.PARAMETER Toolchain
    传给 check.ps1 的 rustup 工具链名，如 stable-gnu。留空使用当前工具链。
.PARAMETER Title
    新 PR 标题，默认取本分支首条提交的标题。不改写已有 PR。
.PARAMETER BodyFile
    新 PR 的 UTF-8 Markdown 正文路径，相对路径以仓库根目录为准。省略时根据提交和本地检查生成。
.EXAMPLE
    pwsh -File ./scripts/submit.ps1 -Toolchain stable-gnu -AutoMerge -WhatIf
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [switch]$AutoMerge,
    [string]$Toolchain = '',
    [string]$Title,
    [string]$BodyFile
)

$ErrorActionPreference = 'Stop'
# Git、gh 任一步失败都必须停止，不能把查询失败当成「还没有 PR」。
$PSNativeCommandUseErrorActionPreference = $true
$repo = 'github.com/ilamorevia/Glimpt'

function Assert-Checkout {
    if ((git branch --show-current) -cne $branch -or (git rev-parse HEAD) -cne $headOid -or
        (git status --porcelain=v1 --untracked-files=normal)) {
        throw '工作区不干净或分支、提交已变化。请先核对并签名提交本次改动。'
    }
    # Fork 的 push URL 可能与拉取地址不同；多个 push URL 会导致一次推送写入多个仓库。
    $urls = @(git remote get-url --push --all origin)
    if ($urls.Count -ne 1 -or $urls[0] -notmatch '^(git@github\.com:|https://github\.com/)ilamorevia/glimpt(\.git)?$') {
        throw 'origin 的推送目标必须且只能是 github.com/ilamorevia/Glimpt。'
    }
}

function Get-Submission {
    # 同一次读取确认 main 的实际保护、基准提交和同源 PR，避免 gh 自动选择 Fork 的上游。
    $query = @'
query($branch: String!) {
  repository(owner: "ilamorevia", name: "Glimpt") {
    autoMergeAllowed mergeCommitAllowed
    defaultBranchRef {
      name target { oid }
      branchProtectionRule {
        isAdminEnforced requiresApprovingReviews requiredApprovingReviewCount requiresStatusChecks requiresStrictStatusChecks
        requiredStatusChecks { context app { slug } }
      }
    }
    pullRequests(states: OPEN, headRefName: $branch, first: 100) {
      nodes { number url headRefName headRefOid baseRefName isCrossRepository isDraft autoMergeRequest { mergeMethod } }
    }
  }
}
'@
    $remote = gh api --hostname github.com graphql -f "query=$query" -f "branch=$branch" --jq .data.repository |
        ConvertFrom-Json
    $main = $remote.defaultBranchRef
    if ($main.name -cne 'main' -or !$main.target.oid) { throw '无法确认 Glimpt 的默认分支 main。' }
    $rule = $main.branchProtectionRule
    $verify = $rule.requiredStatusChecks | Where-Object { $_.context -ceq 'verify' -and $_.app.slug -ceq 'github-actions' }
    if ($AutoMerge -and !($remote.autoMergeAllowed -and $remote.mergeCommitAllowed -and $rule.isAdminEnforced -and
        $rule.requiresApprovingReviews -and $rule.requiredApprovingReviewCount -eq 0 -and
        $rule.requiresStatusChecks -and $rule.requiresStrictStatusChecks -and $verify)) {
        throw '请核对 Auto-merge、Merge Commit 和 main 的保护设置（必须 PR、0 人审批、Actions verify）。'
    }

    $prs = @($remote.pullRequests.nodes | Where-Object { !$_.isCrossRepository -and $_.headRefName -ceq $branch })
    $pr = $prs[0]
    if ($prs.Count -gt 1 -or ($pr -and ($pr.baseRefName -cne 'main' -or $pr.isDraft))) {
        throw '该分支存在多个 PR、非 main 目标或草稿，请先人工确认。'
    }
    # 已启用自动合并的 PR 推送后可能直接合并，不能把它当作单纯更新 PR。
    if ($pr.autoMergeRequest -and (!$AutoMerge -or $pr.autoMergeRequest.mergeMethod -cne 'MERGE')) {
        throw '已有 PR 的自动合并设置与本次授权不一致，已停止。'
    }
    return @{ Base = $main.target.oid; PR = $pr }
}

$previousEncoding = [Console]::OutputEncoding
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
    $branch = git branch --show-current
    if ($branch -cnotmatch '^dev/(feat|fix|perf|refactor|docs|test|style|build|ci|chore|revert)-[a-z0-9]+(-[a-z0-9]+)*$') {
        throw '只能从 dev/<类型>-<主题> 开发分支发起 PR。'
    }
    $headOid = git rev-parse HEAD
    Assert-Checkout
    $state = Get-Submission
    $base = $state.Base
    if ((git rev-parse refs/remotes/origin/main) -cne $base -or (git merge-base $base $headOid) -cne $base) {
        throw '请先获取并整合最新的 origin/main，再重新运行。'
    }
    if ($headOid -ceq $base) { throw '相对 main 没有新提交。' }
    $range = "$base..$headOid"
    git diff --check $range
    # G/U 均表示签名有效；U 仅表示本地信任级别未知。
    if (git log --format=%G? $range | Where-Object { $_ -cnotin 'G', 'U' }) {
        throw '开发分支中有未签名或签名无法验证的提交，请检查 git log --show-signature。'
    }
    & "$PSScriptRoot/check.ps1" -Toolchain $Toolchain

    if (!$state.PR) {
        $subjects = @(git log --reverse --format=%s $range)
        if (!$Title) { $Title = $subjects[0] }
        $body = if ($BodyFile) {
            Get-Content -LiteralPath $BodyFile -Raw -Encoding utf8
        } else {
            @"
## Summary

~~~text
main@$($base.Substring(0,7)) → $branch@$($headOid.Substring(0,7))
$($subjects -join "`n")
~~~

## Evidence

- **Before:** 基准为 main@$($base.Substring(0,7))。
- **After:** $($headOid.Substring(0,7)) 本地测试、Clippy、Release 构建与 EXE 信息核对通过。远端以 CI / verify 为准。

## Merge Danger

**Door:** two-way（可通过回退 PR 撤销代码变更）

**Blast Radius:** Glimpt（$(git diff --shortstat $range)）
"@
        }
        if ([string]::IsNullOrWhiteSpace($body)) { throw 'PR 正文不能为空。' }
    }

    $action = if ($AutoMerge) { '推送、创建或复用 PR，申请 Merge Commit 自动合并' } else { '推送、创建或复用 PR' }
    if (!$PSCmdlet.ShouldProcess("$repo $branch@$headOid → main", $action)) { return }
    # 构建或等待确认期间，原 PR 可能被关闭、更换目标或启用自动合并；写入前重新判定授权。
    $beforePush = Get-Submission
    if ($beforePush.Base -cne $base -or $beforePush.PR.number -ne $state.PR.number -or
        $beforePush.PR.headRefOid -cne $state.PR.headRefOid) {
        throw '检查期间远端 PR 或 main 发生变化，未推送。请核对后重试。'
    }
    Assert-Checkout
    # 只推送本次验证过的 SHA。禁止随推标签，避免意外触发发布工作流。
    git push --no-follow-tags origin "${headOid}:refs/heads/$branch"
    if (!$state.PR) {
        gh pr create --repo $repo --base main --head $branch --title $Title --body $body
    }

    $updated = Get-Submission
    $pr = $updated.PR
    if (!$pr -or $pr.headRefOid -cne $headOid -or $updated.Base -cne $base -or
        ($state.PR -and $state.PR.number -ne $pr.number)) {
        throw '远端 PR、提交或 main 已变化。请确认最新状态，再按需重试。'
    }
    Write-Host "PR：$($pr.url)"
    if ($AutoMerge -and !$pr.autoMergeRequest) {
        gh pr merge $pr.number --repo $repo --merge --auto --match-head-commit $headOid
    }
    if ($AutoMerge) { Write-Host '已请求自动合并。请核对 CI 和 PR 最终状态，确认 MERGED 后再清理分支。' }
} finally {
    Pop-Location
    [Console]::OutputEncoding = $previousEncoding
}

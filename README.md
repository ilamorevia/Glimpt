<div align="center">

<img src="assets/glimpt.gif" width="160" alt="Glimpt 软糖猫猫举起相机，取景并按下快门">

# Glimpt

**基于 Rust 与 Direct2D 打造的 Windows 原生极速截图、贴图、离线 OCR、滚动长截图与双语翻译工具**

![Version](https://img.shields.io/badge/Development-v0.1.0-0ea5e9?style=flat-square)
![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078d4?style=flat-square&logo=windows)
[![Built with](https://img.shields.io/badge/Built%20with-Rust%20%2B%20Direct2D-dea584?style=flat-square&logo=rust)](https://www.rust-lang.org/)
[![CI](https://github.com/ilamorevia/glimpt/actions/workflows/ci.yml/badge.svg)](https://github.com/ilamorevia/glimpt/actions/workflows/ci.yml)

</div>

---

## 开始使用

当前为开发版，尚未发布安装包。请先[从源码构建](#从源码构建)，再运行 `target\release\Glimpt.exe`。程序驻留在系统托盘，按 `F1` 截图、`F2` 截长图、`F3` 贴图。

- 普通截图和滚动长截图复制图片、保存到文件或直接新建贴图成功后，托盘猫猫播放一次约 400 毫秒的快门动画。取消、操作失败、取色、识别文字和从剪贴板贴图不会触发。
- 右键托盘 →「关于 Glimpt」，悬停在猫猫上可播放完整动画，也可以查看版本、打开项目仓库或反馈问题。

Glimpt 基于 [sunshineBoy-code 的 HG Prism](https://github.com/sunshineBoy-code/hg-prism) 二次开发，感谢原作者。两个程序使用独立的配置、单实例标识和开机启动项，不自动迁移旧配置。当前上游代码中未见明确的许可证文件，对外分发前需先确认授权。

---

## 核心特性

| 模块 | 能力亮点 |
| :--- | :--- |
| **极速捕获与色彩** | 基于 DXGI Desktop Duplication 持久缓存与自动降级机制，原生兼容 **HDR 10-bit（R10G10B10A2 / F16）** 与多显示器混合 DPI，按下热键毫秒级定格画面。 |
| **智能窗口识别** | 自动枚举桌面顶层与子窗口边界，鼠标悬停即可高亮吸附目标窗口或控件区域，支持自由拖拽微调选区。 |
| **像素放大镜取色** | 选区与悬停时实时显示高倍率像素放大镜，支持 HEX / RGB 颜色值读取，一键 `C` 键复制当前像素色值。 |
| **矢量标注引擎** | 内置矩形、椭圆、箭头、直线、画笔、**荧光笔**、马赛克、序号与文字工具；按住 `Shift` 绘制正圆/正方形/水平垂直线；文字工具原生支持**中文 IME 候选框实时跟随**。 |
| **独立 Direct2D 贴图** | 独立硬件加速桌面置顶窗口，支持截图贴图与**剪贴板纯文本便签**；支持滚轮缩放、透明度调节、**缩略图折叠/展开**以及**鼠标穿透（Click-Through）**，不遮挡底层操作。 |
| **WinRT 离线 OCR** | 直接调用 Windows 内置 WinRT `Windows.Media.Ocr` 引擎，纯本地离线高精度识别中英文与多语言文字，零云端延迟、保护隐私。 |
| **双语划屏翻译** | 内置 WinHTTP 免 Key 中英双语翻译通道，开箱即用；同时支持配置 **OpenAI 兼容自定义 API**（兼容 DeepSeek、硅基流动、本地 Ollama 等）获得更高质量翻译。 |
| **手动长截图** | 手动向上或向下滚动，实时预览拼接结果。滚过头可以回滚缩短，固定顶栏和底栏各保留一次。 |
| **图形化快捷键设置** | 托盘右键菜单内置原生**快捷键设置**窗口，点击输入框直接按下组合键即可录制，支持全部 12 项全局与选区快捷键自定义、冲突检测、一键恢复默认与保存即热重载。 |
| **轻量驻留与维护** | 支持开机自启、快捷键设置和 TOML 配置重载。开发版默认不配置更新源，也不在启动时检查更新。 |

---

## 快捷键一览

### 全局热键（可在托盘菜单「快捷键设置」或配置文件中自定义）

| 快捷键 | 功能说明 |
| :--- | :--- |
| `F1` | 启动区域截图 / 窗口智能捕获 |
| `F2` | 框选区域后手动滚动，按起点与最终停留位置生成长图 |
| `F3` | 在鼠标位置贴出最近一次成功的普通截图或长截图；还没有截图时，贴出剪贴板图片或将文字显示为便签 |

`F3` 可以反复贴出同一张截图。Glimpt 只在内存中保留本次运行最近一次成功复制、保存或直接贴出的截图，取消截图、输出失败和更改剪贴板均不会替换它。要直接使用当前剪贴板，右键托盘选择「剪贴板贴图」。

### 截图选区与标注快捷键（默认键位，均可在「快捷键设置」中自定义）

| 快捷键 | 功能说明 |
| :--- | :--- |
| `O` | 对当前选区执行 WinRT 离线 OCR，在结果窗口查看或复制文字 |
| `T` | 对当前选区执行 OCR + 双语翻译（结果弹窗/复制） |
| `L` | 从当前选区发起滚动长截图 |
| `C` | 复制放大镜当前焦点像素的 HEX 色值 |
| `Shift`（按住） | 约束矩形为正方形、椭圆为正圆、直线/箭头为 45° 步进对齐 |
| `Ctrl + Z` / `Ctrl + Y` | 撤销 / 重做上一步矢量标注 |
| `Ctrl + C` / `Enter` | 将当前选区（含标注）复制到剪贴板并退出截图 |
| `Ctrl + S` | 另存为 PNG / JPEG 图片（默认命名 `Glimpt_YYYYMMDD_HHMMSS.png`） |
| `Ctrl + T` | 将当前选区直接固定为桌面贴图窗口 |
| `Esc` / 右键 | 取消当前工具或退出截图模式 |

### 手动长截图

按 `F2`，或在普通截图的选区按 `L`、点击长截图按钮，也可以从托盘进入。请在同一窗口内框选可滚动的内容。用鼠标滚轮、触控板、滚动条或键盘上下移动页面，Glimpt 不会自动翻页。停下甚至滚到底都不会自动结束。

例如开始看到第 11～20 行，滚到 31～40 行，回退到 21～30 行，最后停在 26～35 行，输出第 **11～35 行**。也可以向上滚过起点；回到起点只保留一屏。

旁边的猫猫预览会显示整张长图、当前视区和像素尺寸，点击可收起或展开。空间不足时预览会缩小或隐藏。较早的 Windows 10 无法从抓图中排除工具栏，请在选区外预留工具栏空间。

| 边框 | 操作 |
| :--- | :--- |
| 青蓝 / 短暂绿色 | 正常采集 / 已恢复。用 `Enter` 或 `Ctrl+C` 复制、`Ctrl+S` 保存、`Ctrl+T` 贴图，`Esc` 放弃本次。方向键、PageUp/Down、Space 仍由原窗口处理。 |
| 橙色 · 未能拼接 | 回滚至与预览末屏有重叠的位置，再慢慢滚动。此时输出会先询问是否仅保留拼接成功的部分。 |
| 橙色 · 已达上限 | 成图最高 16,384 px，原始像素最多 256 MiB，先到者为准。仍可输出或回滚缩短，往返不累计帧数。 |
| 灰色 | 请切回原窗口，恢复原位置和大小并移开遮挡物。切到其他应用时暂停采集，不占用长截图命令键。 |

输出时请稍停，让末帧稳定。取消另存为或输出失败会保留预览，可以继续滚动或换一种输出方式。长图直接贴出或通过 `F3` 重贴时，初始显示高度不超过当前工作区的 85%；滚轮可以缩放，复制和保存仍使用原始分辨率。

### 桌面贴图窗口（Pin）快捷键与交互

| 操作 / 快捷键 | 功能说明 |
| :--- | :--- |
| 左键拖动 | 移动贴图窗口位置 |
| 鼠标滚轮 | 等比缩放贴图尺寸 |
| `Ctrl + 滚轮` | 调节贴图窗口透明度 |
| 双击左键 | 切换**缩略图折叠 / 展开**状态 |
| `Alt + X` / 右键菜单 | 切换**鼠标穿透**模式（可穿透点击下层窗口） |
| `Ctrl + C` / `Ctrl + S` | 复制贴图内容 / 保存贴图到本地文件 |
| `Esc` / 中键点击 | 关闭当前贴图窗口 |

---

## 配置说明

配置文件位于 `%APPDATA%\Glimpt\config.toml`，首次运行自动生成。托盘菜单的「快捷键设置」可以修改全部 12 项快捷键，保存即生效。也可用「打开配置文件」手动编辑，保存后从托盘重新加载配置。缺省字段使用默认值。

旧版 Glimpt 若仍使用完整的三组默认组合键，启动新版后会自动使用 `F1` / `F2` / `F3`，不会改写原文件。已有自定义键位会保留。需要继续用旧组合键时，可在新版「快捷键设置」里重新指定并保存。

手动长截图不再使用旧版的 `scroll_max_frames` 和 `scroll_delay_ms`。已有配置中的这两项可以保留，新配置不再生成它们。

```toml
# 全局热键（支持 Ctrl / Alt / Shift / Win 组合，如 "Ctrl+Shift+A"）
capture_hotkey = "F1"
scroll_hotkey = "F2"
pin_hotkey = "F3"

# 保存与标注默认参数
default_save_format = "png"   # 可选 "png" 或 "jpeg"
jpeg_quality = 92
default_color = "#FF3B30"
default_stroke_width = 3.0
default_font_size = 18.0
mosaic_block_size = 10

# 贴图缩放与透明度步进
pin_zoom_step = 0.1
pin_opacity_step = 0.1

# WinRT 离线 OCR（"auto" 自动跟随系统语言，或指定如 "zh-Hans-CN"、"en-US"）
ocr_language = "auto"

# 双语翻译配置
# translate_api_url 留空时自动使用内置 WinHTTP 免 Key 翻译通道
translate_target_lang = "auto"   # "auto"（中英互译）、"zh"、"en" 等
translate_api_url = ""           # 例如 "https://api.openai.com/v1/chat/completions"
translate_api_key = ""           # 自定义 OpenAI 兼容 API Key

# 开发阶段保持为空。仅在确认发布来源可信时配置更新源。
update_repo = ""
update_manifest_url = ""
auto_check_updates = false
```

---

## 从源码构建

### 环境要求

- Windows 10 / 11 (x64)
- [Rust 工具链](https://rustup.rs/)（当前稳定版，CI 使用 `x86_64-pc-windows-msvc`）
- Visual Studio C++ Build Tools（包含 Windows 10/11 SDK）

### 构建与验证

```powershell
# 克隆仓库
git clone https://github.com/ilamorevia/glimpt.git
cd glimpt

# 运行单元测试
cargo test --locked

# 运行 Clippy 静态检查（零警告要求）
cargo clippy --locked --all-targets -- -D warnings

# 编译本地优化版本（不会发布）
cargo build --release --locked
.\target\release\Glimpt.exe
```

---

## 开发与持续集成

从最新 `main` 建立 `dev/<类型>-<主题>` 分支，例如 `dev/fix-pin-position`。面向 `main` 的 PR 和 `main` 上的推送都会运行 [CI / verify](.github/workflows/ci.yml)，与本地复用 [check.ps1](scripts/check.ps1)。本仓库的 `main` 要求 PR 跟上最新基线并通过 GitHub Actions 的 `verify`，无需他人审批，管理员同样受限。

使用 PowerShell 7.4+，在仓库根目录执行。CI 使用默认 MSVC 工具链；本机若使用 Windows GNU 工具链，可给两个脚本加 `-Toolchain stable-gnu`。

```powershell
# 每个新克隆执行一次，阻止在 main 提交或直接推送、删除远端 main
git config --local core.hooksPath .githooks

# 运行测试、Clippy、Release 构建和 Windows 文件信息校验
./scripts/check.ps1
```

[submit.ps1](scripts/submit.ps1) 面向 `ilamorevia/Glimpt` 维护者，需安装并登录 GitHub CLI。按[提交规范](AGENTS.md)完成本地 GPG 签名提交并保持工作区干净后，按需选一条命令：

```powershell
./scripts/submit.ps1 -AutoMerge -WhatIf  # 运行检查并预览，不推送或写入 GitHub
./scripts/submit.ps1                     # 推送并创建或复用 PR，不合并
./scripts/submit.ps1 -AutoMerge          # 同上，并在满足保护条件时以 Merge Commit 合并
```

脚本不自动暂存文件、打标签或删除分支。可用 `-Title` 和 `-BodyFile` 指定新 PR 的标题与 Markdown 正文。已启用自动合并时，后续推送也可能触发合并；请以 GitHub 的 `MERGED` 状态为准。

- [`scripts/protect-main.ps1`](scripts/protect-main.ps1) 会通过 GitHub CLI **修改远端分支保护**。普通开发不需要执行；只有显式传入 `-EnableLocalHooks` 才会同时启用本地钩子。
- [Windows package check](.github/workflows/release.yml) 仅支持手动触发，在临时构建环境生成 `Glimpt.exe` 和 `Glimpt.exe.sha256` 并检查格式。不会上传安装包、创建 Release，推送标签也不会触发发布。

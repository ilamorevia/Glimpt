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

当前为开发版，尚未发布安装包。可以[从源码构建](#从源码构建)或[制作便携包](#制作便携包)。程序驻留在系统托盘，按 `F1` 截图、`F2` 截长图、`F3` 贴图。

- 普通截图和滚动长截图复制图片、保存到文件或直接新建贴图成功后，托盘猫猫播放一次约 400 毫秒的快门动画。取消、操作失败、取色、识别文字和从剪贴板贴图不会触发。
- 左键托盘图标截图。右键 →「设置中心…」调整快捷键、截图、贴图、文字识别和翻译；「关于 Glimpt」直接打开设置中心的关于页。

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
| **原生设置中心** | 使用 Windows 原生标题栏和窗口按钮，设置页由 Direct2D 与系统字体绘制，支持跟随系统、浅色和深色外观。12 项快捷键可录制、检测冲突并在保存后立即生效。 |
| **便携运行** | 便携版只需要同一目录下的 `Glimpt.exe` 与 `config.toml`，支持从设置中心打开或重新加载配置。默认不配置更新源，也不在启动时检查更新。 |

---

## 快捷键一览

### 全局热键（在「设置中心 → 快捷键」或配置文件中自定义）

| 快捷键 | 功能说明 |
| :--- | :--- |
| `F1` | 启动区域截图 / 窗口智能捕获 |
| `F2` | 框选区域后手动滚动，按起点与最终停留位置生成长图 |
| `F3` | 在鼠标位置贴出最近一次成功的普通截图或长截图；还没有截图时，贴出剪贴板图片或将文字显示为便签 |

`F3` 可以反复贴出同一张截图。Glimpt 只在内存中保留本次运行最近一次成功复制、保存或直接贴出的截图，取消截图、输出失败和更改剪贴板均不会替换它。要直接使用当前剪贴板，右键托盘选择「剪贴板贴图」。

### 截图选区与标注快捷键（默认键位）

| 快捷键 | 功能说明 |
| :--- | :--- |
| `O` | 对当前选区执行 WinRT 离线 OCR，在结果窗口查看或复制文字 |
| `T` | 对当前选区执行 OCR + 双语翻译（结果弹窗/复制） |
| `L` | 从当前选区发起滚动长截图 |
| `C` | `F1` 或 `F2` 框选时直接复制放大镜当前色值，无需先确认选区。成功后退出截图并短暂提示，失败可原地重试。文字标注输入时不触发 |
| `Shift`（轻按） | 在放大镜中切换 HEX / RGB，复制内容与显示一致，例如 `#F5F5F7` 或 `245, 245, 247` |
| `Shift`（绘图时按住） | 约束矩形为正方形、椭圆为正圆、直线/箭头为 45° 步进对齐 |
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
| `Shift + 双击左键` | 折叠为缩略图；双击缩略图展开 |
| 右键菜单 | 切换**鼠标穿透**模式（可穿透点击下层窗口） |
| `Ctrl + C` / `Ctrl + S` | 复制贴图内容 / 保存贴图到本地文件 |
| `Esc` / 双击已展开的贴图 | 关闭当前贴图窗口 |

---

## 设置中心

右键托盘 →「设置中心…」。窗口可以调整大小，重复打开会回到同一窗口。切换页面不会丢失草稿；截图期间设置窗口暂时隐藏，结束或取消后恢复。

| 页面 | 可调整内容和生效时间 |
| :--- | :--- |
| 通用 | 跟随系统、浅色或深色，预览仅影响设置窗口。开机自启、启动时检查更新、当前配置路径、打开及重新加载配置、恢复全部默认。 |
| 快捷键 | 点击键帽录制 3 个全局热键和 9 个选区与功能键。录制时暂停本程序的全局热键，`Esc` 取消，`Backspace` / `Delete` 恢复该项默认。新键注册失败时保留原键位和文件。 |
| 截图与保存 | 下次保存使用 PNG 或 JPEG；JPEG 质量 1～100，默认 92，选择 PNG 时保留该值。 |
| 标注工具 | RGB / RGBA 颜色、线宽、字号、马赛克块大小与效果预览，下次截图生效。 |
| 桌面贴图 | 缩放和透明度的滚轮步长均可设为 2%～50%。保存后已打开的贴图也使用新步长，图片、位置、缩放及透明度不变。 |
| 文字识别 | 自动选择或指定已安装的 Windows OCR 语言。缺少语言包时可以打开系统语言设置；识别时尝试使用系统可用语言。 |
| 翻译服务 | 目标语言支持自动、简中、英、日、韩。选择内置或自定义服务，保存后下次请求生效，不中断当前任务。 |
| 关于 Glimpt | 悬停猫猫可播放动画，查看版本、原作者致谢，打开项目仓库或反馈问题。 |

点击「保存」或按 `Ctrl+S` 校验并保存所有页面。关闭有修改的窗口时可以保存、放弃修改或继续编辑。「恢复本页默认」与「恢复全部默认」只改草稿，不清除 API Key，也不改变开机自启。

### 配置文件在哪里

| 运行方式 | 唯一读写位置 |
| :--- | :--- |
| 开发构建（普通 Debug / Release） | 编译时的项目根目录 `config.toml`，不在 `target` 下。 |
| 便携构建（`--features portable`） | 运行中的 `Glimpt.exe` 同目录下的 `config.toml`。移动时请一起移动两个文件。 |

两种构建都不依赖启动时的工作目录，不会查找或回退到 AppData。文件缺失时按[默认模板](config.example.toml)创建，缺项自动补齐。手动编辑后，在「通用」中重新加载。文件损坏、只读或已被其他程序修改时，不会强行覆盖，请先处理提示的问题。

新版使用 `config_version = 2`，配置依次分为 `[general]`、`[hotkeys.global]`、`[hotkeys.overlay]`、`[capture]`、`[annotation]`、`[pin]`、`[ocr]`、`[translation]`、`[update]`。旧版平铺配置会转换为分组格式，保留注释、未知字段和自定义键位。仅未标记且仍为三组旧默认键时改用 `F1` / `F2` / `F3`。`scroll_max_frames` 和 `scroll_delay_ms` 不再生效，新配置不生成它们。

开发机沿用旧 Glimpt 的 `%APPDATA%\Glimpt\config.toml` 时，请先退出 Glimpt，再从项目根目录运行 `./scripts/migrate-config.ps1 -Toolchain stable-gnu`（默认 MSVC 可省略工具链参数）。[迁移脚本](scripts/migrate-config.ps1)只在目标不存在或与默认模板完全一致时执行，回读验证成功后将旧文件移到回收站。可先加 `-WhatIf` 预检。发生冲突或校验失败时请保留两份文件，手动比对。

便携版不执行该脚本。沿用旧配置时，退出旧程序，先备份文件，再把旧配置复制到 EXE 同目录且不要覆盖个人配置。启动新版核对后才可回收旧文件。以上操作均不涉及 HG Prism 的配置。

### 隐私、自启与更新

- OCR 在本地完成；翻译会将原文发给所选服务。默认 `provider = "builtin"` 使用内置联网服务；`"custom"` 使用指定的 OpenAI 兼容地址（例如 `https://api.openai.com/v1/chat/completions`），模型默认 `gpt-4o-mini`。请使用可信服务并优先使用 HTTPS。自定义请求失败不会转交给公共通道，打开或保存设置不发送测试请求。
- API Key 可留空，填写后**以明文存放在 `config.toml`**。界面默认遮罩，可主动查看或清除。不要分享、提交或打包个人配置，分享默认值时使用 `config.example.toml`。
- 开机自启是唯一的注册表设置，状态取自当前用户的 Windows 启动项。只有主动修改并保存时才写入或移除。移动 EXE 后可从「通用」核对或修复旧路径。
- 在 `[update]` 中手动指定可信的 `repo`（`owner/repo`）或 `manifest_url`（HTTPS）后才能开启启动检查，下次启动生效。默认没有更新源。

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

# 编译开发用 Release，仍然读写项目根目录的 config.toml
cargo build --release --locked
.\target\release\Glimpt.exe
```

### 制作便携包

使用 PowerShell 7.4+，在仓库根目录执行：

```powershell
./scripts/package.ps1
# 本机若使用 Windows GNU 工具链，改用 ./scripts/package.ps1 -Toolchain stable-gnu
```

[打包脚本](scripts/package.ps1)运行便携版测试与 Clippy，将 Release 单独构建到 `target/portable`，校验 Windows x64 文件信息、5 MiB 的 EXE 上限和模板默认值。`dist/Glimpt/` 与版本化 ZIP（例如 `dist/Glimpt-windows-x64-v0.1.0.zip`）中均只有 `Glimpt.exe` 和来自 `config.example.toml` 的 `config.toml`。EXE 和 ZIP 各自的 `.sha256` 文件位于 `dist/`，不在包里。

首次使用请解压两文件到同一可写目录；不要把 `dist/` 当作个人运行目录。脚本仅更新校验通过的旧产物，发现个人配置或额外文件时会中止。**升级时退出程序，只替换 `Glimpt.exe`，保留个人 `config.toml`**。内置更新器也只替换 EXE；GitHub 更新源应提供独立的 `Glimpt.exe` 和可选的 `Glimpt.exe.sha256`，不能仅提供 ZIP。

---

## 开发与持续集成

从最新 `main` 建立 `dev/<类型>-<主题>` 分支，例如 `dev/fix-pin-position`。面向 `main` 的 PR 和 `main` 上的推送都会运行 [CI / verify](.github/workflows/ci.yml)，与本地复用 [check.ps1](scripts/check.ps1)。本仓库的 `main` 要求 PR 跟上最新基线并通过 GitHub Actions 的 `verify`，无需他人审批，管理员同样受限。

使用 PowerShell 7.4+，在仓库根目录执行。CI 使用默认 MSVC 工具链；本机若使用 Windows GNU 工具链，可给检查、打包和提交脚本加 `-Toolchain stable-gnu`。

```powershell
# 每个新克隆执行一次，阻止在 main 提交或直接推送、删除远端 main
git config --local core.hooksPath .githooks

# 运行测试、Clippy、Release 构建、Windows 文件信息与 5 MiB 大小校验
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
- [Windows package check](.github/workflows/release.yml) 仅支持手动触发，在临时构建环境调用同一个打包脚本，验证便携目录、ZIP 及 SHA-256 校验文件。不会上传产物、创建 Release，推送标签也不会触发发布。

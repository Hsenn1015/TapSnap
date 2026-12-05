# TapSnap for Windows

Windows 原生 Rust 预览版的安装包、可选 OCR 组件和构建方法见 [Rust 版说明](native/README.md)。

Windows 版和 macOS 版同仓库维护。Windows 使用独立的 C# / WPF 解决方案 `TapSnap.Windows.slnx`。Windows x64 原生回归覆盖框选后选择标注工具、录屏裁剪，以及 GIF 和 MP4 的剪贴板输出。

设置、截图工具条、编辑器及浮动面板沿用 macOS 版的布局和配色。「设置 → 通用 → 深色界面」可以切换主题；新安装默认深色，已有设置会保留。

## 运行与构建

建议在 Windows 11 上使用。GitHub 构建的 ZIP 自带 .NET 运行时。Intel 或 AMD 电脑选择 `windows-x64`，Windows on Arm 电脑选择 `windows-arm64`。完整解压后运行 `TapSnap.exe`，双击系统托盘图标进入框选，右键可查看其他功能。安装 .NET 10 SDK 后，也可在仓库根目录构建和运行。

使用 EXE 安装包时，按电脑架构选择 x64 或 ARM64。安装包带有 .NET 运行时，安装完成后可从开始菜单打开 TapSnap，也可以在「设置 → 应用」卸载。截图设置和历史资料保存在当前用户的 TapSnap 数据目录。

```powershell
dotnet build windows/TapSnap.Windows.slnx -c Release
dotnet run --project windows/TapSnap.Windows -c Release

dotnet publish windows/TapSnap.Windows -c Release -r win-x64 --self-contained true -o windows/publish/win-x64
dotnet publish windows/TapSnap.Windows -c Release -r win-arm64 --self-contained true -o windows/publish/win-arm64
```

如需无需安装 .NET 的单文件 EXE：

```powershell
dotnet publish windows/TapSnap.Windows -c Release -r win-x64 --self-contained true -p:PublishSingleFile=true -p:IncludeAllContentForSelfExtract=true -p:EnableCompressionInSingleFile=true -p:DebugType=None -o windows/publish/single-win-x64
```

ARM64 版使用 `win-arm64`，并输出到单独目录。

## 功能对照和验收

| 功能 | Windows 上优先核对 |
| --- | --- |
| 截图和快捷键 | 在其他应用按 `Ctrl+1` 后，到任一显示器立即拖动。检查不同缩放、负坐标、首次按下、移动及八个缩放控制点、HEX 取色、双击和回车确认。录制同一快捷键、实测普通冲突提示及可选的优先响应。 |
| 选区和编辑 | 框选后直接点箭头、画笔或其他工具即可开始标注。勾选或按 `Ctrl+C` 复制，按回车进入编辑器。窄屏可在「更多」中找齐工具。单屏选区可直接转长截图或录屏。 |
| 长截图 | 分别试手动、自动滚动和暂停。无法自动识别时在原选区框出正文。检查固定区域只出现一次、其下留白、正文连续；完成后在独立预览中切换适合宽度与原始像素，再贴图、复制或保存 PNG。 |
| 录屏预览和标注 | 点击缩略图定位，拖动时间轴两端裁剪，或输入起止秒数。左右方向键逐帧预览。在画面上添加箭头、方框、椭圆、直线、画笔、高亮、文字或打码。拖动标注的时间条或修改秒数可调整时段，「仅此帧」可将标注限定到当前帧。打码默认覆盖整段录屏。 |
| 录屏导出 | 按 `Ctrl+C` 复制当前片段的 MP4，点「复制 GIF」复制动图。旁边的下拉菜单可保存 GIF、调整帧率和最长边。复制和保存都会合成当前时段的标注。 |
| 贴图和历史 | 贴图支持拖动、缩放、分组和恢复会话。打开剪贴板历史，直接点「全部」「图片」或「文字」即可切换，图片记录旁的「编辑」可打开标注工具。 |
| OCR、隐私和识别 | 本地识别后可移动/缩放/删除打码，同一套打码样式可从马赛克入口使用。修改规则后重启检查保存。分别试中英文 OCR、条码、表格 CSV、翻译、公式，以及明确选择发送的文字和视觉 AI 补查。 |
| 桌面入口及导出 | 托盘、桌面工具栏、悬浮球、开机启动和使用指南；试 PNG、JPEG、WebP、AVIF 和系统支持时的 HEIC 导出。 |

区域截图默认 `Ctrl+1`，长截图和录屏分别是 `Ctrl+Shift+L`、`Ctrl+Shift+R`。如果遇到普通快捷键冲突，可在「设置 → 快捷键」启用优先响应，Windows 保留组合仍由系统处理。录屏首选 Windows Graphics Capture，不可用时使用桌面抓屏。录制过程使用本地临时文件，首次打开预览时会准备有声视频。

普通框选的底栏可在「设置 → 截图 → 框选工具栏」自定义。在预览中核对顺序后保存，收起或放不下的工具可从「更多」使用，勾选用于复制。框选后或标注完成后，默认按 `Shift+P` 贴图。底栏的 `−` 和 `+` 用于缩放画布，按住 `Ctrl` 滚动可围绕指针缩放，点击百分比恢复适合窗口。在「设置 → 快捷键 → 框选与编辑」可录制贴图、缩放和各标注工具的键位。

文字识别结果左侧显示可缩放的原图，右侧可按段、按原图行或按 Markdown 阅读。按 `Ctrl+F` 搜索文字，点每段或每行旁的定位图标可滚到原图对应位置。Markdown 支持预览和编辑源码，顶部复制按钮读取当前模式的完整内容。

## 可选本机组件

- GitHub 发布包（x64 与 ARM64）默认内置 PP-OCRv5 本机高精度离线文字识别模型（基于 RapidOcrNet + ONNX Runtime），支持简体/繁体中文、英文、数字及暗色界面截图，首次识别按需加载、空闲自动释放内存；同时保留 Windows 系统原生 OCR 与 Tesseract（tessdata_fast 4.1.0）作为后备引擎，可在「识别设置」切换。本地源码开发构建若需安装中文高精度模型，可运行 `windows/TapSnap.Windows/Recognition/Install-RapidOcrModels.ps1` 或在「识别设置」一键下载（带 SHA-256 校验）。
- 在「本机翻译设置」可独立配置和试译本机 OpenAI 兼容模型。隐私补查支持本机或远程模型，远程模式先提示并过滤文字规则命中的内容。API Key 按服务地址通过 Windows DPAPI 保存在当前用户目录。
- 本地公式识别需 Python 3.12、WebView2 Runtime，并运行产物目录中的 `Recognition\Install-Formula.ps1` 安装和校验模型。模型安装后在本机识别。
- HEIC 导出需要 Windows HEIF 图像扩展和支持编码的 HEVC 编解码器。WebP、AVIF 随包提供编码支持。

## 自动回归

以下测试使用合成素材，可在 Windows 或装有 .NET 10 SDK 的 macOS 上执行。它们检查像素拼接、识别规则和图片编码，不启动 Windows 界面：

```powershell
dotnet run --project windows/Tests/SelectionTests -c Release
dotnet run --project windows/Tests/LongShotTests -c Release
dotnet run --project windows/Tests/PrivacyTests -c Release
dotnet run --project windows/Tests/ImageFormatTests -c Release
```

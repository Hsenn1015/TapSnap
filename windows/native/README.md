# TapSnap Windows 原生版（Rust）

TapSnap Windows 正式版采用纯原生 Rust 实现，基于 Win32、Direct2D / DirectWrite、DWM、Windows Graphics Capture、Windows Imaging Component、UI Automation 和 Media Foundation。基础包静态链接 Visual C++ 运行库（约 2.4 MB，零外部运行库依赖）。Windows 11 的 Intel / AMD 电脑选择 x64，ARM 电脑选择 arm64。

## 安装和使用

从 [GitHub Releases](https://github.com/Hsenn1015/TapSnap/releases/latest)（或分支 CI 的 [Windows Rust 构建记录](https://github.com/Hsenn1015/TapSnap/actions/workflows/windows-native.yml?query=branch%3Acodex%2Fwindows-rust-native)）下载对应架构的安装包 `Setup.exe` 或便携 `.zip`。

开始菜单和卸载列表中的名称是 **TapSnap**。从旧版 C# / WPF 安装覆盖升级时，安装程序会自动清理旧版 `.NET` 残留文件并保留用户设置、剪贴板历史、贴图会话及手动安装的离线 OCR 组件。

默认按 **Ctrl+1** 框选截图，按 **A** 画箭头，按 **Enter** 确认，按 **Esc** 取消。从系统托盘右键菜单可打开 **设置中心**、图片编辑器、管理贴图、长截图、录屏、修改快捷键以及识别和翻译设置。屏幕上与选区有关的坐标使用物理像素。

托盘中的「编辑最近截图」可在本次运行中继续修改上次截图的标注。编辑器的「更多」菜单支持按宽度、高度或最长边导出，也可以横向或纵向拼接两张图片。要调整框选按钮顺序或编辑快捷键，打开托盘的「框选工具栏设置」或「快捷键设置」。

## 可选高精度 OCR 组件

基础包支持 Windows 系统 OCR、二维码和条码、表格识别，并可调用已安装的 Tesseract。Windows OCR 受系统版本、语言包和桌面应用支持情况影响。高精度 OCR（PP-OCRv5）模型和 ONNX Runtime 采用按需独立组件，以保持基础安装包 ~2 MB 的极致轻量。

### 应用内一键安装（推荐）

右键系统托盘图标 → **识别与隐私设置** → 点击 **「一键安装高精度 OCR 组件…」**，应用会自动下载并校验与当前架构一致的 PP-OCRv5 Mobile 组件包到 `%LOCALAPPDATA%\TapSnap\Components\RapidOCR`。安装完成后，还可在同一菜单中按需下载 **「极致精度模型（PP-OCRv5 Server）」** 以进一步提升小字号代码、深色模式和复杂排版的识别率。组件进程采用短时常驻模式（空闲 3 分钟自动退出释放内存），并内置小图 2× 超分、透明图自动铺底、行聚类排序和词级坐标输出。

### 离线手动安装

也可以从 [Windows Rust 构建记录](https://github.com/Hsenn1015/TapSnap/actions/workflows/windows-native.yml?query=branch%3Acodex%2Fwindows-rust-native) 下载 `TapSnap-Rust-OCR-windows-*`，选择与应用相同的架构。解开外层和内层 ZIP，将内层的 `Components` 文件夹放在 `TapSnap.exe` 同级，或放入 `%LOCALAPPDATA%\TapSnap\`。该组件需要同架构的 Visual C++ v14 运行库，详见 [组件说明](rapid-ocr/README.md)。

公式识别沿用本机 pix2tex 模型。装好 Python 3.12 后运行基础包里的 `Recognition/Install-Formula.ps1` 可以准备模型。选择 Tesseract 时，从 PATH 或环境变量 `TAPSNAP_TESSERACT` 指定的绝对路径查找可执行文件。

## 在 Windows 构建和验证

安装 Rust 的 stable MSVC 工具链、Visual Studio C++ 构建工具和 Windows SDK。制作安装包还需要 NSIS。在本目录使用 PowerShell 执行以下命令。ARM64 主机把目标改为 `aarch64-pc-windows-msvc`，打包参数改为 `arm64`。

```powershell
$target = 'x86_64-pc-windows-msvc'
cargo +stable test --locked --target $target -- --test-threads=1
cargo +stable build --locked --release --target $target
$exe = (Resolve-Path "target/$target/release/TapSnap.exe").Path
./verify-desktop.ps1 -Executable $exe
./package.ps1 -Executable $exe -Architecture x64 -Output ./dist
```

桌面回归会显示测试窗口并使用系统剪贴板，适合在独立的测试用户会话中运行。CI 在两个原生架构上分别测试截图导出、录屏裁剪、可选模型和安装卸载。组合包测试会从已安装的组件识别一张中英文测试图；当托管 ARM64 桌面无法显示输入位图时，通过应用的剪贴板贴图入口验证识别及复制。混合 DPI 双显示器、真实麦克风与系统声音仍需要在相应硬件上验收。

# TapSnap for Windows

Windows 版现已全面转向 **纯原生 Rust** 实现（位于 [windows/native](native/)），基于 Win32、Direct2D / DirectWrite、DWM、Windows Graphics Capture、WIC、UI Automation 与 Media Foundation 构建。主程序静态链接 CRT，**默认内置离线高精度 PP-OCRv5 OCR 引擎**，无需安装 .NET 运行库即可在标准 Windows 11 电脑上开箱即用。

> 历史 C# / WPF 工程（`windows/TapSnap.Windows`）已归档为只读参考，不再作为正式构建与发版入口。从旧版 C#/.NET 安装包覆盖升级时，安装程序会自动清理旧 `.NET` 残留文件并保留用户配置、历史记录与手动下载的 Server 极致精度模型。

## 安装与运行

建议在 Windows 11 上使用。前往 [GitHub Releases](https://github.com/Hsenn1015/TapSnap/releases/latest) 按电脑架构下载：

- **Intel / AMD 电脑**：`TapSnap-*-windows-x64-Setup.exe`（安装向导）或 `TapSnap-*-windows-x64.zip`（便携版）
- **Windows on Arm 电脑**：`TapSnap-*-windows-arm64-Setup.exe` 或 `TapSnap-*-windows-arm64.zip`

安装完成后从开始菜单打开 TapSnap（或在便携版目录运行 `TapSnap.exe`），双击系统托盘图标进入框选，右键可打开 **设置中心**、图片编辑器、贴图管理、长截图、录屏与识别设置。所有设置、剪贴板历史、贴图会话和可选组件均保存在 `%LOCALAPPDATA%\TapSnap`。

## 核心能力

- **Direct2D / DirectWrite 现代界面与设置中心**：支持 Windows 11 系统深/浅色自适应、圆角窗口与独立双缓冲设置中心（通用与启动 / 截图与标注 / OCR 与高精度模型 / 快捷键 / 高级）；框选悬浮工具栏、抗锯齿矢量箭头/画笔/高亮/序号/文字水印均由 Direct2D 硬件加速渲染。
- **高精度离线 OCR（默认内置，开箱即用）**：安装包与便携版默认内置 **PP-OCRv5 Mobile 离线引擎与模型**，同时支持 Windows 系统 OCR、二维码/条码、表格识别及 Tesseract；在 **设置中心 → OCR 与高精度模型** 或托盘 **识别与隐私设置** 中还可按需一键升级 **PP-OCRv5 Server 极致精度模型**。内置 2× 小图超分、透明图自动铺底、深色模式自适应、视觉行聚类排序、精确词级坐标（保障表格 CSV 与隐私打码精准命中）及短时常驻 Worker（空闲 3 分钟自动释放内存）。
- **纵向 & 横向滚动长截图**：支持 4× 金字塔 NCC 帧对齐、固定顶栏/侧边栏去重、UIA `ScrollPattern` 智能滚动视口检测与自动滚动、3 档滚动速度（慢速 / 标准 / 快速）及实时 Direct2D 拼接缩略图预览。
- **录屏、贴图、侧边画廊与剪贴板历史**：支持 WGC 硬件抓屏录屏、首尾裁剪与时段标注、MP4 / GIF 导出、图片贴图与会话恢复、历史检索与侧边画廊缩略图、离线 LaTeX 公式识别（`Recognition/Install-Formula.ps1`）及多引擎截图秒译。

默认快捷键：`Ctrl+1` 区域截图、`Ctrl+Shift+L` 滚动长截图、`Ctrl+Shift+R` 录屏、`Ctrl+Shift+G` 侧边画廊、`Ctrl+Shift+T` 截图秒译。更多细节与离线组件手动安装方法见 [native/README.md](native/README.md) 与 [native/rapid-ocr/README.md](native/rapid-ocr/README.md)。

## 从源码构建与验证

在 Windows 上安装 Rust stable MSVC 工具链、Visual Studio C++ 构建工具与 Windows SDK（打包安装向导还需 NSIS）：

```powershell
cd windows/native
$target = 'x86_64-pc-windows-msvc'   # ARM64 使用 aarch64-pc-windows-msvc
cargo +stable test --locked --target $target -- --test-threads=1
cargo +stable build --locked --release --target $target
$exe = (Resolve-Path "target/$target/release/TapSnap.exe").Path
./verify-desktop.ps1 -Executable $exe
./package.ps1 -Executable $exe -Architecture x64 -Output ../../dist   # 默认自动打包内置离线 PP-OCRv5；加 -SkipOcr 可仅打精简包
```

如需单独构建高精度 OCR 组件包（`TapSnap-Rust-OCR-windows-{x64|arm64}.zip`）：

```powershell
./windows/native/rapid-ocr/package.ps1 -Arch x64 -OutputDirectory ./dist
```

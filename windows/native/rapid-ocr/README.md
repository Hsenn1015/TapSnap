# Windows 高精度离线文字识别

下载与 TapSnap 架构一致的 `TapSnap-Rust-OCR-windows-x64.zip` 或 `TapSnap-Rust-OCR-windows-arm64.zip`，将压缩包中的 `Components` 文件夹解压到 `TapSnap.exe` 旁边。也可以解压到 `%LOCALAPPDATA%\TapSnap`，供当前用户使用。安装成功后，目录中应出现 `Components\RapidOCR\tapsnap-rapid-ocr.exe`。

组件包含简繁中文和英文截图识别所需的 PP-OCRv5 模型、Rust 识别程序和 CPU 版 ONNX Runtime。支持单次识别与短时常驻 Worker（`--serve`，空闲 3 分钟自动退出释放模型内存），内置透明图铺底、小图 2× Catmull-Rom 超分、边缘中位色外扩、深色模式自适应检测阈值、视觉行聚类排序与词级坐标输出，并支持按需切换 PP-OCRv5 Server 极致精度模型。模型使用现有的 RapidOCR SHA-256 清单校验。组件的 `Licenses` 目录随包提供依赖许可和通知。[模型清单](../../TapSnap.Windows/Recognition/ocr-models.json) · [paddle-ocr-rs](https://github.com/mg-chao/paddle-ocr-rs) · [ONNX Runtime](https://github.com/microsoft/onnxruntime)

如果打开组件时提示缺少 MSVCP140 或 VCRUNTIME140，请安装与组件架构一致的 Visual C++ v14 运行库。[微软官方下载页](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist)

以下命令在 x64 Windows 上构建并验收 x64 组件。

```powershell
./package.ps1 -Arch x64 -OutputDirectory ./dist
```

脚本使用锁定的 Rust 依赖构建组件，核验模型与运行库，识别随仓库提供的中英文测试图，并核对识别文字和边界后生成 ZIP。

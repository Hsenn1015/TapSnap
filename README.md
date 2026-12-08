<div align="center">

<br />

<img src="assets/readme/tapsnap-icon.png" alt="TapSnap" width="88" />

<h1>TapSnap</h1>

<p>
  <strong>每一帧屏幕，都值得被顺手留住。</strong><br />
  为 <strong>macOS 14+</strong> 与 <strong>Windows 11</strong> 打造的纯原生桌面影像工作台<br />
  <sub>录屏演播室 · 侧边垂落画廊 · 滚动长截图 · 贴图直选字 · 缩放剪贴板 · 截图秒译 · 离线 OCR</sub>
</p>

<br />

<p>
  <a href="https://github.com/Hsenn1015/TapSnap/releases/latest">
    <img src="assets/readme/cta-macos-light.png" alt="下载 macOS 版（Apple Silicon）" height="50" />
  </a>
  &nbsp;&nbsp;
  <a href="https://github.com/Hsenn1015/TapSnap/releases/latest">
    <img src="assets/readme/cta-windows-light.png" alt="下载 Windows 版（x64 / ARM64）" height="50" />
  </a>
</p>

<p>
  <a href="https://github.com/Hsenn1015/TapSnap/releases/latest">
    <img src="https://img.shields.io/github/v/release/Hsenn1015/TapSnap?style=flat-square&color=007AFF&label=Release" alt="Latest Release" />
  </a>
  <img src="https://img.shields.io/badge/macOS-14%2B-1E293B?style=flat-square&logo=apple&logoColor=white" alt="macOS 14+" />
  <img src="https://img.shields.io/badge/Windows-11-1E293B?style=flat-square&logo=windows11&logoColor=white" alt="Windows 11" />
  <img src="https://img.shields.io/badge/Swift-6-0F172A?style=flat-square&logo=swift&logoColor=F05138" alt="Swift 6" />
  <img src="https://img.shields.io/badge/Rust-Native-0F172A?style=flat-square&logo=rust&logoColor=F97316" alt="Rust Native" />
  <img src="https://img.shields.io/badge/Zero-Electron-065F46?style=flat-square" alt="Zero Electron" />
</p>

<p>
  <a href="#录屏演播室">录屏演播室</a> ·
  <a href="#垂落画廊与贴图">垂落画廊与贴图</a> ·
  <a href="#滚动长截图">滚动长截图</a> ·
  <a href="#效率套件">效率套件</a> ·
  <a href="#开源工具对比">开源对比</a> ·
  <a href="#常用快捷键">快捷键</a> ·
  <a href="#安装与源码构建">安装与构建</a> ·
  <a href="Docs/releases">更新日志</a>
</p>

<br />

<img src="assets/readme/hero-v3-light.png" alt="TapSnap v0.3 录屏演播室、侧边垂落画廊、滚动长截图与桌面贴图总览" width="100%" />

</div>

<br />

## 为什么选择 TapSnap

- **纯原生，零 Electron** — macOS 基于 Swift 6 + AppKit / CoreImage / AVFoundation，Windows 基于 Rust + Win32 / Direct2D / DirectWrite / Windows Graphics Capture（核心程序静态链接、默认内置离线 PP-OCRv5 高精度 OCR），冷启动毫秒级、常驻内存极低。
- **一站式替代 5 款桌面工具** — 将自动跟焦录屏演播室、屏边垂落画廊、贴图直选字、智能滚动长图、可缩放剪贴板历史、流式截图秒译与离线 OCR / 公式融于一套液态玻璃工作流。
- **本机优先，无账号无订阅** — 录屏合成、剪贴板历史、Apple 离线翻译、Windows `PP-OCRv5` 与 LaTeX 公式识别默认全部在本地运行，100% 开源免费。
- **macOS & Windows 深度同步** — 共享统一的交互节奏与视觉质感，双端核心体验齐平，详见 [Windows 版说明](windows/README.md)。

<br />

---

<a id="录屏演播室"></a>

## 录屏演播室 · Recording Studio

> 像专业演示视频一样录制与剪辑屏幕：自动跟焦、动态模糊、画框美化、鼠标动效与多轨时段标注，一站式 GPU 加速导出。

<p align="center">
  <img src="assets/readme/showcase-studio-light.png" alt="TapSnap 录屏演播室：自动缩放镜头、动态模糊、多轨标注与 GPU 硬件加速导出" width="100%" />
</p>

- **自动缩放镜头与电影级推拉** — 录制时自动捕捉点击热区生成聚焦片段，支持全局倍率统一调节、3 种推镜风格（电影柔缓 / 干脆利落 / 轻弹跟焦）、过渡动态模糊，以及多选与快捷键（`Delete` / `⌘A`）批量编辑。
- **画框美化与多比例构图** — 一键切换 `原始` / `16:9` / `1:1` / `9:16` 输出比例，搭配渐变与壁纸画框、圆角立体阴影与实时「按住对比原片」，录完即成演示大片。
- **19 款鼠标动效 + 按键提示 + 演示模式** — 内置 14 款点击涟漪与 5 款滚轮指示、实时键盘快捷键浮层、摄像头画中画与音频轨控制；开启「演示模式」后连 TapSnap 自己的画廊与工具栏也可清晰入镜。
- **多轨时间轴与缩放态精准标注** — 支持逐帧裁剪首尾，在 3 行可视的标注轨上按时间段叠加箭头、文字、高亮框与局部遮挡，镜头放大区域内依然可直接点选与二次编辑。
- **GPU 硬件加速极速导出** — 预览与成片所见即所得，MP4 与 GIF 均支持 `0.25×–4×` 倍速，一键复制到剪贴板或保存到本地。

<br />

---

<a id="垂落画廊与贴图"></a>

## 侧边垂落画廊 & 桌面贴图工作流

> 截完的图不再散落桌面或消失在剪贴板：按 `⌘⇧G` 从屏边物理垂落，钉住重要截图、随手拖出贴图，贴图内无需切换模式直接划选复制文字。

<p align="center">
  <img src="assets/readme/showcase-gallery-light.png" alt="TapSnap 侧边垂落画廊 6 款拟真材质与桌面贴图直接划选文字" width="100%" />
</p>

- **屏边物理垂落画廊（`⌘⇧G` / `Ctrl+Shift+G`）** — 最近截图伴随柔和物理阻尼从屏幕侧边自然垂落；拖拽底部绳结或点击数量胶囊，可在 `3–12 张` 之间自由调节展示长度。
- **6 款拟真悬挂材质随心切** — 提供 **扭绞麻绳**、**徕卡伞绳**、**双轨垂绳**、**编织宽带**、**暗房胶片** 与 **日光白胶片** 6 套质感主题，点击图钉即可锁定重要截图免于一键清空，任意卡片直接拖出即变桌面贴图。
- **贴图内零切换直接拖选复制文字** — 按 `⌘T` 将选区原位无闪动贴在最前对照写代码或查文档；光标移到贴图文字上自动变为工字光标，无需按住 `Shift` 或切 OCR 模式，划选即可干净复制。
- **图片 + 纯文本贴图 & 6 款质感阴影** — 剪贴板图片与纯文字均可高分渲染为圆角卡片贴在屏幕上，支持置顶分组、滚轮调透明度、鼠标穿透、历史贴图找回，以及自适应取色溢光、磨砂画框等 6 款立体阴影与浓淡/扩散微调。

<br />

---

<a id="滚动长截图"></a>

## 滚动长截图 · LongShot

> 长网页、飞书/微信聊天记录、长代码与报表文档，一键自动滚屏无缝拼接，自动剔除吸顶导航栏重影。

<p align="center">
  <img src="assets/readme/showcase-longshot-light.png" alt="TapSnap 滚动长截图：自动剔除固定顶栏重影、3 档滚动预设与无缝拼接" width="100%" />
</p>

- **智能识别并剔除固定顶栏 / 侧边栏** — 逐帧做视觉特征对齐，仅在首帧保留页面吸顶导航栏，后续滚动帧自动裁除重复固定区域，大幅降低长网页拼接重影与错位。
- **自动滚屏 + 手动滚动双模式** — 自动模式适合标准网页与文档，遇到特殊容器或需要精控节奏时随时无缝切换手动滚轮拼接，实时预览成片高度。
- **3 档速度预设与重叠比例微调** — 内置「慢速 / 标准 / 快速」三档滚屏节奏并支持自定义帧重叠阈值，兼顾复杂图文页面精度与超长页面效率。
- **拼完无缝衔接后续工作流** — 结束滚动后直接进入标注编辑器二次画箭头、加文字、原位贴图、一键 OCR 取字或整张秒译。

<br />

---

<a id="效率套件"></a>

## 全能效率套件

> 极速截图、截图秒译、无级缩放剪贴板历史、离线 OCR / 公式与轻量隐私打码，随叫随到、用完即走。

<p align="center">
  <img src="assets/readme/showcase-bento-light.png" alt="TapSnap 全能效率套件：极速截图取色、截图秒译、缩放剪贴板历史与离线 OCR 公式" width="100%" />
</p>

- **极速截图与像素取色** — 支持区域、窗口智能吸附、`1:1` 比例锁定、延时截图、双击修饰键抓窗及 `Tab`/滚轮切换嵌套控件层级；内置 **7 大选区边框风格**（极光流动、液态玻璃等）与多格式像素取色器。
- **截图秒译（5 套风格 · 流式提速）** — 框选松手即译，内置极简分块卡片、语义胶囊、聚光取词、原地双语高亮与灵动岛气泡 5 套浮卡风格；支持 Apple 离线、Google、百度、DeepL、微软、腾讯、有道、Qwen-MT、DeepSeek 与本机 Ollama，浮卡内随时切引擎，原图覆译按住 `Space` 透视对比。
- **本地剪贴板历史（`⌘⇧H` · `50%–1000%` 缩放看图）** — 双栏瞬时检索本地文本与图片历史，常用片段点图钉防清空；右侧大图预览支持滚轮 / 双指 `50%–1000%` 无级缩放、拖拽平移与双击复位。
- **离线 OCR / 公式 & 辅助隐私打码** — Windows 支持应用内一键按需安装 `PP-OCRv5`（Mobile / Server 双档位，支持 2× 小图超分、深色模式自适应与视觉行聚类）离线中文识别，双端支持极速静默取字、Markdown 还原、表格 CSV 与离线 LaTeX 公式识别；另附本机敏感信息辅助打码与 6 款不可逆马赛克样式，方便截图分享前快速遮盖。

> [!NOTE]
> 上述核心能力已同步覆盖 **macOS 14+** 与 **Windows 11**。Windows 端安装说明与平台差异详见 [windows/README.md](windows/README.md)。

<br />

---

<a id="开源工具对比"></a>

## 开源工具对比

同为开源免费的桌面截图与录屏工具，TapSnap 将 **截图贴图、垂落画廊、滚动长图、演播室录屏、剪贴板历史与秒译 OCR** 整合为双端纯原生应用，无需同时安装多款工具：

| 功能维度 | **TapSnap** | [Snow Shot](https://github.com/mg-chao/snow-shot) | [eSearch](https://github.com/xushengfeng/eSearch) | [ShareX](https://github.com/ShareX/ShareX) | [Flameshot](https://github.com/flameshot-org/flameshot) | [Cap](https://github.com/CapSoftware/Cap) |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| 区域 / 窗口吸附截图 + 标注 + 取色 | ✅ | ✅ | ✅ | ✅ | ✅ | — |
| 桌面贴图（图片 / 纯文本 + 质感阴影） | ✅ | ✅ | ✅ | ◐ | ◐ | — |
| 贴图内零切换直接拖选复制文字 | ✅ | — | — | — | — | — |
| 侧边垂落画廊（6 款拟真材质 · 拖出贴图） | ✅ | — | — | — | — | — |
| 滚动长截图（自动去重固定顶栏/侧栏） | ✅ | ✅ | ✅ | ✅ | — | — |
| 录屏演播室（自动缩放跟焦 + 动态模糊 + 画框） | ✅ | — | — | — | — | ✅ |
| 录屏鼠标动效 + 时段标注 + `0.25×–4×` 倍速 | ✅ | ◐ 基础录屏 | ◐ 基础录屏 | ◐ 基础录屏 | — | ◐ |
| 本地剪贴板历史（图钉防清空 + `50%–1000%` 缩放） | ✅ | — | — | — | — | — |
| 截图秒译（10+ 引擎流式 + 5 套浮卡 + 原图覆译） | ✅ | ✅ | ✅ | — | — | — |
| 离线 OCR / Markdown / 表格 CSV / LaTeX 公式 | ✅ | ✅ | ◐ | ◐ 仅 OCR | — | — |
| 本机隐私辅助打码（规则扫描 + 多款马赛克） | ✅ | — | — | — | — | — |
| 跨平台架构（macOS & Windows 原生零 Electron） | ✅ 原生双端 | ◐ Tauri | Electron | 仅 Windows | ✅ Qt 原生 | ◐ Tauri |

<sub>说明：<code>✅</code> 表示完整/原生支持，<code>◐</code> 表示部分或基础支持，<code>—</code> 表示未提供或非该工具定位；对比信息整理自各项目公开文档与版本特性。</sub>

<br />

---

<a id="常用快捷键"></a>

## 常用快捷键

> 在「设置 → 快捷键」中点击任意键帽即可自定义录制；Windows 默认使用 `Ctrl+1` 发起区域截图、`Ctrl+Shift+T` 发起截图秒译、`Ctrl+Shift+G` 呼出垂落画廊。

| 全局快捷键（macOS 默认） | 功能 |
| :--- | :--- |
| <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>1</kbd> | 区域截图（框选后按 <kbd>Enter</kbd> 进入标注、<kbd>⌘</kbd>+<kbd>T</kbd> 原位贴图） |
| <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>G</kbd> | 呼出 / 收起侧边垂落画廊 |
| <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>L</kbd> | 滚动长截图 |
| <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>R</kbd> | 开始 / 结束录屏（停录后自动进入录屏演播室） |
| <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>T</kbd> | 截图秒译 |
| <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>2</kbd> | 截图并直接贴图 |
| <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>V</kbd> | 剪贴板图片 / 纯文字贴到屏幕 |
| <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>H</kbd> | 剪贴板历史（支持图钉保留与 `50%–1000%` 缩放看图） |
| <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>O</kbd> | 区域文字识别（OCR） |

<details>
<summary><strong>展开框选与编辑器常用快捷键</strong></summary>
<br />

| 快捷键 | 操作 |
| :--- | :--- |
| <kbd>⌘</kbd> <kbd>T</kbd> / <kbd>Shift</kbd>+<kbd>P</kbd> | 将选区或编辑图原位贴到屏幕 |
| <kbd>Tab</kbd> / 滚轮 | 框选时切换嵌套窗口 / 控件选区层级 |
| <kbd>R</kbd> | 框选前一键恢复上次截图选区 |
| <kbd>A</kbd> / <kbd>B</kbd> / <kbd>T</kbd> | 编辑器内切换箭头 / 画笔 / 文字工具 |
| <kbd>⌘</kbd> + 滚轮 | 围绕指针缩放编辑画布 |
| <kbd>Space</kbd>（按住） | 原图覆译模式下透视原图 |
| <kbd>⌘</kbd> <kbd>C</kbd> / <kbd>⌘</kbd> <kbd>S</kbd> | 复制当前结果 / 选择位置保存 |
| <kbd>⌘</kbd> <kbd>1</kbd>–<kbd>9</kbd> | 设置窗口快速切换分类 |

</details>

<br />

---

<a id="安装与源码构建"></a>

## 安装与源码构建

直接前往 **[GitHub Releases](https://github.com/Hsenn1015/TapSnap/releases/latest)** 下载最新正式版：

- **macOS（Apple Silicon，macOS 14+）**：提供 `.pkg` 安装向导与 `.dmg` 镜像，安装后可在菜单栏「检查更新…」自动升级。
- **Windows（Windows 11，x64 / ARM64）**：提供 `-Setup.exe` 安装向导与便携版 `.zip`（原生 Rust 构建，默认内置离线高精度 `PP-OCRv5` 组件，无需 .NET 运行时，开箱即用）；可在设置中心或托盘菜单按需升级极致精度 `PP-OCRv5 Server` 模型。

> [!TIP]
> **macOS 权限提示**：首次截图需在「系统设置 → 隐私与安全性」授予**屏幕录制**权限；若希望全局快捷键、双击抓窗与录屏点击跟焦正常工作，建议一并开启**辅助功能**权限。正式版采用固定签名证书，后续应用内覆盖更新可保留已有授权。

### 从源码构建

```bash
# macOS（需要 Xcode / Swift 6 工具链）
Scripts/setup-signing.sh   # 首次配置本机固定签名，覆盖安装可保留系统权限
Scripts/build-app.sh       # 构建正式版 dist/TapSnap.app
open dist/TapSnap.app
```

```powershell
# Windows（需要 Rust stable MSVC 工具链，详见 windows/README.md）
cd windows/native
cargo +stable test --locked -- --test-threads=1
cargo +stable build --locked --release
.\target\release\TapSnap.exe
```

<br />

---

## 进阶功能与开发文档

<details>
<summary><strong>离线公式识别与翻译引擎详情</strong></summary>
<br />

- **公式识别**：在 macOS 菜单栏点击「公式识别」，按引导准备 Python 3.12 后即可在应用内自动安装并校验本机模型，全程离线识别并支持编辑与一键复制 LaTeX。Windows 准备步骤见 [可选本机组件](windows/README.md#可选本机组件)。
- **截图翻译**：提供**截图秒译**（5 套浮卡风格 + 浮卡内实时切引擎 + SSE 流式提速）及完整翻译窗的**对照模式**与**原图模式**（原位覆译按住 `Space` 透视对比、划词翻译）。
- **支持引擎**：Apple 离线翻译（macOS 15+）、Google / 百度 / DeepL / 微软 / 腾讯翻译君 / 有道翻译、本机 OpenAI 兼容模型（Ollama 等）以及在线大模型（DeepSeek / 通义千问含 `qwen-mt-*` / 自定义接口）。

</details>

<details>
<summary><strong>隐私辅助打码与可选 AI 补查</strong></summary>
<br />

- 截图、长图与录屏标注均支持本机规则扫描敏感信息，并内置 6 款不可逆艺术马赛克与编辑态悬浮类型标签（支持点击/长按透视核对与一键放行）；每条规则可独立设为自动遮盖、仅提示或关闭，也支持添加自定义正则表达式。
- 可选 AI 补查启用远程服务前会明确展示请求目的地并征得确认；发送图片前会先在本机遮盖已知敏感区域。

</details>

<details>
<summary><strong>开发版调试、CI 回归与发版流程</strong></summary>
<br />

- **独立开发版**：在 macOS 运行 `Scripts/build-app.sh debug` 会生成 `dist/dev/TapSnap 开发版.app`（独立 Bundle ID `com.sensnap.app.dev`、独立配置与历史），可与正式版并行运行调试。
- **回归测试**：本地运行 `swift build` 与 `swift test`。推送 `main` / `dev`、提交 PR 或手动触发 [GitHub Actions](https://github.com/Hsenn1015/TapSnap/actions/workflows/build.yml) 时，会自动执行 macOS 托管环境测试与 Windows 四组回归测试。
- **发版流程**：将版本说明写入 `Docs/releases/<标签>.md`，推送 `v*` 标签后会自动完成双端签名打包、生成 `SHA256SUMS.txt` 与 Sparkle `appcast.xml`，并发布至 [GitHub Releases](https://github.com/Hsenn1015/TapSnap/releases)。

</details>

<br />

<div align="center">
  <sub>
    <a href="Docs/releases">版本记录</a> ·
    <a href="windows/README.md">Windows 版说明</a> ·
    <a href="ARCHITECTURE.md">架构说明</a> ·
    <a href="THIRD_PARTY.md">第三方组件</a>
  </sub>
</div>

<div align="center">
  <img src="apps/desktop/icons/app.svg" width="112" alt="TransPaper Logo">
  <h1>TransPaper</h1>
  <p><strong>Windows 双栏对照 PDF 阅读器</strong></p>
  <p>左栏原版 PDF，右栏保留版式的中文译文，句子与词语双向对照高亮。<br>随用随开：双击 PDF 即读，无需导入，也不会在原文件旁留下任何多余文件。</p>
  <p>
    <a href="https://github.com/Zyl0812/transpaper/releases/latest">下载最新版</a> ·
    <a href="#致谢">致谢</a> ·
    <a href="#快速开始">快速开始</a> ·
    <a href="#常用操作">常用操作</a> ·
    <a href="#cli-与-mcp给-agent-使用">CLI 与 MCP</a> ·
    <a href="#从源码构建">从源码构建</a>
  </p>
</div>

<p align="center">
  <img src="docs/screenshot.png" alt="TransPaper 双栏对照阅读界面（示例论文：Attention Is All You Need）" width="100%">
</p>

> 首版专注于 **Windows 平台、英译中** 阅读体验。

---

## 致谢

TransPaper 得以快速实现并保持轻量、原生体验，离不开以下优秀的开源项目，在此由衷感谢：

- **[Darkline](https://github.com/anomalyco/darkline)**：本项目以 Git 子模块（固定提交、未作修改）直接集成了 Darkline 的 PDF 解析、渲染、版面分析、OCR 与 MCP 基础设施，是 TransPaper 的核心基石。
- **[GPUI Kit](https://github.com/longbridge/gpui-kit)**：提供了高性能、原生流畅的桌面 UI 框架与组件体系，让 Windows 端双栏 PDF 阅读与交互得以优雅实现。
- **[Lucide](https://lucide.dev/)**：`apps/desktop/icons` 中的 `highlighter.svg` 与 `book-marked.svg` 图标源自 Lucide（ISC 许可）。

---

## 核心特性

- **保留版式的双栏对照**：左栏原版 PDF，右栏在原版面位置回填中文译文；公式、表格、插图、代码、伪代码与参考文献条目自动保留原文。
- **双向联动高亮**：鼠标悬停在任一栏的句子上，另一栏对应句立即高亮（完全离线、无需联网）。
- **即时查词与段落解释**：划选词或短语弹出释义卡片，并在另一栏深色高亮对应译词；划选较长段落时只高亮显示原文，点击「解释这一段」再按需请求模型。
- **高亮批注与生词本**：两栏同步标记高亮与批注；查词卡片一键「加入生词本」，自动收下例句、译文与出处；支持导出为 CSV（Excel）、Anki 文本、Markdown 与 JSON。
- **命令行与 MCP 服务端**：`transpaper-cli` 既是命令行工具也是 MCP 服务端，与桌面窗口实时共享数据，方便 Claude Code 等 Agent 协助整理生词、批注与检索论文。
- **随用随开的系统集成**：支持设为 Windows 默认 `.pdf` 阅读器（双击即开），并附带 Chrome 扩展，可从 arXiv 等页面一键唤起阅读。
- **扫描件离线 OCR**：对无文字层的页面先离线识别再翻译。

---

## 快速开始

### 1. 下载与配置

1. 前往 [Releases](https://github.com/Zyl0812/transpaper/releases/latest) 下载 `transpaper-v0.1.0-windows-x86_64.zip` 并解压。
2. 运行 `transpaper.exe`，在**设置**中填写翻译接口：支持任意 OpenAI 兼容服务（本地 Ollama 可填 `http://localhost:11434/v1`）。
3. （可选）在设置中点击**设为默认**，然后在打开的 Windows 系统设置里将 `.pdf` 默认应用设为 TransPaper，之后双击 PDF 即可直接用 TransPaper 打开。
   > 如果移动了程序所在目录，重新点一次「设为默认」即可更新关联。

### 2. 从浏览器一键打开

1. 在 TransPaper 设置中点击**允许浏览器唤起**（仅在当前用户注册表登记 `transpaper://` 协议）。
2. 打开 Chrome 扩展程序页（`chrome://extensions`），开启右上角**开发者模式**，点击**加载已解压的扩展程序**并选择 `extension` 目录。
3. 在 arXiv 等论文页面点击扩展图标，或右键 PDF 链接选择**用 TransPaper 打开**。

> 需要登录鉴权才能下载的 PDF 暂不支持直接唤起，请先下载到本地再打开。

---

## 常用操作

| 操作 | 效果 |
| --- | --- |
| 指针悬停在任一栏的句子上 | 另一栏的对应句立即高亮（不联网） |
| 划选词或短语 | 弹出释义卡片，另一栏的对应词深色高亮（一次请求） |
| 划选较长的内容 | 只高亮并显示原文；点「解释这一段」才请求模型 |
| 划选后点颜色圆点 | 添加高亮，两栏同时标出并保存 |
| 点击已有的高亮 | 写批注、换颜色或删除 |
| 释义卡片里点「加入生词本」 | 连同例句、译文和出处一起收下 |
| 工具栏的荧光笔 / 书签图标 | 打开批注列表 / 生词本；右上角可「导出」 |
| `Ctrl+滚轮`、`Ctrl+=` / `Ctrl+-` / `Ctrl+0` | 缩放、适合栏宽 |
| `Ctrl+F`，`F3` / `Shift+F3` | 搜索；输入中文搜译文，输入英文搜原文 |
| `Ctrl+O` / `Ctrl+W` | 打开、关闭标签页 |

---

## CLI 与 MCP（给 Agent 使用）

`transpaper-cli.exe` 同时提供命令行和 MCP 服务端，两边能力一致：读取生词本、批注、原文与译文，整理与导出，添加高亮，查词，以及在桌面窗口中打开指定页。它与桌面窗口共用同一份本地数据，修改后窗口会立即刷新。

### 接入 MCP（以 Claude Code 为例）

```sh
claude mcp add transpaper -- <程序目录>/transpaper-cli.exe mcp
```

其他支持 MCP 的客户端填写相同的可执行文件路径与 `mcp` 参数即可。接入后可以直接让 Agent 执行类似任务：

> “把这周的生词按主题打好标签，导出到桌面的 Excel。”

### 直接在命令行使用

```sh
transpaper-cli help
transpaper-cli list_words --since 2026-12-01
transpaper-cli export_words --path 生词本.csv
transpaper-cli annotate --document paper.pdf --page 3 --quote "identity mapping" --note 复习
```

- 只有 `read_pages --translate` 和 `look_up` 会请求翻译模型、消耗接口额度。
- 导出命令默认不覆盖已有文件。

---

## 数据存储与扫描件说明

- **译文缓存**：按 PDF 内容哈希保存在 `%LOCALAPPDATA%\transpaper\cache`，重命名或移动文件不影响缓存复用；切换翻译模型会重新翻译，切回旧模型仍可直接复用旧译文。
- **密钥安全**：API 密钥按当前 Windows 用户加密后保存。
- **批注与生词本**：保存在 `%APPDATA%\transpaper` 下的 `annotations.jsonl` 和 `vocabulary.jsonl`，不修改 PDF 原文件，清空译文缓存也不会丢失。
- **扫描件 OCR**：无文字层的页面会先离线识别再翻译。识别模型依次查找 `READER_OCR_MODELS`、`~/.cache/reader-ocr/models` 与本机安装的 Darkline；若均未找到则回退至 Windows 自带识别（对歪斜或低清扫描件效果相对有限）。扫描页译文采用纸色覆盖原文后回填，无法做到矢量级无损。

---

## 从源码构建

### 环境要求

- `rustup`（工具链版本由 [rust-toolchain.toml](rust-toolchain.toml) 固定）
- Visual Studio 生成工具（C++ 桌面开发）
- CMake 与 NASM

### 编译命令

```sh
git clone --recurse-submodules https://github.com/Zyl0812/transpaper.git
cd transpaper

# 构建桌面阅读器
cargo build --release -p transpaper-desktop
target/release/transpaper.exe paper.pdf

# 构建命令行与 MCP 服务端
cargo build --release -p transpaper-cli
```

> 发布构建可使用 `cargo build --profile dist -p transpaper-desktop -p transpaper-cli`（启用 Thin LTO）。

### 代码结构

- `crates/engine`：无界面核心引擎（文本切分、公式识别、翻译、排版、页面合成、双语对齐、缓存）。
- `crates/library`：设置、批注、生词本与导出逻辑，桌面端与命令行共用。
- `apps/desktop`：基于 GPUI Kit 的 Windows 桌面界面。
- `apps/cli`：命令行与 MCP 服务端（功能统一注册在 `tools.rs`；排查版面可用 `transpaper-cli page paper.pdf 3 -o out --mark 200,300`）。
- `extension`：Chrome 浏览器扩展。
- `apps/desktop/icons`：`logo.svg` 为单色线稿；`app*.svg` 对应合成 `app.ico` 的三种尺寸档位（48+、32/40、24 以下）。

---

## 已知限制

- 文件识别基于内容哈希：改名、移动、复制都不受影响，但如果用其他软件标注或编辑并重新保存，会被视为新文件，译文与批注需要重新生成。
- 公式识别基于字体、符号和上下标规则而非模型：偶尔会出现漏识别，或将部分短语误判为公式而保留原文。
- 表格、插图、代码、伪代码和参考文献条目保持原文不翻译。
- 跨页句子按页边界断开翻译。

---

## 许可

本项目自身许可暂未确定。主要依赖许可如下：

- [Darkline](https://github.com/anomalyco/darkline)：MIT 或 Apache-2.0
- [GPUI Kit](https://github.com/longbridge/gpui-kit)：Apache-2.0
- [Lucide](https://lucide.dev/)：ISC

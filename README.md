<img src="apps/desktop/icons/app.svg" width="112" alt="">

# TransPaper

左栏原版 PDF，右栏保留版式的中文译文，句子和词语双向对照高亮。随用随开：双击 PDF 就读，不用导入，也不会在文件旁边留下任何东西。首版只做 Windows、英译中。

PDF 解析、渲染、版面分析和 OCR 来自 [Darkline](https://github.com/anomalyco/darkline)（子模块，固定提交，未改动），界面用 [GPUI Kit](https://github.com/longbridge/gpui-kit)。

## 构建

需要 rustup、Visual Studio 生成工具（C++）、CMake 和 NASM。工具链版本由 `rust-toolchain.toml` 固定。

```sh
git clone --recurse-submodules https://github.com/Zyl0812/transpaper.git
cargo build --release -p transpaper-desktop
target/release/transpaper.exe paper.pdf
```

首次运行在设置里填翻译接口：任何 OpenAI 兼容服务都行，本地 Ollama 填 `http://localhost:11434/v1`。

在设置里点“设为默认”，再到打开的系统设置里把 `.pdf` 改成 TransPaper，之后双击 PDF 就用它打开。程序换了位置要重新点一次。

## 用法

| 操作 | 效果 |
|---|---|
| 指针悬停在任一栏的句子上 | 另一栏的对应句立即高亮（不联网） |
| 划选词或短语 | 弹出释义卡片，另一栏的对应词深色高亮（一次请求） |
| 划选较长的内容 | 只高亮并显示原文；点“解释这一段”才请求模型 |
| 划选后点颜色圆点 | 加高亮，两栏同时标出并保存 |
| 点已有的高亮 | 写批注、换颜色、删除 |
| 释义卡片里点“加入生词本” | 连同例句、译文和出处一起收下 |
| 工具栏的荧光笔、书签图标 | 批注列表、生词本；右上角“导出” |
| Ctrl+滚轮、Ctrl+= / Ctrl+- / Ctrl+0 | 缩放、适合栏宽 |
| Ctrl+F，F3 / Shift+F3 | 搜索；查中文搜译文，查英文搜原文 |
| Ctrl+O / Ctrl+W | 打开、关闭标签页 |

译文按 PDF 内容的哈希缓存在 `%LOCALAPPDATA%\transpaper\cache`，改名或移动文件不影响；换模型会重新翻译，换回来仍可用旧译文。API 密钥按当前 Windows 用户加密后保存。

批注和生词本存在 `%APPDATA%\transpaper` 的 `annotations.jsonl`、`vocabulary.jsonl`，不改动 PDF 本身，清掉译文缓存也不受影响。生词本可导出为 CSV（Excel）、Anki 文本、Markdown、JSON；批注可导出为 Markdown、CSV、JSON。

## 给 agent 用

`transpaper-cli` 既是命令行，也是 MCP 服务端，两边功能相同：读生词本、批注、原文与译文，整理、导出，加高亮，查词，在窗口里打开某一页。它和窗口共用数据，改完窗口立刻更新。

```sh
cargo build --release -p transpaper-cli
# 接到 Claude Code；其他支持 MCP 的软件填同样的命令和参数
claude mcp add transpaper -- <仓库>/target/release/transpaper-cli.exe mcp
```

之后可以直接说“把这周的生词按主题打好标签，导出到桌面的 Excel”。不用 MCP 时：

```sh
transpaper-cli help
transpaper-cli list_words --since 2026-12-01
transpaper-cli export_words --path 生词本.csv
transpaper-cli annotate --document paper.pdf --page 3 --quote "identity mapping" --note 复习
```

只有 `read_pages` 加 `--translate` 和 `look_up` 会请求翻译模型、花你的额度；导出默认不覆盖已有文件。

## 从浏览器打开

1. 在设置里点“允许浏览器唤起”（登记 `transpaper://` 协议，只写当前用户的注册表）。
2. 在 Chrome 的扩展程序页打开“开发者模式”，加载 `extension` 目录。
3. 在 arXiv 等页面点扩展图标，或右键链接选择“用 TransPaper 打开”。

需要登录才能下载的 PDF 还不支持，请先下载再打开。

## 扫描件

没有文字层的页会先离线识别再翻译。识别模型依次找 `READER_OCR_MODELS`、`~/.cache/reader-ocr/models` 和本机安装的 Darkline；都没有时用 Windows 自带的识别，对歪斜、低清的扫描件效果差一些。扫描页只能用纸色盖住原文再写译文，做不到无损。

## 已知限制

- 认文件看的是内容：改名、移动、复制都没关系，但用别的软件标注或编辑后再保存，就会当成新文件，译文和批注要重来。
- 公式靠字体、符号和上下标判断，不是模型：偶尔会漏认，或把短语误当公式留下。
- 表格、插图、代码、伪代码和参考文献条目保留原文。
- 跨页的句子按页断开翻译。

## 代码结构

- `crates/engine`：无界面内核（切分、公式、翻译、排版、合成、对齐、缓存）。
- `crates/library`：设置、批注、生词本和导出，界面与命令行共用。
- `apps/desktop`：GPUI 界面。
- `apps/cli`：命令行和 MCP。功能都在 `tools.rs` 的一张表里；排查版面用 `transpaper-cli page paper.pdf 3 -o out --mark 200,300`。
- `extension`：Chrome 扩展。
- `apps/desktop/icons`：`logo.svg` 是单色线稿；`app*.svg` 是合成 `app.ico` 的三种尺寸（48 以上、32 和 40、24 以下），小尺寸只画头部，否则线条会糊。

改名时改 `crates/library/src/brand.rs`、`extension/manifest.json` 和 `extension/background.js`。

## 许可

本项目许可未定。依赖的 Darkline 为 MIT 或 Apache-2.0，GPUI Kit 为 Apache-2.0；`apps/desktop/icons` 里的 `highlighter.svg` 和 `book-marked.svg` 来自 Lucide（ISC）。

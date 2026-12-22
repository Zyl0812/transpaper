# 双语阅读器（暂名）

左栏原版 PDF，右栏保留版式的中文译文，句子和词语双向对照高亮。首版只做 Windows、英译中。

PDF 解析、渲染、版面分析和 OCR 来自 [Darkline](https://github.com/anomalyco/darkline)（子模块，固定提交，未改动），界面用 [GPUI Kit](https://github.com/longbridge/gpui-kit)。

## 构建

需要 rustup、Visual Studio 生成工具（C++）、CMake 和 NASM。工具链版本由 `rust-toolchain.toml` 固定。

```sh
git clone --recurse-submodules <仓库地址>
cargo build --release -p bilingual-desktop
target/release/bilingual-desktop.exe paper.pdf
```

首次运行在右上角齿轮里填翻译接口：任何 OpenAI 兼容服务都行，本地 Ollama 填 `http://localhost:11434/v1`。

## 用法

| 操作 | 效果 |
|---|---|
| 指针悬停在任一栏的句子上 | 另一栏的对应句立即高亮（不联网） |
| 划选词或短语 | 弹出释义卡片，另一栏的对应词深色高亮（一次请求） |
| 划选较长的内容 | 只高亮并显示原文；点“解释这一段”才请求模型 |
| Ctrl+滚轮、Ctrl+= / Ctrl+- / Ctrl+0 | 缩放、适合栏宽 |
| Ctrl+F，F3 / Shift+F3 | 搜索；查中文搜译文，查英文搜原文 |
| Ctrl+O / Ctrl+W | 打开、关闭标签页 |

译文按 PDF 内容的哈希缓存在 `%LOCALAPPDATA%\bilingual-reader\cache`，改名或移动文件不影响；换模型会重新翻译，换回来仍可用旧译文。API 密钥按当前 Windows 用户加密后保存。

## 从浏览器打开

1. 在设置里点“允许浏览器唤起”（登记 `bilingual-reader://` 协议，只写当前用户的注册表）。
2. 在 Chrome 的扩展程序页打开“开发者模式”，加载 `extension` 目录。
3. 在 arXiv 等页面点扩展图标，或右键链接选择“用双语阅读器打开”。

需要登录才能下载的 PDF 还不支持，请先下载再打开。

## 扫描件

没有文字层的页会先离线识别再翻译。识别模型依次找 `READER_OCR_MODELS`、`~/.cache/reader-ocr/models` 和本机安装的 Darkline；都没有时用 Windows 自带的识别，对歪斜、低清的扫描件效果差一些。扫描页只能用纸色盖住原文再写译文，做不到无损。

## 已知限制

- 公式靠字体、符号和上下标判断，不是模型：偶尔会漏认，或把短语误当公式留下。
- 表格、插图、代码、伪代码和参考文献条目保留原文。
- 跨页的句子按页断开翻译。

## 代码结构

- `crates/engine`：无界面内核（切分、公式、翻译、排版、合成、对齐、缓存）。
- `apps/desktop`：GPUI 界面。
- `apps/cli`：命令行入口，用于无界面验证：`bilingual-cli page paper.pdf 3 -o out --mark 200,300`。
- `extension`：Chrome 扩展。

改名时改 `apps/desktop/src/brand.rs`、`extension/manifest.json` 和 `extension/background.js`。

## 许可

本项目许可未定。依赖的 Darkline 为 MIT 或 Apache-2.0，GPUI Kit 为 Apache-2.0。

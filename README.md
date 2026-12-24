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
    <a href="#cli-与-mcp给-agent-使用">CLI 与 MCP</a>
  </p>
</div>

<table>
  <tr>
    <th width="50%">论文首页</th>
    <th width="50%">双栏对照阅读</th>
  </tr>
  <tr>
    <td><a href="docs/screenshot-home.png"><img src="docs/screenshot-home.png" alt="TransPaper 首页：继续阅读、已阅读百分比和翻译状态"></a></td>
    <td><a href="docs/screenshot.png"><img src="docs/screenshot.png" alt="TransPaper 双栏对照阅读界面（示例论文：Attention Is All You Need）"></a></td>
  </tr>
</table>

---

## 致谢

TransPaper 得以快速实现并保持轻量、原生体验，离不开以下优秀的开源项目，在此由衷感谢：

- **[Darkline](https://github.com/anomalyco/darkline)**：基于 Darkline 的 PDF 解析、渲染、版面分析、OCR 与 MCP 基础设施构建，为 TransPaper 提供了稳定高效的底层能力。
- **[GPUI Kit](https://github.com/longbridge/gpui-kit)**：提供了高性能、原生流畅的桌面 UI 框架与组件体系，让 Windows 端双栏 PDF 阅读与交互得以优雅实现。
- **[Lucide](https://lucide.dev/)**：`apps/desktop/icons` 中的 `highlighter.svg`、`book-marked.svg`、`house.svg` 与 `rows-2.svg` 图标源自 Lucide（ISC 许可）。

---

## 核心特性

- **保留版式的双栏对照**：左栏原版 PDF，右栏在原版面位置回填中文译文；公式、表格、插图、代码、伪代码与参考文献条目自动保留原文。
- **双向联动高亮**：鼠标悬停在任一栏的句子上，另一栏对应句立即高亮（完全离线、无需联网）。
- **即时查词与段落解释**：划选词或短语弹出释义卡片，并在另一栏深色高亮对应译词；划选较长段落时只高亮显示原文，点击「解释这一段」再按需请求模型。
- **高亮批注与生词本**：两栏同步标记高亮与批注；查词卡片一键「加入生词本」，自动收下例句、译文与出处；支持导出为 CSV（Excel）、Anki 文本、Markdown 与 JSON。
- **命令行与 MCP 服务端**：`transpaper-cli` 既是命令行工具也是 MCP 服务端，与桌面窗口实时共享数据，方便 Claude Code 等 Agent 协助整理生词、批注与检索论文。
- **默认就是轻巧的阅读器**：打开 PDF 先单栏显示原文，不请求模型，划词查词、高亮批注照常可用；切到「双栏对照」才翻译看到的页，也可以在设置里打开**打开时自动翻译英文 PDF**（检测到是英文才翻译）。
- **论文首页**：点标签栏的 `+` 回到首页，打开过的论文按文献名列出，并显示未翻译、已翻译百分之几还是已完成；可以搜索和按状态筛选。再次打开时回到上次读到的位置，首页显示已阅读百分比。标签可以横排在顶部，也可以在设置里改放左侧边栏（可收起，点按钮展开；也可以设成鼠标移上去就展开）。
- **自动识别文献信息**：从首页找 DOI 或 arXiv 编号，联网补全作者、刊物、年份、卷期页码，并和首页的标题核对；中文期刊再用首页的“引用格式”和刊头补全。没有核实的标为“待确认”，在首页列表里点「文献信息」可以修改，或粘贴编号重新查询，保存后不再自动改动。
- **随用随开的系统集成**：支持设为 Windows 默认 `.pdf` 阅读器（双击即开），并附带 Chrome 扩展，可从 arXiv 等页面一键唤起阅读。
- **扫描件离线 OCR**：对无文字层的页面先离线识别再翻译，中英文都支持。识别模型约 19 MB，第一次遇到扫描页时提示下载，之后离线使用。
- **原生轻量与极速启动**：纯 Rust 原生单进程架构，冷启动约 0.3 秒；同机实测打开同一篇 15 页英文论文，运行内存仅约 210 MB。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/benchmark-memory-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/benchmark-memory-light.svg">
    <img src="docs/benchmark-memory-light.svg" alt="运行内存对比：Rust 原生（TransPaper）vs Electron 架构阅读器 vs Gecko 内核阅读器" width="85%">
  </picture>
</p>

---

## 快速开始

### 1. 下载与配置

1. 前往 [Releases](https://github.com/Zyl0812/transpaper/releases/latest) 下载并运行安装程序（`*-setup.exe`，无需管理员权限）。
2. 启动后在**设置**中填写 OpenAI 兼容翻译接口。
3. （可选）在**设置**中打开**打开时自动翻译英文 PDF**。默认关闭：打开后只显示原文，点工具栏的「双栏对照」再翻译。
4. （可选）在**设置**中点击**设为默认**，在系统设置里将 `.pdf` 默认应用选为 TransPaper，之后即可双击直接打开。

### 2. 从浏览器一键打开

> [!IMPORTANT]
> 安装程序**不会**自动把扩展装进浏览器，需要按下面的步骤手动加载一次。扩展还没有上架 Chrome 应用商店。

1. 登记 `transpaper://` 协议：安装时保持勾选「注册 transpaper:// 协议」即可；当时没勾选的，在 TransPaper 设置中点击**允许浏览器唤起**（仅写入当前用户注册表）。
2. 打开 Chrome 扩展程序页（`chrome://extensions`），开启右上角**开发者模式**，点击**加载已解压的扩展程序**并选择 `extension` 目录：
   - 安装版默认在 `%LOCALAPPDATA%\Programs\TransPaper\extension`。AppData 是隐藏文件夹，把这串路径粘贴到选择窗口的地址栏即可；安装时改过位置的，在所选目录下找。
   - 加载后不要移动或删除这个文件夹，否则扩展会失效。
3. 在 arXiv 等论文页面点击扩展图标，或右键 PDF 链接选择**用 TransPaper 打开**。

> 需要登录鉴权才能下载的 PDF 暂不支持直接唤起，请先下载到本地再打开。

---

## 常用操作

| 操作 | 效果 |
| --- | --- |
| 工具栏的「双栏对照」/「只看原文」 | 开始翻译看到的页 / 回到单栏并停止翻译后面的页 |
| 双栏时再点「双栏对照」 | 在左右排和上下排之间切换（竖屏适合上下排），下次打开沿用 |
| 指针悬停在任一栏的句子上 | 另一栏的对应句立即高亮（不联网）；还没翻译的页只标出这一句；底色可在「设置 → 通用」里换或关掉 |
| 划选词或短语 | 弹出释义卡片（一次请求），单栏时也能用；双栏时另一栏的对应词深色高亮 |
| 划选较长的内容 | 只高亮并显示原文；点「解释这一段」（还没译的地方是「翻译这一段」）才请求模型 |
| 划选后点颜色圆点 | 添加高亮，两栏同时标出并保存 |
| 点击已有的高亮 | 写批注、换颜色或删除 |
| 释义卡片里点「加入生词本」 | 收下词典原形（networks 收为 network、went 收为 go），连同例句、译文和出处 |
| 工具栏的荧光笔 / 书签图标 | 打开批注列表 / 生词本；右上角可「导出」 |
| `Ctrl+滚轮`、`Ctrl+=` / `Ctrl+-` / `Ctrl+0` | 缩放、适合栏宽 |
| `Ctrl+F`，`F3` / `Shift+F3` | 搜索；双栏时输入中文搜译文、输入英文搜原文，单栏时搜原文 |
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
- **文献信息**：保存在 `%APPDATA%\transpaper` 下的 `metadata.jsonl`。联网核对时只把编号发给 doi.org，由它转到 Crossref、DataCite 或中信所（中信所只提供不加密的 HTTP），不发送标题和 PDF；可以在设置里关闭**联网核对文献信息**。知网登记的 DOI 查不到数据，只用首页上的信息。
- **批注与生词本**：保存在 `%APPDATA%\transpaper` 下的 `annotations.jsonl` 和 `vocabulary.jsonl`，不修改 PDF 原文件，清空译文缓存也不会丢失。
- **扫描件 OCR**：无文字层的页面会先离线识别再翻译。识别模型（PP-OCR，Apache-2.0）点工具栏提示里的「下载」，或在「设置 → 系统与浏览器」里下载，保存在 `%LOCALAPPDATA%\transpaper\cache\ocr-models`；也会查找 `READER_OCR_MODELS`、`~/.cache/reader-ocr/models` 与本机安装的 Darkline。没有模型时回退至 Windows 自带识别（需要系统装有英文识别包，对歪斜或低清扫描件效果相对有限）。扫描页译文采用纸色覆盖原文后回填，无法做到矢量级无损。

---

## 许可

本项目采用 [MIT 许可证](LICENSE) 开源。主要依赖许可如下：

- [Darkline](https://github.com/anomalyco/darkline)：MIT 或 Apache-2.0
- [GPUI Kit](https://github.com/longbridge/gpui-kit)：Apache-2.0
- [Lucide](https://lucide.dev/)：ISC

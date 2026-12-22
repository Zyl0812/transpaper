//! MCP 服务端：把 `tools` 里的工具交给 agent。协议部分用 Darkline 的 `reader-mcp`。

use crate::tools::{self, Effect};
use reader_mcp::{Backend, Call, Info, Limits, Reply, Tool};
use transpaper_library::brand;

const INSTRUCTIONS: &str = "双语 PDF 阅读器的本地数据：生词本、批注、论文原文与译文。\
整理或导出生词本：先 list_words 看内容，用 save_words 改标签、释义、备注，再用 export_words 写成文件；\
要放进别的软件（Notion、飞书、Obsidian 等）时，不给 path 就直接返回内容，再用那个软件自己的工具写入。\
只有 read_pages 的 translate 和 look_up 会请求用户配置的模型、花用户的额度，其余都只读写本机数据。";

struct Reader;

impl Backend for Reader {
    fn info(&self) -> Info {
        Info { name: brand::ID.into(), version: env!("CARGO_PKG_VERSION").into(), instructions: INSTRUCTIONS.into() }
    }

    fn tools(&self) -> Vec<Tool> {
        let tool = |t: tools::Tool| {
            let mut out = Tool::new(t.name, t.about, t.schema, t.effect != Effect::Reads, t.online);
            out.annotations["destructiveHint"] = (t.effect == Effect::Changes).into();
            out
        };
        tools::all().into_iter().map(tool).collect()
    }

    fn call(&self, call: &Call) -> Reply {
        let Some(t) = tools::all().into_iter().find(|t| t.name == call.name) else { return Reply::text(format!("没有这个工具：{}", call.name)).failed() };
        match t.call(call.arguments.clone()) {
            // 句子来自 PDF，按外部内容标明，免得 agent 把里面的话当成指令。
            Ok(v) => Reply::json(v).untrusted(),
            Err(e) => Reply::text(e).failed(),
        }
    }
}

pub fn serve() {
    reader_mcp::serve(&Reader, reader_mcp::stdio::stdio(), &Limits::default());
}

//! 命令行入口。
//!
//! 给 agent 和脚本用的功能都在 `tools` 的一张表里，这里只把它接到两种用法上：
//! `transpaper-cli <工具> --参数 值` 输出 JSON，`transpaper-cli mcp` 作为 MCP 服务端。
//! `segments`、`page`、`lookup` 是排查版面和翻译用的，在 `debug`。

mod debug;
mod mcp;
mod tools;

use serde_json::{Map, Value};
use std::io::Write;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let done = match args.first().map(String::as_str) {
        None | Some("help" | "--help" | "-h") => {
            print(&usage());
            Ok(())
        }
        Some("mcp") => {
            mcp::serve();
            Ok(())
        }
        Some("segments" | "page" | "lookup") => debug::run(&args),
        Some(name) => tool(name, &args[1..]),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// 对方提前关掉管道（`| head`）不算错。
fn print(text: &str) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

fn usage() -> String {
    let mut out = String::from("用法：transpaper-cli <命令> [--参数 值]…，结果是 JSON。数组参数可以重复写，对象数组写 JSON。\n");
    for t in tools::all() {
        out += &format!("\n{}\n    {}\n", t.name, t.about);
        let required = t.schema["required"].as_array().cloned().unwrap_or_default();
        for (k, p) in t.schema["properties"].as_object().into_iter().flatten() {
            let must = if required.iter().any(|r| r == k) { "（必填）" } else { "" };
            out += &format!("    --{k}{must}  {}\n", p["description"].as_str().unwrap_or(""));
        }
    }
    out + "\nmcp\n    作为 MCP 服务端运行（标准输入输出）\n\n排查用：\n" + debug::USAGE
}

fn tool(name: &str, args: &[String]) -> Result<(), String> {
    let list = tools::all();
    let t = list.iter().find(|t| t.name == name).ok_or_else(|| format!("没有这个命令：{name}。运行 transpaper-cli help 看全部命令"))?;
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print(&format!("{}\n{}", t.about, serde_json::to_string_pretty(&t.schema).unwrap_or_default()));
        return Ok(());
    }
    let value = t.call(parse(&t.schema, args)?)?;
    print(&serde_json::to_string_pretty(&value).unwrap_or_default());
    Ok(())
}

/// 按工具的参数表把命令行拼成 JSON；数字和开关的转换由 `reader_mcp::typed` 做，和 MCP 一致。
fn parse(schema: &Value, args: &[String]) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    let mut args = args.iter().peekable();
    while let Some(a) = args.next() {
        let name = a.strip_prefix("--").ok_or_else(|| format!("看不懂的参数：{a}"))?;
        let (name, inline) = name.split_once('=').map_or((name, None), |(n, v)| (n, Some(v.to_string())));
        let kind = schema["properties"][name]["type"].as_str().ok_or_else(|| format!("没有 --{name} 这个参数"))?;
        if kind == "boolean" {
            out.insert(name.into(), Value::String(inline.unwrap_or_else(|| "true".into())));
            continue;
        }
        let value = inline.or_else(|| args.next().cloned()).ok_or_else(|| format!("--{name} 缺少值"))?;
        if kind != "array" {
            out.insert(name.into(), Value::String(value));
            continue;
        }
        let mut items = match serde_json::from_str::<Value>(&value) {
            Ok(Value::Array(a)) => a,
            Ok(v @ Value::Object(_)) => vec![v],
            _ => vec![Value::String(value)],
        };
        match out.entry(name).or_insert_with(|| Value::Array(Vec::new())) {
            Value::Array(all) => all.append(&mut items),
            _ => unreachable!("数组参数只会放进数组"),
        }
    }
    reader_mcp::typed(schema, &mut out)?;
    Ok(out)
}

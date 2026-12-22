//! 给 exe 嵌入图标和版本信息：任务栏、“打开方式”和设为默认后的 PDF 文件都用它们。

#[path = "../../crates/library/src/brand.rs"]
mod brand;

fn main() {
    println!("cargo:rerun-if-changed=icons/app.ico");
    println!("cargo:rerun-if-changed=../../crates/library/src/brand.rs");
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    let var = |k: &str| std::env::var(k).expect(k);
    let icon = format!("{}/icons/app.ico", var("CARGO_MANIFEST_DIR")).replace('\\', "/");
    let version = var("CARGO_PKG_VERSION");
    let numbers = format!("{},0", version.replace('.', ","));
    // GPUI 用编号 1 的图标作窗口图标。
    let script = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
{{
  BLOCK "StringFileInfo" {{ BLOCK "040904b0" {{
    VALUE "FileDescription", "{name}"
    VALUE "ProductName", "{name}"
    VALUE "InternalName", "{id}"
    VALUE "OriginalFilename", "{id}.exe"
    VALUE "FileVersion", "{version}"
    VALUE "ProductVersion", "{version}"
  }} }}
  BLOCK "VarFileInfo" {{ VALUE "Translation", 0x409, 1200 }}
}}
"#,
        name = brand::NAME,
        id = brand::ID,
    );
    let file = std::path::Path::new(&var("OUT_DIR")).join("app.rc");
    std::fs::write(&file, script).expect("写资源脚本");
    embed_resource::compile(&file, embed_resource::NONE).manifest_required().expect("编译资源");
}

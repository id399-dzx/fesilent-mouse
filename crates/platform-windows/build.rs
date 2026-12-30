//! 把手机屏的驱动编进程序（F-1124）。文件由 CI 按固定的 SHA256 取来，放在 `FESILENT_PHONE_DRIVER_DIR` 里；
//! 没设这个变量（本机开发、交叉编译）就不带驱动，装的时候会说明。

use std::path::Path;

const VAR: &str = "FESILENT_PHONE_DRIVER_DIR";
const FILES: [&str; 3] = ["MttVDD.inf", "mttvdd.cat", "MttVDD.dll"];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed={VAR}");
    let mut list = String::from("pub(super) const FILES: &[(&str, &[u8])] = &[\n");
    if let Some(dir) = std::env::var_os(VAR).filter(|dir| !dir.is_empty()) {
        for name in FILES {
            let path = Path::new(&dir).join(name);
            // 说了要带却少一个，就让构建失败，免得发出去一个装不上的
            let path = path
                .canonicalize()
                .map_err(|error| format!("{VAR} 里读不到 {name}：{error}"))?;
            println!("cargo:rerun-if-changed={}", path.display());
            list += &format!("    ({name:?}, include_bytes!({path:?})),\n");
        }
    }
    list += "];\n";
    let out = std::env::var("OUT_DIR")?;
    std::fs::write(Path::new(&out).join("phone_driver.rs"), list)?;
    Ok(())
}

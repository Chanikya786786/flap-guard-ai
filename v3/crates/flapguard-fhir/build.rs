use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let lock_path = manifest_dir.join("..").join("..").join("Cargo.lock");
    println!("cargo:rerun-if-changed={}", lock_path.display());

    let mut crates: Vec<(String, String)> = Vec::new();
    if let Ok(text) = fs::read_to_string(&lock_path) {
        let mut in_pkg = false;
        let mut cur_name: Option<String> = None;
        let mut cur_ver: Option<String> = None;

        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line == "[[package]]" {
                if let (Some(n), Some(v)) = (cur_name.take(), cur_ver.take()) {
                    crates.push((n, v));
                }
                in_pkg = true;
                continue;
            }
            if !in_pkg {
                continue;
            }
            if let Some(rest) = line.strip_prefix("name = \"")
                && let Some(val) = rest.strip_suffix('"')
            {
                cur_name = Some(val.to_owned());
            } else if let Some(rest) = line.strip_prefix("version = \"")
                && let Some(val) = rest.strip_suffix('"')
            {
                cur_ver = Some(val.to_owned());
            }
        }
        if let (Some(n), Some(v)) = (cur_name, cur_ver) {
            crates.push((n, v));
        }
    }

    crates.sort();
    crates.dedup();

    let mut out = String::from("pub const LOCKFILE_CRATES: &[(&str, &str)] = &[\n");
    for (name, ver) in &crates {
        let n_esc = name.replace('\\', "\\\\").replace('"', "\\\"");
        let v_esc = ver.replace('\\', "\\\\").replace('"', "\\\"");
        out.push_str(&format!("    (\"{n_esc}\", \"{v_esc}\"),\n"));
    }
    out.push_str("];\n");

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap_or_default());
    let dest = out_dir.join("lockfile_inventory.rs");
    if let Err(err) = fs::write(&dest, out) {
        panic!("Failed writing lockfile_inventory.rs: {err}");
    }
}

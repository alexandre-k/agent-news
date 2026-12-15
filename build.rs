//! Embeds static/agent/** (the agent network, its browser runtime and the site's
//! actions) into the binary, as `AGENT_FILES: &[(path, bytes)]`, so the service ships
//! as one file like the rest of the page.

use std::fs;
use std::path::{Path, PathBuf};

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir).expect("static/agent").flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("static/agent");
    println!("cargo:rerun-if-changed=static/agent");
    let mut files = vec![];
    walk(&root, &mut files);
    let mut code = String::from("pub static AGENT_FILES: &[(&str, &[u8])] = &[\n");
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
        let rel = f.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        if rel.ends_with(".hocon") || rel.ends_with(".md") {
            continue;
        }
        code.push_str(&format!("    ({rel:?}, include_bytes!({:?})),\n", f.display().to_string()));
    }
    code.push_str("];\n");
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("agent_files.rs");
    fs::write(out, code).unwrap();
}

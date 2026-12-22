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

/// The commit this binary is built from: `ALTERA_COMMIT` (the container build
/// passes it, since its context has no .git), else `git rev-parse HEAD`, else "dev".
fn commit() -> String {
    println!("cargo:rerun-if-env-changed=ALTERA_COMMIT");
    if let Ok(c) = std::env::var("ALTERA_COMMIT") {
        let c = c.trim().to_lowercase();
        if !c.is_empty() && c.len() <= 40 && c.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return c;
        }
    }
    let git = std::process::Command::new("git").args(["rev-parse", "HEAD"]).output();
    if let Ok(o) = git
        && o.status.success()
    {
        println!("cargo:rerun-if-changed=.git/HEAD");
        return String::from_utf8_lossy(&o.stdout).trim().to_string();
    }
    "dev".into()
}

fn main() {
    println!("cargo:rustc-env=ALTERA_COMMIT={}", commit());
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
    // The settings panel is the npm package connect-llm-provider (package.json, installed
    // with `npm ci`), served as agent/connect-llm-provider/*.js.
    let pkg = Path::new(env!("CARGO_MANIFEST_DIR")).join("node_modules/connect-llm-provider/src");
    println!("cargo:rerun-if-changed=package-lock.json");
    println!("cargo:rerun-if-changed={}", pkg.display());
    let mut panel: Vec<_> = fs::read_dir(&pkg)
        .unwrap_or_else(|_| panic!("{} is missing: run `npm ci`", pkg.display()))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "js"))
        .collect();
    panel.sort();
    for f in &panel {
        let name = f.file_name().unwrap().to_string_lossy();
        code.push_str(&format!("    (\"connect-llm-provider/{name}\", include_bytes!({:?})),\n", f.display().to_string()));
    }
    code.push_str("];\n");
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("agent_files.rs");
    fs::write(out, code).unwrap();
}

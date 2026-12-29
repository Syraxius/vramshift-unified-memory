mod abi;
mod archive;
mod blocks;
mod download;
mod evidence;
mod models;
mod stack;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value as V};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};
use vramshift_contracts::{MANIFEST, PROTOCOL, RELEASE};
mod compare;
mod notices;
mod package;
mod pair;
mod paired;
mod smoke;

fn read(path: &Path) -> Result<V> {
    Ok(serde_json::from_slice(
        &fs::read(path).with_context(|| format!("Missing {}", path.display()))?,
    )?)
}
fn write(path: &Path, value: &V) -> Result<()> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p)?;
    }
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    fs::write(path, bytes)?;
    Ok(())
}
fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn main() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    if env::current_exe()?.file_stem() == Some(std::ffi::OsStr::new("nvidia-smi")) {
        return smoke::drivers::probe();
    }
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["download", source, rev, kind, dest] => {
            download::fetch(source, rev, kind, Path::new(dest))
        }
        ["help"] | ["--help"] => {
            println!("{}", include_str!("../usage.txt"));
            Ok(())
        }
        ["abi", include] => abi::generate(Path::new(include)),
        ["evidence"] => evidence::verify(),
        ["stack", args @ ..] => stack::run(args),
        ["blocks", ptx, model, depth] => {
            blocks::run(Path::new(ptx), Path::new(model), depth.parse()?)
        }
        ["compare", args @ ..] => compare::run(args),
        ["overlap", args @ ..] => compare::overlap::run(args),
        ["paired", path] => {
            println!("{}", paired::summarize(&read(Path::new(path))?)?);
            Ok(())
        }
        ["models", name, folder] => models::fetch(name, Path::new(folder)),
        ["inspect", file, rev] => archive::inspect(Path::new(file), rev, None),
        ["extract", file, rev, dest] => {
            archive::inspect(Path::new(file), rev, Some(Path::new(dest)))
        }
        ["pair", rest @ ..] => {
            let (expect, args) = match rest {
                ["--co-resident", tail @ ..] => (pair::Expect::Together, tail),
                _ => (pair::Expect::Handoff, rest),
            };
            let [kit, server, model, context] = args else {
                bail!("Expected KIT LLAMA_SERVER GGUF CONTEXT")
            };
            pair::run(
                Path::new(kit),
                Path::new(server),
                Path::new(model),
                context.parse()?,
                expect,
            )
        }
        ["manifest", dir, rev] => package::manifest(Path::new(dir), rev),
        ["archive", dir, out] => package::archive(Path::new(dir), Path::new(out)),
        ["verify", dir] => {
            package::verify(Path::new(dir)).map(|_| println!("Verified staged files"))
        }
        ["notices", target, out] => notices::generate(Path::new("."), target, Path::new(out)),
        ["smoke", dir] => smoke::test(Path::new(dir)),
        ["--fixture"] => smoke::fixture(),
        ["--port", port] => smoke::drivers::serve(port.parse()?),
        #[cfg(windows)]
        ["--gate", rest @ ..] => smoke::drivers::windows::worker(rest),
        ["drivers", kit] => smoke::drivers::test(Path::new(kit)),
        ["version"] => {
            println!("{RELEASE}");
            Ok(())
        }
        _ => bail!("Run vramshift-lab help for usage."),
    }
}
fn hash_file(path: &Path) -> Result<String> {
    let mut h = Sha256::new();
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    let mut buf = vec![0; 1024 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

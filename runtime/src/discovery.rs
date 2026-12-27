//! Optional local inventory for the explicit CLI. Never reads app settings,
//! runs a candidate, descends through links, or writes a catalog.
use super::*;
use std::collections::{BTreeMap, HashSet, VecDeque};
const LIMIT_DIRS: usize = 1800;
const LIMIT_ENTRIES: usize = 40000;
const SKIP: &[&str] = &[
    "models",
    "input",
    "output",
    "logs",
    "venv",
    "node_modules",
    "site-packages",
    "custom_nodes",
    "cache",
    "__pycache__",
    "user",
    "temp",
    "target",
];
const BINARIES: &[(&str, &str, Option<&str>)] = &[
    ("llama-server", "llama.cpp", Some("llama")),
    ("basalt", "Basalt", Some("basalt")),
    ("basalt-rtx40", "Basalt", Some("basalt")),
    ("comfyui", "ComfyUI Desktop", None),
    ("vllm", "vLLM", None),
    ("ollama", "Ollama", None),
    ("koboldcpp", "KoboldCpp", None),
    ("sd-cli", "stable-diffusion.cpp", None),
];
fn plain(p: &Path, is_dir: bool) -> bool {
    let Ok(m) = p.symlink_metadata() else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    if is_dir {
        m.is_dir()
    } else {
        m.is_file()
    }
}
fn local(p: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(p.components().next(),Some(Component::Prefix(x)) if matches!(x.kind(),Prefix::Disk(_)))
        {
            return false;
        }
    }
    p.is_absolute() && p.ancestors().all(|d| plain(d, true))
}
fn scan(roots: Vec<PathBuf>, path: Vec<PathBuf>) -> V {
    let mut partial = false;
    let mut seen = HashSet::new();
    let mut found = BTreeMap::new();
    let mut entries = 0;
    let mut record = |p: PathBuf, name: &str, adapter: Option<&str>| {
        if plain(&p, false) {
            found.insert((name.to_owned(),p.clone()),json!({"name":name,"path":p,"adapter_hint":adapter,"state":if adapter.is_some(){"needs_launch_settings"}else{"integration_unverified"}}));
        }
    };
    for dir in path.into_iter().filter(|d| local(d)).take(256) {
        for (stem, name, a) in BINARIES {
            record(
                dir.join(format!("{stem}{}", env::consts::EXE_SUFFIX)),
                name,
                *a,
            );
        }
    }
    let mut pending = roots
        .into_iter()
        .filter(|p| local(p))
        .map(|p| (p, 0))
        .collect::<VecDeque<_>>();
    'folders: while let Some((dir, level)) = pending.pop_front() {
        if seen.len() >= LIMIT_DIRS {
            partial = true;
            break;
        }
        if !seen.insert(dir.clone()) || !plain(&dir, true) {
            continue;
        }
        if plain(&dir.join("comfy"), true) {
            record(dir.join("main.py"), "ComfyUI", Some("comfy"));
        }
        record(dir.join("local_basalt.py"), "Basalt bridge", Some("basalt"));
        let Ok(list) = dir.read_dir() else {
            partial = true;
            continue;
        };
        for entry in list {
            entries += 1;
            if entries > LIMIT_ENTRIES {
                partial = true;
                break 'folders;
            }
            let Ok(entry) = entry else {
                partial = true;
                continue;
            };
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if plain(&entry.path(), true) {
                if level < 5 && !name.starts_with('.') && !SKIP.contains(&name.as_str()) {
                    pending.push_back((entry.path(), level + 1));
                }
            } else if let Some(stem) = name.strip_suffix(env::consts::EXE_SUFFIX) {
                if let Some((_, app, a)) = BINARIES.iter().find(|b| b.0 == stem) {
                    record(entry.path(), app, *a);
                }
            }
        }
    }
    json!({"schema":1,"partial":partial,"folders":seen.len(),"candidates":found.into_values().collect::<Vec<_>>()})
}
pub fn run(args: &[String]) -> Result<V> {
    let mut roots = Vec::new();
    let mut path = vec![];
    for pair in args.chunks(2) {
        ensure!(
            pair.len() == 2 && pair[0] == "--root" && !pair[1].is_empty(),
            "Use discover [--root FOLDER]"
        );
        roots.push(std::path::absolute(&pair[1])?);
    }
    if roots.is_empty() {
        if let Some(home) =
            env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
        {
            for name in [
                "Apps",
                "AI",
                "ComfyUI",
                "llama.cpp",
                "workspace",
                "Applications",
                "Downloads/Apps",
                ".local/bin",
                ".local/opt",
            ] {
                roots.push(home.join(name));
            }
        }
        if cfg!(windows) {
            for k in ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"] {
                if let Some(dir) = env::var_os(k) {
                    let p = PathBuf::from(dir);
                    roots.push(if k == "LOCALAPPDATA" {
                        p.join("Programs")
                    } else {
                        p
                    });
                }
            }
        } else {
            roots.extend([PathBuf::from("/opt"), PathBuf::from("/usr/local/bin")]);
        }
        path = env::split_paths(&env::var_os("PATH").unwrap_or_default()).collect();
    }
    Ok(scan(roots, path))
}
#[test]
fn bounded_metadata_only() -> Result<()> {
    let d = tempfile::tempdir()?;
    let p = d.path();
    let exe = format!("llama-server{}", env::consts::EXE_SUFFIX);
    for sub in ["app", "models", ".cache"] {
        fs::create_dir(p.join(sub))?;
        fs::write(p.join(sub).join(&exe), "not executable")?;
    }
    fs::create_dir(p.join("comfy"))?;
    fs::write(p.join("main.py"), "")?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(p.join("models"), p.join("link"))?;
    let v = scan(vec![p.to_owned(), p.to_owned()], vec![p.join("app")]);
    assert_eq!(v["candidates"].as_array().unwrap().len(), 2);
    assert_eq!(v["partial"], false);
    assert!(run(&["--root".into()]).is_err());
    Ok(())
}

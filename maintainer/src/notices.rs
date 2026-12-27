use super::*;
use std::collections::{BTreeMap, HashSet};

pub fn generate(root: &Path, target: &str, out: &Path) -> Result<()> {
    let mut seen = HashSet::new();
    let mut packages = Vec::new();
    for manifest in ["desktop/src-tauri/Cargo.toml", "runtime/Cargo.toml"] {
        let output = Command::new("cargo")
            .current_dir(root)
            .args([
                "metadata",
                "--locked",
                "--manifest-path",
                manifest,
                "--format-version",
                "1",
                "--filter-platform",
                target,
            ])
            .output()?;
        ensure!(
            output.status.success(),
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let meta: V = serde_json::from_slice(&output.stdout)?;
        for p in meta["packages"]
            .as_array()
            .context("Missing dependency metadata")?
        {
            if p["source"].is_null() || !seen.insert(p["id"].clone()) {
                continue;
            }
            let dir = Path::new(
                p["manifest_path"]
                    .as_str()
                    .context("Missing dependency path")?,
            )
            .parent()
            .context("Invalid dependency path")?;
            packages.push(("cargo", p.clone(), dir.to_path_buf()));
        }
    }
    let desktop = root.join("desktop");
    let npm = read(&desktop.join("package-lock.json"))?;
    for (name, record) in npm["packages"]
        .as_object()
        .context("Missing npm packages")?
    {
        if name.is_empty() || record["dev"] == true || record["optional"] == true {
            continue;
        }
        let dir = desktop.join(name);
        packages.push(("npm", read(&dir.join("package.json"))?, dir));
    }
    let resources = root.join("packaging/licenses");
    let index = read(&resources.join("index.json"))?;
    let mut deps = Vec::new();
    let mut texts = BTreeMap::new();
    for (source, p, path) in packages {
        let mut refs = vec![];
        let mut entries = fs::read_dir(path)?
            .map(|e| e.map(|v| v.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        entries.sort();
        for file in entries {
            let key = file
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_ascii_lowercase();
            if !file.is_file()
                || !["license", "notice", "copying", "copyright"]
                    .iter()
                    .any(|part| key.starts_with(part))
            {
                continue;
            }
            let text = String::from_utf8_lossy(&fs::read(&file)?)
                .replace("\r\n", "\n")
                .trim()
                .to_owned();
            let hash = digest(text.as_bytes());
            texts.insert(hash.clone(), text);
            refs.push(hash);
        }
        let name = p["name"].as_str().context("Missing package name")?;
        let version = p["version"].as_str().context("Missing version")?;
        let mut dep =
            json!({"manager":source,"name":name,"version":version,"declared":p["license"]});
        if refs.is_empty() {
            let key = format!("{name}-{version}");
            let override_ = &index[&key];
            ensure!(
                source == "cargo" && override_.is_object(),
                "Review missing license for {key}"
            );
            let raw = fs::read(
                resources.join(override_["file"].as_str().context("Missing license path")?),
            )?;
            let hash = digest(&raw);
            ensure!(
                override_["sha256"] == hash,
                "Unexpected license digest for {key}"
            );
            refs.push(hash.clone());
            texts.insert(hash, String::from_utf8(raw)?);
            dep["source_archive"] = override_["source"].clone();
            dep["notice_url"] = override_["notice_url"].clone();
        } else if source == "cargo" {
            dep["source_archive"] = json!(format!(
                "https://crates.io/api/v1/crates/{name}/{version}/download"
            ));
        }
        dep["texts"] = json!(refs);
        deps.push(dep);
    }
    println!("{} dependencies, {} notice texts", deps.len(), texts.len());
    write(
        out,
        &json!({"target":target,"dependencies":deps,"notices":texts}),
    )
}

//! Only explicit fixture downloads. Pin the list in the binary and publish
//! verified bytes without replacing an existing file, including on a race.
use super::*;
pub fn fetch(name: &str, folder: &Path) -> Result<()> {
    let data: V = serde_json::from_str(match name {
        "wan" => include_str!("../../workflows/wan-models.json"),
        "i2v" => include_str!("../../workflows/i2v-models.json"),
        "qwen" => include_str!("../../workflows/qwen-models.json"),
        _ => bail!("Choose wan, i2v or qwen"),
    })?;
    fs::create_dir_all(folder)?;
    let root = folder.canonicalize()?;
    for entry in data
        .as_array()
        .or_else(|| data["files"].as_array())
        .context("Invalid file list")?
    {
        let (p, n, sha, url) = if entry.is_object() {
            (
                entry["path"].as_str().unwrap(),
                entry["bytes"].as_u64().unwrap(),
                entry["sha256"].as_str().unwrap(),
                entry["url"].as_str().unwrap().to_owned(),
            )
        } else {
            let path = entry[0].as_str().unwrap();
            let url = format!(
                "https://huggingface.co/{}/resolve/{}/split_files/{path}",
                data["repo"].as_str().unwrap(),
                data["revision"].as_str().unwrap()
            );
            (
                path,
                entry[1].as_u64().unwrap(),
                entry[2].as_str().unwrap(),
                url,
            )
        };
        ensure!(
            url.starts_with("https://huggingface.co/")
                && Path::new(p)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
        );
        let dest = root.join(p);
        fs::create_dir_all(dest.parent().unwrap())?;
        ensure!(dest.parent().unwrap().canonicalize()?.starts_with(&root) && !dest.is_symlink());
        let part = dest.with_extension("part");
        let temp = if dest.exists() { &dest } else { &part };
        ensure!(!temp.is_symlink() && (!temp.exists() || temp.is_file()));
        if temp == &part && fs::metadata(&part).map_or(0, |m| m.len()) < n {
            ensure!(
                Command::new("curl")
                    .args([
                        "-q",
                        "--proto",
                        "=https",
                        "-fsSL",
                        "-C",
                        "-",
                        "--retry",
                        "4",
                        "--speed-time",
                        "90",
                        "--speed-limit",
                        "1024",
                        "-o"
                    ])
                    .arg(&part)
                    .arg(url)
                    .status()?
                    .success(),
                "Incomplete download"
            );
        }
        ensure!(
            temp.metadata()?.len() == n && hash_file(temp)? == sha,
            "Wrong bytes for {p}"
        );
        if temp == &part {
            fs::hard_link(&part, &dest)?;
            fs::remove_file(&part)?;
        }
        println!("Verified {p}");
    }
    Ok(())
}

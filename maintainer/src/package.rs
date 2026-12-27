//! Validate the whole staged tree before and after archiving.
use super::*;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
};
use walkdir::WalkDir;
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};
fn inventory(dir: &Path) -> Result<BTreeMap<String, String>> {
    let mut files = BTreeMap::new();
    let mut folded = std::collections::BTreeSet::new();
    for item in WalkDir::new(dir).min_depth(1) {
        let entry = item?;
        if entry.file_type().is_dir() {
            continue;
        }
        ensure!(entry.file_type().is_file(), "Non-regular member.");
        let key = entry
            .path()
            .strip_prefix(dir)?
            .to_str()
            .context("Invalid member name")?
            .replace(std::path::MAIN_SEPARATOR, "/");
        ensure!(
            !key.contains(['\\', ':']) && folded.insert(key.to_lowercase()),
            "Ambiguous member path."
        );
        if key == "manifest.json" || key == "Setup.exe" {
            continue;
        }
        ensure!(
            ![".py", ".pyw", ".pyc", ".pyo", ".pyi", ".ipynb"]
                .iter()
                .any(|ext| key.to_ascii_lowercase().ends_with(ext)),
            "Host integration in core kit"
        );
        files.insert(key, digest(&fs::read(entry.path())?));
    }
    ensure!(!files.is_empty(), "Empty kit");
    Ok(files)
}
pub fn manifest(dir: &Path, rev: &str) -> Result<()> {
    let files = inventory(dir)?;
    write(
        &dir.join("manifest.json"),
        &json!({"schema":MANIFEST,"controller":"rust-v2","protocol":PROTOCOL,"version":RELEASE,"revision":rev,"files":files}),
    )
}
pub fn verify(dir: &Path) -> Result<V> {
    let m = read(&dir.join("manifest.json"))?;
    ensure!(
        m["schema"] == MANIFEST
            && m["protocol"] == PROTOCOL
            && m["version"] == RELEASE
            && m["controller"] == "rust-v2",
        "Incompatible kit"
    );
    ensure!(
        m["files"] == json!(inventory(dir)?),
        "Manifest does not match the entire runtime."
    );
    Ok(m)
}
pub fn archive(dir: &Path, dest: &Path) -> Result<()> {
    let m = verify(dir)?;
    let mut members: Vec<_> = m["files"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    members.extend(["manifest.json", "Setup.exe"]);
    members.sort_unstable();
    let mut file =
        tempfile::NamedTempFile::new_in(dest.parent().context("Missing output folder")?)?;
    let mut zip = ZipWriter::new(&mut file);
    for name in &members {
        zip.start_file(
            *name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )?;
        std::io::copy(&mut fs::File::open(dir.join(name))?, &mut zip)?;
    }
    zip.finish()?.flush()?;
    let mut zip = ZipArchive::new(file.reopen()?)?;
    ensure!(zip.len() == members.len(), "Unexpected member count");
    for (i, path) in members.iter().enumerate() {
        let mut member = zip.by_index(i)?;
        ensure!(
            member.name() == *path && member.enclosed_name().is_some(),
            "Unexpected member name"
        );
        let mut bytes = vec![];
        member.read_to_end(&mut bytes)?;
        ensure!(
            fs::read(dir.join(path))? == bytes,
            "Archive content mismatch"
        );
        if let Some(hash) = m["files"][path].as_str() {
            ensure!(digest(&bytes) == hash, "Staging changed during packaging");
        }
    }
    drop(zip);
    file.persist(dest)?;
    Ok(())
}
#[test]
fn kit_round_trip_detects_substitution_and_extras() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("stage");
    fs::create_dir(&dir)?;
    fs::write(dir.join("a"), "content")?;
    fs::write(dir.join("Setup.exe"), "installer")?;
    manifest(&dir, "test")?;
    archive(&dir, &temp.path().join("kit.zip"))?;
    fs::write(dir.join("a"), "unexpected")?;
    assert!(verify(&dir).is_err());
    fs::write(dir.join("a"), "content")?;
    fs::write(dir.join("extra"), "")?;
    assert!(verify(&dir).is_err());
    assert!(manifest(temp.path().join("empty").as_path(), "test").is_err());
    Ok(())
}

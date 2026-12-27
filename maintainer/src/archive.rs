//! Extract into an empty sibling directory. No archive-controlled links,
//! device names or overwrites. Callers verify provenance before extraction.
use super::*;
use flate2::read::GzDecoder;
use std::{collections::HashSet, io::Read};
const MAX: u64 = 1024 * 1024 * 1024;
fn member(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && name.len() < 512,
        "Invalid member length"
    );
    for component in name.split('/') {
        ensure!(
            !component.is_empty()
                && !component.ends_with(['.', ' '])
                && component
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b" .-_+".contains(&b)),
            "Unsafe archive member {name}"
        );
        let stem = component
            .split('.')
            .next()
            .unwrap()
            .trim()
            .to_ascii_lowercase();
        ensure!(
            !matches!(&*stem, "con" | "prn" | "aux" | "nul")
                && !(stem.len() == 4
                    && stem.ends_with(|c: char| c.is_ascii_digit())
                    && (stem.starts_with("com") || stem.starts_with("lpt"))),
            "Reserved path"
        );
    }
    Ok(())
}
struct Stage<'a> {
    dir: &'a Path,
    names: HashSet<String>,
    left: u64,
}
impl Stage<'_> {
    fn accept(&mut self, name: &str, size: u64, exec: bool, mut source: impl Read) -> Result<()> {
        member(name)?;
        ensure!(
            self.names.len() < 4096 && self.names.insert(name.to_ascii_lowercase()),
            "Duplicate archive path"
        );
        self.left = self.left.checked_sub(size).context("Package too large")?;
        let path = self.dir.join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        let mut out = fs::File::create_new(&path)?;
        ensure!(
            std::io::copy(&mut source.by_ref().take(size + 1), &mut out)? == size,
            "Truncated archive"
        );
        #[cfg(unix)]
        if exec {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        }
        #[cfg(windows)]
        let _ = exec;
        Ok(())
    }
}
fn extract(archive: &Path, dir: &Path, rev: &str) -> Result<V> {
    let input = fs::File::open(archive)?;
    ensure!(input.metadata()?.len() <= MAX, "Package too large");
    let mut stage = Stage {
        dir,
        names: HashSet::new(),
        left: MAX,
    };
    let windows = archive.extension().is_some_and(|ext| ext == "zip");
    if windows {
        let mut zip = zip::ZipArchive::new(input)?;
        for i in 0..zip.len() {
            let entry = zip.by_index(i)?;
            ensure!(entry.is_file() && !entry.is_symlink(), "Expected ZIP file");
            let name = entry.name().to_owned();
            stage.accept(&name, entry.size(), false, entry)?;
        }
    } else {
        let mut tar = tar::Archive::new(GzDecoder::new(input).take(MAX + 8 * 1024 * 1024));
        for e in tar.entries()? {
            let e = e?;
            let path = e.path_bytes();
            let name = std::str::from_utf8(&path)?
                .strip_prefix("vramshift-linux-x64/")
                .context("Bad archive root")?
                .to_owned();
            if e.header().entry_type().is_dir() {
                if !name.is_empty() {
                    member(name.trim_end_matches('/'))?;
                }
                continue;
            }
            ensure!(e.header().entry_type().is_file(), "Expected tar file");
            stage.accept(&name, e.size(), e.header().mode()? & 0o111 != 0, e)?;
        }
    }
    let manifest = package::verify(dir)?;
    ensure!(manifest["revision"] == rev, "Unexpected source revision");
    let required = if windows {
        [
            "Setup.exe",
            "VRAMShift.exe",
            "vramshiftctl.exe",
            "build/nvsb-apps.dll",
            "build/vramshift-policy.exe",
        ]
    } else {
        [
            "vramshift-run",
            "VRAMShift",
            "vramshiftctl",
            "build/vramshift-auto.so",
            "build/vramshift-policy",
        ]
    };
    for name in required
        .into_iter()
        .chain(["build/worker.id", "LICENSE", "NOTICE"])
    {
        ensure!(dir.join(name).is_file(), "Missing {name}");
    }
    ensure!(windows || !dir.join("Setup.exe").exists());
    Ok(manifest)
}
pub fn inspect(file: &Path, rev: &str, dest: Option<&Path>) -> Result<()> {
    let checksum = fs::read_to_string(format!("{}.sha256", file.display()))?;
    let hash = hash_file(file)?;
    ensure!(
        checksum.split_whitespace().collect::<Vec<_>>()
            == [
                &hash,
                file.file_name()
                    .and_then(|s| s.to_str())
                    .context("Invalid archive filename")?
            ],
        "Archive checksum mismatch"
    );
    let parent = dest
        .and_then(|p| p.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let tmp = tempfile::tempdir_in(parent)?;
    let m = extract(file, tmp.path(), rev)?;
    if let Some(path) = dest {
        ensure!(!path.try_exists()?, "Choose a new destination");
        fs::rename(tmp.path(), path)?;
        let _ = tmp.keep();
    }
    println!(
        "{}",
        json!({"sha256":hash,"revision":rev,"files":m["files"].as_object().unwrap().len(),"version":RELEASE})
    );
    Ok(())
}
#[test]
fn no_archive_aliases() -> Result<()> {
    for s in [
        "",
        ".",
        "..",
        "../outside",
        "/a",
        "a\\b",
        "a//b",
        "a/../file",
        "C:/app",
        "x/CON.txt",
        "nul",
        "bad ",
        "file:meta",
        "com1.exe",
    ] {
        assert!(member(s).is_err(), "{s}");
    }
    let dir = tempfile::tempdir()?;
    let mut stage = Stage {
        dir: dir.path(),
        left: 9,
        names: HashSet::new(),
    };
    stage.accept("bin/A", 1, false, &b"x"[..])?;
    assert!(stage.accept("bin/a", 1, false, &b"a"[..]).is_err());
    assert!(stage.accept("bin/b", 10, false, std::io::empty()).is_err());
    assert!(stage.accept("bin/c", 3, false, &b"ab"[..]).is_err());
    Ok(())
}

//! Read-only download, provenance verification and staging. Never executes a
//! downloaded payload. Main and tag builds must attest the exact source SHA.
use super::*;
const REPO: &str = "Syraxius/vramshift-unified-memory";
const WORKFLOW: &str = ".github/workflows/check.yml";
fn gh(args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("gh")
        .args(args)
        .output()
        .context("GitHub CLI required")?;
    ensure!(
        out.status.success(),
        "GitHub {} failed. No unverified file was staged.",
        args[0]
    );
    Ok(out.stdout)
}
pub fn fetch(source: &str, rev: &str, kind: &str, dest: &Path) -> Result<()> {
    ensure!(
        rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit()) && !dest.try_exists()?,
        "Use an exact revision and new destination"
    );
    let name = match (cfg!(windows), kind) {
        (true, "kit") => "vramshift-windows-x64.zip",
        (true, "installer") => "VRAMShift-Setup-x64.exe",
        (false, "kit") => "vramshift-linux-x64.tar.gz",
        (false, "installer") => "vramshift-linux-amd64.deb",
        _ => bail!("Choose kit or installer"),
    };
    let folder = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let tmp = tempfile::tempdir_in(folder)?;
    let path = tmp.path().to_str().context("Invalid path")?;
    let checksum = format!("{name}.sha256");
    if source == "main" {
        let list: V = serde_json::from_slice(&gh(&[
            "run",
            "list",
            "-R",
            REPO,
            "-w",
            "check.yml",
            "-b",
            "main",
            "-e",
            "push",
            "--commit",
            rev,
            "-s",
            "success",
            "--json",
            "databaseId,headSha",
        ])?)?;
        let id = list[0]["databaseId"]
            .as_u64()
            .context("No successful main build")?
            .to_string();
        let run: V =
            serde_json::from_slice(&gh(&["api", &format!("repos/{REPO}/actions/runs/{id}")])?)?;
        ensure!(
            run["head_repository"]["full_name"] == REPO
                && run["head_branch"] == "main"
                && run["head_sha"] == rev
                && run["event"] == "push"
                && run["path"] == WORKFLOW
                && run["conclusion"] == "success",
            "Untrusted build"
        );
        let artifact = if kind == "installer" {
            if cfg!(windows) {
                "windows-installer"
            } else {
                "linux-installer"
            }
        } else if cfg!(windows) {
            "windows-development"
        } else {
            "linux-development"
        };
        gh(&[
            "run", "download", &id, "-R", REPO, "-n", artifact, "-D", path,
        ])?;
    } else {
        ensure!(
            source == format!("v{RELEASE}"),
            "Use the checkout for the requested tag"
        );
        let commit: V =
            serde_json::from_slice(&gh(&["api", &format!("repos/{REPO}/commits/{source}")])?)?;
        ensure!(commit["sha"] == rev, "Tag mismatch");
        gh(&[
            "release", "download", source, "-R", REPO, "-p", name, "-p", &checksum, "-D", path,
        ])?;
    }
    let file = tmp.path().join(name);
    gh(&[
        "attestation",
        "verify",
        file.to_str().unwrap(),
        "--repo",
        REPO,
        "--signer-workflow",
        &format!("{REPO}/{WORKFLOW}"),
        "--source-ref",
        "refs/heads/main",
        "--source-digest",
        rev,
        "--predicate-type",
        "https://slsa.dev/provenance/v1",
        "--deny-self-hosted-runners",
    ])?;
    if kind == "kit" {
        return archive::inspect(&file, rev, Some(dest));
    }
    let h = hash_file(&file)?;
    ensure!(
        fs::read_to_string(tmp.path().join(checksum))?
            .split_whitespace()
            .collect::<Vec<_>>()
            == [&h, name],
        "Checksum mismatch"
    );
    fs::create_dir(dest)?;
    fs::rename(file, dest.join(name))?;
    println!(
        "{}",
        json!({"revision":rev,"file":name,"sha256":h,"attestation_verified":true,"launched":false})
    );
    Ok(())
}

//! Per-account linux activation. Called only after conflict checks.
use super::*;
fn path(home: &Path) -> PathBuf {
    home.parent()
        .unwrap()
        .join("environment.d/90-vramshift.conf")
}
fn content(lib: &str) -> Result<String> {
    ensure!(
        !lib.contains(['\n', '\r', '\\', '"', '$', '%']),
        "Choose a simple installation path."
    );
    Ok(format!("# VRAMShift Unified Memory\n{TOOL}=\"{lib}\"\n"))
}
fn managed(file: &Path, text: &str, enable: bool) -> Result<()> {
    if let Some(existing) = read(file)? {
        if enable {
            ensure!(
                existing == text,
                "A different login setting already exists."
            );
        } else if existing == text {
            fs::remove_file(file)?;
        }
    } else if enable {
        let parent = file.parent().unwrap();
        fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        tmp.write_all(text.as_bytes())?;
        tmp.persist_noclobber(file)?;
    }
    Ok(())
}

fn live(home: &Path, lib: &str, dir: &Path, enable: bool) -> Result<()> {
    let config = home.parent().unwrap();
    let dir = dir.to_str().context("Use a UTF-8 installation path.")?;
    ensure!(
        lib.starts_with('/')
            && !lib.chars().any(char::is_control)
            && !lib.contains(['\'', ':', ';', '$', '"', '\\', '}', '{']),
        "Choose a simple installation path."
    );
    // LightDM, Bash over SSH and service wrappers can all use the same
    // idempotent session file. Leave profilers and custom loaders intact.
    let session = format!(
        r#"# VRAMShift Unified Memory
if [ -r '{lib}' ] && [ -z "${{LD_PRELOAD:-}}" ] && [ "${{CUDA_INJECTION64_PATH:-{lib}}}" = '{lib}' ]; then
    export CUDA_INJECTION64_PATH='{lib}'
    case ":${{LD_LIBRARY_PATH:-}}:" in
        *':{dir}:'*) ;;
        *) export LD_LIBRARY_PATH='{dir}'"${{LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}}" ;;
    esac
fi
"#
    );
    // systemd 255 reads user environment.d, but does not run environment
    // generators installed under ~/.config/systemd. Do not overwrite a
    // service manager's custom search path or introduce empty components.
    let environment = format!(
            "# VRAMShift Unified Memory\n{TOOL}=\"${{{TOOL}:-{lib}}}\"\nLD_LIBRARY_PATH=\"${{LD_LIBRARY_PATH:-{dir}}}\"\n"
        );
    let script = home.join("session.sh");
    let config_file = path(home);
    let xprofile = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.join(".config") == config)
        .filter(|_| !enable || Path::new("/usr/sbin/lightdm-session").is_file())
        .map(|h| h.join(".xprofile"));
    // LightDM on Mint reads .xprofile directly. Never append to, replace
    // or follow a user profile. Existing profiles can source session.sh.
    let mut files = vec![(&script, &session), (&config_file, &environment)];
    if let Some(ref file) = xprofile {
        if !file.is_symlink() && (!enable || !file.try_exists()?) {
            files.push((file, &session));
        }
    }
    if !enable {
        for (file, text) in files {
            if !file.is_symlink()
                && file
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.len() == text.len() as u64)
            {
                managed(file, text, false)?;
            }
        }
        return Ok(());
    }
    let mut created = vec![];
    for (file, text) in files {
        let existing = file.symlink_metadata().is_ok();
        if let Err(error) = managed(file, text, true) {
            for (path, contents) in created {
                let _ = managed(path, contents, false);
            }
            return Err(error);
        }
        if !existing {
            created.push((file.as_path(), text.as_str()));
        }
    }
    Ok(())
}

pub fn change(home: &Path, lib: &str, enable: bool) -> Result<()> {
    if let Some(dir) = driver_dir(lib) {
        return live(home, lib, dir, enable);
    }
    managed(&path(home), &content(lib)?, enable)
}

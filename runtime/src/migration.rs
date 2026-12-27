//! Explicit, offline import. Keep the legacy catalog available for rollback.
//! Neither side can claim a running worker from a different generation.
use crate::{
    automatic, bail,
    catalog::{self, checked, App},
    data, ensure, fs, json, lock, read_limited, session, sha, Context, Path, Result, LIMIT, V,
};
use serde::Deserialize;
use vramshift_contracts::CATALOG;

fn read_legacy(home: &Path) -> Result<Vec<App>> {
    let path = home.join("apps.v1.json");
    if path.try_exists()? {
        #[derive(Deserialize)]
        struct Data {
            schema: u32,
            apps: Vec<App>,
        }
        let data: Data =
            serde_json::from_slice(&read_limited(&path)?).context("Invalid catalog")?;
        ensure!(data.schema == 1, "Unsupported catalog version.");
        return checked(data.apps);
    }
    let xml = home.join("apps.xml");
    if !xml.try_exists()? {
        return Ok(vec![]);
    }

    let bytes = read_limited(&xml)?;
    let s = std::str::from_utf8(&bytes)?.trim_start_matches('\u{feff}');
    let mut reader = quick_xml::Reader::from_str(s);
    let mut rows = vec![];
    let mut row = App::new();
    let mut depth = 0;
    let mut seen = false;
    use quick_xml::events::Event;
    reader.config_mut().expand_empty_elements = true;
    loop {
        match reader.read_event()? {
            Event::Start(e) => {
                let key = e.name().as_ref().to_owned();
                match depth {
                    0 => {
                        ensure!(key == "ArrayOfPreset" && !seen, "Invalid XML catalog");
                        seen = true;
                        depth = 1
                    }
                    1 => {
                        ensure!(key == "Preset", "Invalid XML row");
                        row.clear();
                        depth = 2
                    }
                    2 => {
                        let value = reader.read_text(e.name())?;
                        ensure!(
                            row.insert(key, quick_xml::escape::unescape(&value)?.into_owned())
                                .is_none(),
                            "Duplicate field"
                        );
                    }
                    _ => unreachable!(),
                }
            }
            Event::End(_) => {
                if depth == 2 {
                    rows.push(std::mem::take(&mut row));
                }
                depth -= 1
            }
            Event::Eof => break,
            Event::Decl(_) | Event::Comment(_) => (),
            Event::Text(e) if e.as_ref().trim().is_empty() => (),
            _ => bail!("Unexpected XML content"),
        }
    }
    ensure!(seen && depth == 0, "Incomplete XML catalog.");
    checked(rows)
}
pub fn source(home: &Path) -> Result<Option<&'static str>> {
    for name in ["apps.v1.json", "apps.xml"] {
        let path = home.join(name);
        if path.try_exists()? {
            ensure!(
                !path.is_symlink() && path.is_file(),
                "Invalid legacy profile."
            );
            return Ok(Some(name));
        }
    }
    Ok(None)
}

fn plan(home: &Path) -> Result<(V, Vec<u8>)> {
    let name = source(home)?.context("No legacy catalog.")?;
    let mut apps = read_legacy(home)?;
    // A detached integration belongs to the host installation. Do not
    // silently launch a retired bridge or reinterpret a managed row.
    let before = apps.len();
    apps.retain(|a| !(cfg!(windows) && a["Adapter"] == "basalt" && a["Standalone"] == "false"));
    let token = sha(&serde_json::to_vec(&json!([name, CATALOG, &apps, before]))?);
    let bytes = serde_json::to_vec_pretty(&json!({"schema":CATALOG,"apps":apps,"import":token}))?;
    ensure!(bytes.len() <= LIMIT, "Converted catalog exceeds 1 MiB.");
    let dest = home.join(catalog::CURRENT);
    ensure!(!dest.is_symlink(), "Invalid destination.");
    let exists = dest.try_exists()?;
    let unchanged = exists && read_limited(&dest)? == bytes;
    Ok((
        json!({"source":name,"supported":apps.len(),"requires_external_adapter":before-apps.len(),
        "preview":token,"can_apply":!exists,"can_rollback":unchanged}),
        bytes,
    ))
}

fn change(home: &Path, action: &str, expected: &str) -> Result<V> {
    let (view, bytes) = plan(home)?;
    ensure!(
        view["preview"] == expected,
        "Source changed. Preview again."
    );
    let dest = home.join(catalog::CURRENT);
    match action {
        "apply" => {
            ensure!(view["can_apply"] == true, "The new catalog already exists.");
            use std::io::Write;
            let mut tmp = tempfile::NamedTempFile::new_in(home)?;
            tmp.write_all(&bytes)?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(dest)?;
        }
        "rollback" => {
            ensure!(
                view["can_rollback"] == true,
                "The imported catalog changed. Preserve edits before rollback."
            );
            fs::remove_file(dest)?;
        }
        _ => bail!("Unknown migration operation."),
    }
    Ok(json!({"action":action,"count":view["supported"],"legacy_preserved":true}))
}

pub fn run(args: &[String]) -> Result<V> {
    let _serial = lock("requests.lock")?;
    let _catalog = lock("catalog.lock")?;
    let home = data()?;
    let info = source(&home)?;
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["inspect"] => {
            let status = automatic::status()?;
            Ok(
                json!({"source":info,"current":home.join(catalog::CURRENT).try_exists()?,
                "automatic_enabled":status["enabled"],"rules":status["rules"].as_object().map(|r|r.len()),
                "automatic_profile":"preserved"}),
            )
        }
        ["preview"] => Ok(plan(&home)?.0),
        [action @ ("apply" | "rollback"), "--preview", token] => {
            let state = session::snapshot()?;
            session::can_restart(&state)?;
            ensure!(
                state["session"].is_null(),
                "Finish the session before migrating."
            );
            let _lease = automatic::exclusive()?;
            change(&home, action, token)
        }
        _ => {
            bail!("Run migrate inspect, preview, apply --preview HASH or rollback --preview HASH.")
        }
    }
}

#[cfg(test)]
pub(crate) fn test_apply(home: &Path) -> Result<()> {
    let token = plan(home)?.0["preview"].as_str().unwrap().to_owned();
    change(home, "apply", &token)?;
    Ok(())
}

#[test]
fn import_never_overwrites_and_rollback_never_discards_edits() -> Result<()> {
    let t = tempfile::tempdir()?;
    let here = t.path();
    let path = here.join("apps.v1.json");
    let legacy =
        br#"{"schema":1,"apps":[{"Id":"x","Name":"S","File":"local","Folder":"dir","Arguments":"private"}]}"#;
    fs::write(&path, legacy)?;
    let view = plan(here)?.0;
    assert!(!view.to_string().contains("private"));
    assert!(!here.join(catalog::CURRENT).exists());
    let token = view["preview"].as_str().unwrap();
    assert!(change(here, "apply", "stale").is_err());
    change(here, "apply", token)?;
    assert!(change(here, "apply", token).is_err());
    change(here, "rollback", token)?;
    assert!(!here.join(catalog::CURRENT).exists());
    change(here, "apply", token)?;
    catalog::save(here, &[])?;
    assert!(change(here, "rollback", token).is_err());
    assert_eq!(fs::read(&path)?, legacy);
    Ok(())
}

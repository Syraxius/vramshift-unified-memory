//! Cross-component checks run against the source tree, including archives
//! without a .git directory.
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_owned()
}

#[test]
fn repository_links_resolve() {
    let root = root();
    let mut bad = Vec::new();
    for file in [
        "README.md",
        "CONTRIBUTING.md",
        "CHANGELOG.md",
        "AGENTS.md",
        "runtime/README.md",
        "docs",
        "skills",
        "tray",
        "evidence/README.md",
        "evidence/alpha2/README.md",
    ] {
        for e in WalkDir::new(root.join(file))
            .into_iter()
            .map(Result::unwrap)
        {
            let path = e.path();
            if path.extension().and_then(|s| s.to_str()) != Some("md") {
                continue;
            }
            let body = fs::read_to_string(path).unwrap();
            assert_eq!(
                (body.matches("```").count() + body.matches("~~~").count()) % 2,
                0,
                "Unclosed example in {path:?}"
            );
            for tail in body.split("](").skip(1) {
                let Some((link, _)) = tail.split_once(')') else {
                    continue;
                };
                let relative = link.split(['#', '?']).next().unwrap();
                if relative.is_empty()
                    || relative.contains(':')
                    || relative.contains(char::is_whitespace)
                {
                    continue;
                }
                if !path.parent().unwrap().join(relative).exists() {
                    bad.push(format!("{} -> {}", path.display(), relative));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}
#[test]
fn compatibility_paths_resolve_and_avoid_user_profiles() {
    fn visit(root: &Path, v: &Value) {
        match v {
            Value::Object(m) => m.values().for_each(|v| visit(root, v)),
            Value::Array(a) => a.iter().for_each(|v| visit(root, v)),
            Value::String(s) => {
                assert!(
                    !s.contains(":\\Users\\") && !s.contains("/home/"),
                    "Private path"
                );
                if matches!(
                    s.split_once('/').map(|p| p.0),
                    Some(
                        "runtime"
                            | "experiment"
                            | "docs"
                            | "desktop"
                            | "evidence"
                            | "packaging"
                            | "tools"
                            | "maintainer"
                            | "skills"
                            | "workflows"
                    )
                ) {
                    assert!(root.join(s.split('#').next().unwrap()).exists(), "{s}");
                }
            }
            _ => {}
        }
    }
    let root = root();
    let v: Value =
        serde_json::from_slice(&fs::read(root.join("compatibility.json")).unwrap()).unwrap();
    visit(&root, &v);
}

#[test]
fn contracts_are_pure_and_host_bindings_are_external() {
    let root = root();
    let manifest = fs::read_to_string(root.join("contracts/Cargo.toml")).unwrap();
    assert!(!manifest.contains("dependencies]"));
    let ledger = fs::read_to_string(root.join("docs/migration-scope.tsv")).unwrap();
    let mut sources = std::collections::HashSet::new();
    for line in ledger.lines().skip(1) {
        let cells: Vec<_> = line.split('\t').collect();
        assert_eq!(cells.len(), 3);
        assert!(cells.iter().all(|c| !c.is_empty()));
        assert!(
            sources.insert(cells[0]) && !root.join(cells[0]).exists(),
            "{}",
            cells[0]
        );
    }
    assert_eq!(sources.len(), 206);
    for dirname in [
        "runtime",
        "desktop/src-tauri",
        "maintainer",
        "platform",
        "contracts",
    ] {
        let manifest = fs::read_to_string(root.join(dirname).join("Cargo.toml")).unwrap();
        assert!(
            manifest
                .lines()
                .any(|l| l.replace(' ', "")
                    == format!("version=\"{}\"", vramshift_contracts::RELEASE)),
            "{dirname}"
        );
    }
}

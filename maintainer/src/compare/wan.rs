//! Replay the public 7,223-token Glimmer input from the earlier 480p study.
//! The archive is text only. Reject unrelated files before starting a server.
use super::*;

pub(crate) const INPUT: &str = "6395ace849ed6d52ebb023a4f850223335b758263697e9b355f123b09643532f";

pub(super) fn load(path: &Path) -> Result<String> {
    ensure!(
        fs::metadata(path)?.len() == 30813,
        "Expected the public review fixture"
    );
    let bytes = fs::read(path)?;
    ensure!(digest(&bytes) == INPUT, "Review input changed");
    Ok(String::from_utf8(bytes)?)
}

pub(super) fn validate(graph: &V, step: u64) -> Result<()> {
    let original: V = serde_json::from_str(include_str!("../../../workflows/wan.json"))?;
    ensure!(
        graph == &original
            && step == 6
            && check_graph(graph, "14", &[step])? == 20
            && graph["9"]["inputs"]["width"] == 832
            && graph["9"]["inputs"]["height"] == 480
            && graph["9"]["inputs"]["length"] == 33,
        "Use the original 33-frame Wan graph and interrupt at step 6"
    );
    Ok(())
}

// Experiment 54 inserted the same short probe before starting ComfyUI
// and after each render. Keep each probe outside the render timing window.
pub(super) fn probe(port: u16) -> Result<String> {
    let body = json!({"prompt":"Count from one to ten. One, two,", "n_predict":16,
        "cache_prompt":false, "seed":17, "temperature":0, "return_tokens":true});
    let out = api(port, "completion", Some(&body))?;
    ensure!(
        out["tokens_predicted"] == 16
            && out["tokens"].as_array().is_some_and(|t| t.len() == 16)
            && out["content"].as_str().is_some_and(|s| !s.is_empty()),
        "Short probe failed"
    );
    Ok(digest(
        serde_json::to_string(&[&out["content"], &out["tokens"]])?.as_bytes(),
    ))
}

#[test]
fn reject_changed_fixture_and_smaller_render() -> Result<()> {
    let bad = tempfile::NamedTempFile::new()?;
    fs::write(bad.path(), vec![b'a'; 30813])?;
    assert!(load(bad.path()).is_err());
    let mut graph: V = serde_json::from_str(include_str!("../../../workflows/wan.json"))?;
    validate(&graph, 6)?;
    assert!(validate(&graph, 3).is_err());
    graph["9"]["inputs"]["length"] = json!(9);
    assert!(validate(&graph, 6).is_err());
    Ok(())
}

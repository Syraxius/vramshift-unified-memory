//! Same warm workers, two client schedules. Compare each input with itself.
use super::*;

pub(crate) const GRAPH: &str = include_str!("../../../workflows/qwen.json");
pub(crate) const MODELS: &str = include_str!("../../../workflows/qwen-models.json");
// Two sets of independent tasks from the original image + LLM comparison.
pub(crate) const TASKS: [&str; 8] = [
    "def merge_sorted(a, b):\n    \"\"\"Return a sorted list containing the items of two sorted lists in linear time, without modifying either list.\"\"\"\n    result = []\n    i, j = 0, 0\n    while i < len(a) and j < len(b):\n        if a[i] <= b[j]:\n",
    "An engineer needs a SQLite query that finds the most recent completed job per worker. Use a window function. Table jobs(id INTEGER, worker TEXT, state TEXT, ended_at INTEGER).\nSELECT id, worker, ended_at\nFROM (\n",
    "Create a numbered field checklist for a wildlife photographer preparing to film an early morning mountain sunrise. Include camera settings, light, batteries, and safe storage of the photos.\n1. ",
    "Generate a JSON list of temperatures converted from Celsius to Fahrenheit, using the following examples.\n[\n  {\"c\": 0, \"f\": 32},\n  {\"c\": 5, \"f\": 41},\n  {\"c\": 10, \"f\": 50},\n",
    "Write a Python function that interleaves two sorted iterators lazily.\ndef interleave(left, right):\n",
    "Explain what a GPU copy engine does in terms a photographer would understand.\n",
    "Design a unit test for a cache that invalidates an entry after a write.\n",
    "Translate this field note to French and German. Give one translation per line.\nThe balloon drifted north over a snow-covered ridge just before sunrise.\n",
];

fn pair(llm: u16, image: u16, seed: u64, prompt: &str, concurrent: bool) -> Result<V> {
    let mut graph: V = serde_json::from_str(GRAPH)?;
    graph["14"]["inputs"]["seed"] = json!(seed);
    graph["16"]["inputs"]["filename_prefix"] = json!("lab/teapot");
    let body = json!({"prompt":prompt,"n_predict":64,"ignore_eos":true,"temperature":0,
        "seed":42,"cache_prompt":false,"return_tokens":true});
    let (mut ws, id, start) = submit_render(image, &graph)?;
    let answer = || -> Result<(u128, V)> {
        let sent_us = start.elapsed().as_micros();
        let r = api(llm, "completion", Some(&body))?;
        let end = start.elapsed().as_micros();
        let text = r["content"].as_str().context("Missing answer")?;
        let ids = r["tokens"].as_array().context("Missing token IDs")?;
        ensure!(
            r["tokens_predicted"] == 64 && ids.len() == 64 && !text.is_empty(),
            "Incomplete answer"
        );
        Ok((
            sent_us,
            json!({
                "done_us":end-sent_us,"tokens":ids.len(),
                "text_sha256":digest(text.as_bytes()),"ids_sha256":digest(&serde_json::to_vec(ids)?)
            }),
        ))
    };
    let trace = observe_render(
        &id,
        8,
        0,
        start,
        || {
            let msg = ws.read()?;
            if !msg.is_text() {
                return Ok(V::Null);
            }
            Ok(serde_json::from_str(msg.to_text()?)?)
        },
        concurrent.then_some(answer),
    )?;
    let (sent_us, reply) = match trace.interruption {
        Some(r) => r,
        None => answer()?,
    };
    ensure!(
        trace.steps.len() == 8 && (sent_us < trace.success_us) == concurrent,
        "Wrong schedule or cached image"
    );
    let row = wait_receipt(
        &id,
        50,
        || api(image, &format!("history/{id}"), None),
        || thread::sleep(Duration::from_millis(100)),
    )?;
    let pixels = frames(image, &row)?;
    ensure!(pixels.len() == 1);
    eprintln!(
        "Seed {seed} overlap={concurrent} image={}ms sent={}ms reply={}ms",
        trace.success_us / 1000,
        sent_us / 1000,
        reply["done_us"].as_u64().context("Missing elapsed time")? / 1000
    );
    Ok(
        json!({"seed":seed,"overlap":concurrent,"prompt_sha256":digest(prompt.as_bytes()),
        "progress_us":trace.steps,"image_us":trace.success_us,"pixels_sha256":pixels[0],
        "sent_us":sent_us,"reply":reply}),
    )
}

pub(crate) fn run(args: &[&str]) -> Result<()> {
    let [schedule, kit, server, model, interpreter, main, dir] = args else {
        bail!("Expected mode kit server model interpreter main model_directory")
    };
    let mode = match *schedule {
        "pressure-equal" => "pressure",
        "native" | "current" | "managed" | "pressure" => *schedule,
        _ => bail!("Unknown image comparison mode"),
    };
    let kit = Path::new(kit).canonicalize()?;
    let manifest = crate::package::verify(&kit)?;
    let hash = hash_file(&kit.join("manifest.json"))?;
    ensure!(
        Path::new(dir).is_absolute(),
        "Supply an absolute path to the model directory"
    );
    let models = Path::new(dir).canonicalize()?;
    for entry in serde_json::from_str::<Vec<V>>(MODELS)? {
        let path = models.join(entry["path"].as_str().context("Invalid model path")?);
        ensure!(hash_file(&path)? == entry["sha256"], "Image model changed");
    }
    let profile = Profile::new(&kit, mode, true, false, false)?;
    if *schedule == "pressure" {
        let name = Path::new(server)
            .file_name()
            .and_then(|s| s.to_str())
            .context("Missing server executable name")?;
        profile.call(&["auto", "rule", name, "high"])?;
    }
    let paths = profile.work.path().join("extra.yaml");
    fs::write(
        &paths,
        serde_json::to_vec(
            &json!({"qwen":{"base_path":dir,"diffusion_models":"diffusion_models","loras":"loras","text_encoders":"text_encoders","vae":"vae"}}),
        )?,
    )?;
    let llm = profile.launch(
        Path::new(server),
        &[
            "-m",
            model,
            "--host",
            "127.0.0.1",
            "-c",
            "4096",
            "-np",
            "1",
            "-ngl",
            "99",
            "-fa",
            "on",
            "-t",
            "6",
            "-tb",
            "6",
            "--fit",
            "off",
            "--no-ui",
            "--cache-ram",
            "0",
            "-ncmoe",
            "39",
            "-b",
            "256",
            "-ub",
            "256",
            "-lv",
            "4",
            "-lm",
            "none",
        ],
        false,
    )?;
    let image = profile.launch(
        Path::new(interpreter),
        &[
            main,
            "--extra-model-paths-config",
            paths.to_str().context("Invalid path")?,
            "--listen",
            "127.0.0.1",
            "--disable-all-custom-nodes",
            "--disable-auto-launch",
            "--disable-metadata",
        ],
        true,
    )?;
    pair(
        llm.1,
        image.1,
        700,
        "The next number after 2 and 3 is",
        false,
    )?;
    let before = profile.observations(&[&llm, &image])?;
    let mut runs = Vec::new();
    for (i, suite) in TASKS.chunks_exact(4).enumerate() {
        for concurrent in [i == 1, i == 0] {
            for (j, prompt) in suite.iter().enumerate() {
                runs.push(pair(
                    llm.1,
                    image.1,
                    (710 + 10 * i + j) as u64,
                    prompt,
                    concurrent,
                )?);
            }
        }
    }
    let after = profile.observations(&[&llm, &image])?;
    drop(image);
    drop(llm);
    ensure!(hash_file(&kit.join("manifest.json"))? == hash);
    let inputs = json!({"gguf":hash_file(Path::new(model))?,"launcher":hash_file(Path::new(server))?,
        "main":hash_file(Path::new(main))?,"graph":digest(GRAPH.as_bytes()),"models":digest(MODELS.as_bytes())});
    println!(
        "{}",
        json!({"revision":manifest["revision"],"manifest":hash,"mode":mode,"inputs":inputs, "schedule":schedule,
        "steps":[before,after],"runs":runs})
    );
    Ok(())
}

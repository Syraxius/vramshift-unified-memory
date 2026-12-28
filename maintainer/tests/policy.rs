//! Compare a fresh policy process against fixed boundary traces and an
//! independent byte bitmap. Run under check.sh after building the Lean binary.
use std::{
    collections::BTreeMap,
    io::Write,
    process::{Command, Stdio},
};
const MIB: usize = 1 << 20;
const LIMIT: usize = 8 * MIB;
fn trace(mode: &str, rows: Vec<(String, String)>) {
    let path =
        std::env::var_os("VRAMSHIFT_POLICY").expect("Set VRAMSHIFT_POLICY to the Lean binary");
    let mut process = Command::new("timeout")
        .arg("35")
        .arg(path)
        .args((!mode.is_empty()).then_some(mode))
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = process.stdin.take().unwrap();
    let input = rows
        .iter()
        .map(|(cmd, _)| format!("{cmd}\n"))
        .collect::<String>();
    let writer = std::thread::spawn(move || pipe.write_all(input.as_bytes()));
    let out = process.wait_with_output().unwrap();
    assert!(
        out.status.success() && out.stderr.is_empty(),
        "{:?}",
        out.stderr
    );
    writer.join().unwrap().unwrap();
    let answers = std::str::from_utf8(&out.stdout).unwrap();
    assert_eq!(answers.lines().count(), rows.len());
    for (i, ((cmd, expect), reply)) in rows.into_iter().zip(answers.lines()).enumerate() {
        assert_eq!(expect, reply, "row {i}, {cmd}");
    }
}
#[test]
#[ignore = "requires compiled policy"]
fn boundaries() {
    let cases: Vec<(String, Vec<(String, String)>)> =
        serde_json::from_str(include_str!("../../tests/fixtures/policy.json")).unwrap();
    for (m, rows) in cases {
        trace(&m, rows);
    }
}
struct Bitmap {
    used: Vec<bool>,
    live: BTreeMap<usize, usize>,
}
impl Bitmap {
    fn free(&self) -> usize {
        self.used.iter().filter(|v| !**v).count() * 256
    }
    fn alloc(&mut self, n: usize) -> String {
        if (1..=LIMIT).contains(&n) {
            let count = n.div_ceil(256);
            let mut run = 0;
            for (i, taken) in self.used.iter().enumerate() {
                if *taken {
                    run = 0;
                } else {
                    run += 1;
                }
                if run == count {
                    let first = i + 1 - run;
                    self.used[first..=i].fill(true);
                    self.live.insert(first * 256, count);
                    return format!("allocated {} {}", first * 256, self.free());
                }
            }
        }
        "denied".into()
    }
    fn release(&mut self, offset: usize) -> String {
        if let Some(n) = self.live.remove(&offset) {
            self.used[offset / 256..offset / 256 + n].fill(false);
            format!("released {}", self.free())
        } else {
            "denied".into()
        }
    }
}
#[test]
#[ignore = "requires compiled policy"]
fn bitmap_5000() {
    let mut bits = [(); 3].map(|_| Bitmap {
        used: vec![false; LIMIT / 256],
        live: BTreeMap::new(),
    });
    let mut seed = 4090_u64;
    let mut sample = |max: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) as usize % max
    };
    let jobs = ["llm", "image", "video"];
    let mut id = 3;
    let mut epoch = 0;
    let mut rows = Vec::new();
    for _ in 0..5000 {
        if id == 3 {
            let mask = 1 + sample(7);
            let mut ready = (0..3).filter(|i| mask & (1 << i) != 0).collect::<Vec<_>>();
            id = ready[0];
            epoch += 1;
            if sample(2) == 0 {
                ready.reverse();
            }
            rows.push((
                format!(
                    "grant {}",
                    ready.iter().map(|j| jobs[*j]).collect::<Vec<_>>().join(" ")
                ),
                format!("{} {epoch}", jobs[id]),
            ));
            continue;
        }
        let b = &mut bits[id];
        let tag = format!("{} {epoch}", jobs[id]);
        rows.push(match sample(100) {
            0..=7 => (format!("saved {} {}", jobs[id], epoch - 1), "denied".into()),
            8..=13 => ("grant llm".into(), "denied".into()),
            14..=27 => {
                id = 3;
                (
                    format!(
                        "{} {tag}",
                        if b.live.is_empty() {
                            "finished"
                        } else {
                            "saved"
                        }
                    ),
                    "ok".into(),
                )
            }
            28..=60 if !b.live.is_empty() => {
                let offset = *b.live.keys().nth(sample(b.live.len())).unwrap()
                    + usize::from(sample(10) == 0);
                (format!("free {tag} {offset}"), b.release(offset))
            }
            _ => {
                let n = [
                    1 + sample(2 * MIB),
                    1 + sample(1024),
                    257,
                    1 + sample(64 * MIB),
                    0,
                    1 + sample(MIB),
                ][sample(6)];
                (format!("alloc {tag} {n}"), b.alloc(n))
            }
        });
    }
    trace("--managed", rows);
}
#[test]
#[cfg(unix)]
fn slot_faults() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("slot");
    assert!(Command::new("cc")
        .current_dir(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
        )
        .args([
            "-std=gnu11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-O1",
            "-Itests/cuda_stub",
            "tests/slot_stub.c",
            "-ldl",
            "-o"
        ])
        .arg(&exe)
        .status()
        .unwrap()
        .success());
    let replies = ["go 1", "allocated 0 0", "go 2", "released 8388608"];
    let events = [
        "ready 65536 8388608",
        "alloc 1 8388608",
        "saved 1 65536 8388608",
        "free 2 0",
        "freed 2",
    ];
    let run = |fault: &str, input: &[&str], n: usize| {
        let mut p = Command::new("timeout")
            .arg("5")
            .arg(&exe)
            .arg(fault)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = p.stdin.take().unwrap().write_all(
            input
                .iter()
                .map(|s| format!("{s}\n"))
                .collect::<String>()
                .as_bytes(),
        );
        let o = p.wait_with_output().unwrap();
        assert_eq!(o.status.code(), Some(if n == 5 { 0 } else { 70 }));
        assert_eq!(
            std::str::from_utf8(&o.stdout)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            &events[..n]
        );
        assert_eq!(
            std::str::from_utf8(&o.stderr)
                .unwrap()
                .contains("slot failure"),
            n != 5
        );
    };
    run("none", &replies, 5);
    for (fault, n) in [
        ("create", 1),
        ("map", 1),
        ("access", 1),
        ("sync", 2),
        ("save", 2),
        ("unmap", 2),
        ("restore", 3),
        ("release_va", 4),
    ] {
        run(fault, &replies, n);
    }
    for i in 0..4 {
        run("none", &replies[..i], i + 1);
    }
    for (i, bad) in [
        (0, "go -1"),
        (0, "go 18446744073709551616"),
        (0, "go 0"),
        (1, "allocated 1 0"),
        (1, "allocated 256 0"),
        (1, "allocated 0 256"),
        (1, "allocated 0 0 extra"),
        (2, "go 1"),
        (2, "go 2 trailing"),
        (3, "released 0"),
        (3, "released 8388864"),
        (3, "released -1"),
    ] {
        let mut input = replies;
        input[i] = bad;
        run("none", &input, i + 1);
    }
}

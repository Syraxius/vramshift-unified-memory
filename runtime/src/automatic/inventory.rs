//! Read-only observations. A registration alone is never proof of participation.
use super::{folder, has_preference, library, local, read, rules, selected, valid_program, LIB};
use crate::{bounded, fs, host, json, root, Path, Result, V};
// Windows may retain a status file after a crash and recycle its PID.
// Use times from the open handle, in the same FILETIME units as started().
#[cfg(any(windows, test))]
pub(super) fn row_can_belong_to(start: u64, created: u64, written: u64) -> bool {
    created.max(written) >= start
}

#[cfg(any(windows, test))]
pub(super) fn windows_row(key: &str) -> Option<(u32, Option<u64>)> {
    match key.split_once('-') {
        Some((pid, birth)) => Some((pid.parse().ok()?, Some(birth.parse().ok()?))),
        None => Some((key.parse().ok()?, None)),
    }
}

fn live(path: &Path, expected: Option<&str>) -> Option<V> {
    let key = path.file_name()?.to_str()?.strip_prefix("app-")?;
    #[cfg(windows)]
    let (pid, birth) = windows_row(key)?;
    #[cfg(unix)]
    let pid: u32 = key.parse().ok()?;
    if path.is_symlink() || !path.is_file() {
        return None;
    }
    let f = fs::File::open(path).ok()?;
    #[cfg(unix)]
    match f.try_lock() {
        // Process exit releases the row even if its numeric PID is reused.
        // A stale descriptor may already refer to a replaced inode. Inventory
        // is read only. Removing the name here could erase a new registration.
        Ok(()) => return None,
        Err(fs::TryLockError::WouldBlock) => (),
        _ => return None,
    }
    let start = host::started(pid)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let m = f.metadata().ok()?;
        let matches = match birth {
            Some(id) => start == id,
            None => row_can_belong_to(start, m.creation_time(), m.last_write_time()),
        };
        if !matches {
            return None;
        }
    }
    let line = String::from_utf8(bounded(f).ok()?).ok()?;
    let mut app = parse_row(&line, pid, uptime_ms())?;
    app["worker_matches"] = json!(vramshift_contracts::worker_match(
        line.lines()
            .nth(2)
            .and_then(|line| line.strip_prefix("worker2 ")),
        expected
    ));
    if start != host::started(pid)? {
        return None;
    }
    app["started"] = json!(start.to_string());
    Some(app)
}

#[cfg(windows)]
fn uptime_ms() -> u64 {
    unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() }
}
#[cfg(unix)]
fn uptime_ms() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) } != 0 {
        return 0;
    }
    t.tv_sec as u64 * 1000 + t.tv_nsec as u64 / 1_000_000
}

// Old workers have only the first line. Keep their inventory visible
// even when a new detail line is incomplete or from a newer version.
fn parse_row(line: &str, pid: u32, now: u64) -> Option<V> {
    let mut fields = line.lines().next()?.split('\t');
    let state = fields.next()?;
    let priority = fields.next()?;
    let turns: u32 = fields.next()?.parse().ok()?;
    let tracked: u64 = fields.next()?.parse().ok()?;
    let name = fields.next()?;
    if !valid_program(name)
        || !matches!(priority, "high" | "normal" | "low")
        || !matches!(
            state,
            "ready"
                | "waiting"
                | "active"
                | "bypassed"
                | "saving"
                | "parked"
                | "restoring"
                | "retrying"
                | "resident"
        )
    {
        return None;
    }
    let mut row = json!({"pid":pid,"name":name,"state":state,"priority":priority,"turns":turns,
        "tracked_mib":cfg!(windows).then_some(tracked)});
    if let Some(details) = line.lines().nth(1) {
        let words: Vec<_> = details.split_ascii_whitespace().collect();
        if let ["detail1", reason, since, memory] = words.as_slice() {
            if let Some(elapsed) = since.parse::<u64>().ok().and_then(|v| now.checked_sub(v)) {
                row["elapsed_ms"] = json!(elapsed);
                row["operation"] = json!(state);
                if matches!(
                    *reason,
                    "lease" | "restore" | "unlock" | "acquire" | "fence" | "host_memory" | "driver"
                ) {
                    row["wait_reason"] = json!(reason);
                    row["recovery_stage"] = json!(match *reason {
                        "restore" => "restoring",
                        "unlock" => "releasing",
                        "acquire" | "lease" => "admission",
                        "fence" => "draining",
                        "host_memory" => "snapshot",
                        _ => "driver",
                    });
                }
                if matches!(
                    *memory,
                    "recovered"
                        | "contention"
                        | "unsafe_mapping"
                        | "incomplete_fence"
                        | "unsupported"
                        | "budget_exhausted"
                        | "capacity"
                        | "no_candidate"
                        | "scratch"
                        | "move_failed"
                        | "rolled_back"
                        | "driver_error"
                        | "below_target"
                ) {
                    row["last_memory_outcome"] = json!(memory);
                }
            }
        }
    }
    if let Some(v) = line.lines().nth(3).and_then(budget) {
        row["admission"] = v;
        if let Some(n) = line
            .lines()
            .nth(4)
            .and_then(|l| l.strip_prefix("pool1 "))
            .and_then(|s| s.parse::<u64>().ok())
        {
            row["admission"]["pool_requests"] = json!(n);
        }
    }
    Some(row)
}

// A partial or unfamiliar extension must never hide a live process.
// Keep bytes as integers. No user strings or paths enter diagnostics.
fn budget(line: &str) -> Option<V> {
    let fields: Vec<_> = line.split_ascii_whitespace().collect();
    let ["budget1", mode, reason, peak, reserved, grants, conflicts, growth, rechecks, deferred] =
        fields.as_slice()
    else {
        return None;
    };
    if !matches!(*mode, "fixed" | "adaptive" | "elastic")
        || !matches!(
            *reason,
            "sampling"
                | "unstable"
                | "oversize"
                | "reserved"
                | "conflict"
                | "growth"
                | "recheck"
                | "busy"
                | "cooldown"
                | "restore_low"
        )
    {
        return None;
    }
    let number = |n: &str| n.parse::<u32>().ok();
    let peak = peak.parse::<u64>().ok()?;
    let reserved = reserved.parse::<u64>().ok()?;
    // A fresh elastic reader reserves the residual extent before its
    // first allocation. A zero measured peak is valid only for that grant.
    let cold = *mode == "elastic" && *reason == "reserved" && number(grants)? > 0;
    if reserved != 0 && (reserved < peak || (peak == 0 && !cold) || reserved > i64::MAX as u64) {
        return None;
    }
    Some(
        json!({"policy":mode,"reason":reason,"peak_bytes":peak,"reserved_bytes":reserved,
          "grants":number(grants)?,"conflicts":number(conflicts)?,"growth":number(growth)?,
          "preflights":number(rechecks)?,"deferred":number(deferred)?}),
    )
}

// Only validated vocabulary and counters leave the process inventory.
pub fn sanitized(apps: &V) -> Vec<V> {
    apps.as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            let mut copy = json!({});
            for key in [
                "state",
                "turns",
                "tracked_mib",
                "worker_matches",
                "operation",
                "elapsed_ms",
                "wait_reason",
                "recovery_stage",
                "last_memory_outcome",
                "admission",
            ] {
                if !row[key].is_null() {
                    copy[key] = row[key].clone();
                }
            }
            copy
        })
        .collect()
}

#[test]
fn legacy_and_versioned_live_rows() {
    let raw = "retrying\thigh\t2\t4000\tprivate.exe\n";
    let row = |suffix: &str| parse_row(&format!("{raw}{suffix}"), 123456, 3500).unwrap();
    assert!(row("")["wait_reason"].is_null());
    assert!(row("detail1 unlock 4000 recovered")["elapsed_ms"].is_null());
    assert!(row("detail1 unknown 3000 secret")["last_memory_outcome"].is_null());
    let r = row("detail1 restore 3000 rolled_back\n");
    assert_eq!(r["elapsed_ms"], 500);
    assert_eq!(r["wait_reason"], "restore");
    assert_eq!(r["recovery_stage"], "restoring");
    let output = sanitized(&json!([r]));
    assert_eq!(output[0]["last_memory_outcome"], "rolled_back");
    assert!(output[0]["name"].is_null() && output[0]["pid"].is_null());
}

pub fn status() -> Result<V> {
    let dir = folder()?;
    let expected = read(&root()?.join("build/worker.id"))?;
    let mut apps = vec![];
    if dir.try_exists()? {
        local()?;
        for item in fs::read_dir(&dir)?.flatten() {
            if let Some(app) = live(&item.path(), expected.as_deref().map(str::trim)) {
                apps.push(app);
            }
        }
        apps.sort_by_key(|a| a["pid"].as_u64());
    }
    let registered = read(&dir.join("enabled"))?;
    let lib = library()?;
    Ok(
        json!({"enabled":registered.is_some(),"login":dir.join("login").is_file(),
        "this_install":registered.as_deref()==Some(&lib),"needs_setup":!has_preference(&dir)?,
        "live_swapping":cfg!(windows) || selected(&root()?) != LIB,
        "apps":apps,"rules":rules(&dir)?}),
    )
}

#[test]
fn admission_is_optional_and_bounded() {
    let parse = |line: &str| {
        parse_row(
            &format!("active\tnormal\t2\t100\tprivate.exe\ndetail1 - 3000 -\nworker2 id\n{line}"),
            3,
            3100,
        )
        .unwrap()
    };
    let result = parse("budget1 adaptive conflict 5000 0 1 2 3 4 5");
    let cold = parse("budget1 elastic reserved 0 4096 1 0 0 0 0");
    assert_eq!(cold["admission"]["reserved_bytes"], 4096);
    let route = parse("budget1 adaptive reserved 5000 5100 1 2 3 4 5\npool1 412");
    assert_eq!(route["admission"]["pool_requests"], 412);
    let bad = parse("budget1 adaptive reserved 5000 5100 1 2 3 4 5\npool1 412 private");
    assert!(bad["admission"]["pool_requests"].is_null());
    let safe = sanitized(&json!([result]));
    assert_eq!(safe[0]["admission"]["conflicts"], 2);
    assert_eq!(safe[0]["admission"]["peak_bytes"], 5000);
    assert!(safe[0]["pid"].is_null());
    for s in [
        "budget1 fixed secret 1 1 0 0 0 0 0",
        "budget1 adaptive conflict 1 0 0",
        "budget1 adaptive reserved 10 9 1 1 1 1 1",
        "budget1 adaptive reserved 0 4096 1 0 0 0 0",
        "budget1 elastic reserved 0 4096 0 0 0 0 0",
        "budget1 elastic busy 0 4096 1 0 0 0 0",
        "budget1 elastic reserved 0 18446744073709551615 1 0 0 0 0",
        "budget1 fixed busy 0 0 4294967296 0 0 0 0",
        "budget1 fixed busy 0 0 0 0 0 0 0 private",
    ] {
        assert!(parse(s)["admission"].is_null());
    }
}

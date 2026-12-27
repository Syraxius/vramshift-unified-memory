//! Read-only process identity and IPv4 listener ownership on Windows and Linux.
//! No policy, package, profile or job management belongs here.
#[cfg(windows)]
use anyhow::bail;
use anyhow::{ensure, Result};
use std::collections::HashSet;
#[cfg(unix)]
use {
    anyhow::Context,
    std::{fs, path::PathBuf},
};
#[cfg(windows)]
pub fn started(pid: u32) -> Option<u64> {
    use windows_sys::Win32::{Foundation::*, System::Threading::*};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut times = [FILETIME::default(); 4];
        let t = times.as_mut_ptr();
        let mut code = 0;
        let ok = GetExitCodeProcess(h, &mut code) != 0
            && code == 259
            && GetProcessTimes(h, t, t.add(1), t.add(2), t.add(3)) != 0;
        CloseHandle(h);
        ok.then_some(((times[0].dwHighDateTime as u64) << 32) | times[0].dwLowDateTime as u64)
    }
}
#[cfg(unix)]
pub fn started(pid: u32) -> Option<u64> {
    let s = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, s) = s.rsplit_once(')')?;
    if s.trim_start().starts_with('Z') {
        return None;
    }
    s.split_whitespace().nth(19)?.parse().ok()
}
#[cfg(windows)]
fn sockets() -> Result<Vec<(u16, u32, u32)>> {
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    let mut size = 4096;
    for _ in 0..5 {
        let mut words = vec![0u32; (size as usize).div_ceil(4)];
        let rc = unsafe {
            GetExtendedTcpTable(
                words.as_mut_ptr().cast(),
                &mut size,
                0,
                2,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if rc == 122 {
            continue;
        }
        ensure!(rc == 0, "Unable to read TCP listeners");
        let count = words[0] as usize;
        ensure!(
            4 + count * size_of::<MIB_TCPROW_OWNER_PID>() <= words.len() * 4,
            "Invalid TCP table"
        );
        let rows = unsafe {
            std::slice::from_raw_parts(words[1..].as_ptr().cast::<MIB_TCPROW_OWNER_PID>(), count)
        };
        return Ok(rows
            .iter()
            .map(|r| {
                (
                    u16::from_be(r.dwLocalPort as u16),
                    r.dwOwningPid,
                    r.dwLocalAddr,
                )
            })
            .collect());
    }
    bail!("Listener table changed.")
}
#[cfg(unix)]
fn sockets() -> Result<Vec<(u16, u64, u32)>> {
    let mut out = vec![];
    for line in fs::read_to_string("/proc/net/tcp")?.lines().skip(1) {
        let f = line.split_whitespace().collect::<Vec<_>>();
        if f.len() > 9 && f[3] == "0A" {
            let (addr, p) = f[1].split_once(':').context("Invalid TCP address")?;
            out.push((
                u16::from_str_radix(p, 16)?,
                f[9].parse()?,
                u32::from_str_radix(addr, 16)?,
            ))
        }
    }
    Ok(out)
}
pub fn listeners() -> Result<HashSet<u16>> {
    Ok(sockets()?.iter().map(|s| s.0).collect())
}
pub fn owns(pid: u32, p: u16, addr: std::net::Ipv4Addr) -> Result<bool> {
    for (port, owner, ip) in sockets()? {
        if port != p || !(ip == u32::from_ne_bytes(addr.octets()) || (cfg!(windows) && ip == 0)) {
            continue;
        }
        #[cfg(windows)]
        if owner == pid {
            return Ok(true);
        }
        #[cfg(unix)]
        {
            let want = PathBuf::from(format!("socket:[{owner}]"));
            for f in fs::read_dir(format!("/proc/{pid}/fd"))?.flatten() {
                if fs::read_link(f.path()).ok().as_ref() == Some(&want) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Require the same instance on either side of the socket observation.
pub fn require_endpoint(pid: u32, birth: u64, port: u16) -> Result<()> {
    ensure!(
        port != 0
            && started(pid) == Some(birth)
            && owns(pid, port, std::net::Ipv4Addr::LOCALHOST)?
            && started(pid) == Some(birth),
        "Local endpoint changed or has the wrong owner"
    );
    Ok(())
}
#[test]
fn listener_must_belong_to_the_current_instance() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let pid = std::process::id();
    let birth = started(pid).unwrap();
    assert!(require_endpoint(pid, birth, port).is_ok());
    assert!(require_endpoint(pid, birth.wrapping_add(1), port).is_err());
    drop(listener);
    assert!(require_endpoint(pid, birth, port).is_err());
}

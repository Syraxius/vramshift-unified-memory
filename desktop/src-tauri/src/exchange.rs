//! Bound child I/O independently of the webview and its executor.
use std::{
    io::{Read, Write},
    process::Child,
    sync::mpsc,
    thread,
    time::Duration,
};
use vramshift_contracts::MAX_MESSAGE;

fn read_reply(input: impl Read) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    input
        .take((MAX_MESSAGE + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_MESSAGE {
        return Err("Oversized controller reply.".into());
    }
    Ok(bytes)
}

pub fn request(child: &mut Child, bytes: Vec<u8>, read_only: bool) -> Result<Vec<u8>, String> {
    let mut writer = child.stdin.take().ok_or("Missing controller input")?;
    let reader = child.stdout.take().ok_or("Missing controller output")?;
    let (tx, rx) = mpsc::sync_channel(1);
    let io = thread::Builder::new()
        .name("controller exchange".into())
        .spawn(move || {
            let result = writer.write_all(&bytes);
            drop(writer);
            let _ = tx.send(
                result
                    .map_err(|e| e.to_string())
                    .and_then(|_| read_reply(reader)),
            );
        });
    let timeout = Duration::from_secs(if read_only { 15 } else { 600 });
    let result = match io {
        Ok(_) => rx.recv_timeout(timeout).unwrap_or_else(|_| {
            Err(if read_only {
                "Status timed out. Last known state retained.".into()
            } else {
                "Operation outcome unknown. Check status before retrying.".into()
            })
        }),
        Err(e) => Err(e.to_string()),
    };
    if result.is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    result
}

#[test]
fn reject_unbounded_reply() {
    assert!(read_reply(&b"{}"[..]).is_ok());
    assert!(read_reply(std::io::repeat(1)).is_err());
}

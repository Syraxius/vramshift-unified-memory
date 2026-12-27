//! Pure placement syntax. No inventory, launch, or routing dependencies.
use anyhow::{ensure, Context, Result};
pub const CPUS: &str = "VRAMSHIFT_CPUS";

pub fn cpu_mask(spec: &str) -> Result<u64> {
    let mut mask = 0;
    for field in spec.split(',') {
        ensure!(
            !field.is_empty() && field.bytes().all(|c| c.is_ascii_digit()),
            "Expected a comma-separated list of logical CPUs."
        );
        let bit = 1u64
            .checked_shl(field.parse()?)
            .context("Expected CPU IDs 0–63.")?;
        ensure!(mask & bit == 0, "Duplicate logical CPU.");
        mask |= bit;
    }
    Ok(mask)
}

pub(crate) const LANE: &str = "VRAMSHIFT_LANE";

pub(crate) fn lane(value: &str) -> Result<(Option<u64>, u64)> {
    let (id, residual) = value
        .split_once(':')
        .context("Expected auto:PARKED_MIB or LANE:PARKED_MIB.")?;
    let id = if id == "auto" {
        None
    } else {
        let n = id.parse::<u64>()?;
        ensure!(
            (1..=32).contains(&n) && n.to_string() == id,
            "Use lane 1–32 or auto."
        );
        Some(n)
    };
    let n = residual.parse::<u64>()?;
    ensure!(
        (1..=20480).contains(&n) && n.to_string() == residual,
        "Use a measured parked bound in MiB."
    );
    Ok((id, n))
}

pub fn uuid(s: &str) -> Result<String> {
    let raw = s
        .strip_prefix("GPU-")
        .context("Expected a physical GPU UUID.")?;
    let id = uuid::Uuid::parse_str(raw).context("Invalid GPU UUID.")?;
    ensure!(
        raw.eq_ignore_ascii_case(&id.to_string()),
        "Use a full GPU UUID."
    );
    Ok(format!("GPU-{id}"))
}

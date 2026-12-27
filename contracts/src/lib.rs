//! Platform-neutral invariants shared by the desktop, controller and build tools.
//! No driver, process, filesystem or serialization dependencies.
#![forbid(unsafe_code)]
pub const RELEASE: &str = env!("CARGO_PKG_VERSION");
pub const PROTOCOL: u32 = 2;
pub const CATALOG: u32 = 2;
pub const MANIFEST: u32 = 2;
pub const MAX_MESSAGE: usize = 1 << 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Proposal {
    pub generation: u64,
    pub serial: u64,
}

impl Proposal {
    pub fn accepts(self, receipt: Self, choice: u64, count: usize) -> bool {
        self == receipt && self.generation != 0 && self.serial != 0 && choice <= count as u64
    }
}

pub fn valid_worker_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A registration describes a preference. Only a loaded worker can report
/// which native code actually joined a running process.
pub fn worker_match(loaded: Option<&str>, expected: Option<&str>) -> Option<bool> {
    let valid = |s: &&str| valid_worker_id(s);
    Some(
        loaded
            .filter(valid)?
            .eq_ignore_ascii_case(expected.filter(valid)?),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_and_malformed_are_unknown() {
        let id = "a".repeat(64);
        assert_eq!(worker_match(None, Some(&id)), None);
        assert_eq!(worker_match(Some("unknown"), Some("unknown")), None);
        assert_eq!(worker_match(Some(&id), Some(&"b".repeat(64))), Some(false));
        assert_eq!(worker_match(Some(&id), Some(&id)), Some(true));
    }
}

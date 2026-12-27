//! Host-side receive fence and process-shared counters.
use super::*;
pub(super) struct Gate {
    map: std::ptr::NonNull<AtomicU32>,
}
impl Drop for Gate {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.map.as_ptr().cast(), 16);
        }
    }
}
impl Gate {
    pub(super) fn create() -> Result<(Self, OwnedFd)> {
        // SAFETY: A dedicated 16-byte, page-aligned shared mapping, owned until
        // the worker is reaped. linux_activity.c uses the first three atomic
        // words. The optional managed worker uses the fourth.
        unsafe {
            let fd = libc::memfd_create(c"vramshift".as_ptr(), libc::MFD_CLOEXEC);
            ensure!(fd >= 0, "Cannot create activity counter");
            let handle = OwnedFd::from_raw_fd(fd);
            ensure!(libc::ftruncate(fd, 16) == 0, "Cannot size activity counter");
            let ptr = libc::mmap(
                std::ptr::null_mut(),
                16,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            );
            ensure!(ptr != libc::MAP_FAILED, "Cannot map activity counter");
            Ok((
                Self {
                    map: std::ptr::NonNull::new(ptr.cast()).context("Invalid mapping")?,
                },
                handle,
            ))
        }
    }
    pub(super) fn word(&self, i: usize) -> &AtomicU32 {
        assert!(i < 4);
        unsafe { &*self.map.as_ptr().add(i) }
    }
    // One guardian, one in-flight request. A timeout never counts as a drain.
    pub(super) fn drain_managed(&self) -> Result<()> {
        const DRAIN: u32 = 2;
        let m = self.word(3);
        ensure!(
            self.word(0).load(SeqCst) == 1 && m.compare_exchange(1, DRAIN, SeqCst, SeqCst).is_ok(),
            "Managed worker is not ready."
        );
        // SAFETY: the shared word is aligned and mapped throughout the wake.
        unsafe {
            libc::syscall(libc::SYS_futex, m.as_ptr(), libc::FUTEX_WAKE, 1);
        }
        let start = Instant::now();
        while m.load(SeqCst) == DRAIN && start.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(1));
        }
        ensure!(
            m.load(SeqCst) == 1,
            "CUDA managed transfer failed or timed out."
        );
        Ok(())
    }
    pub(super) fn hold(&self, b: bool) {
        self.word(0).store(b as u32, SeqCst)
    }
    pub(super) fn count(&self) -> u32 {
        self.word(1).load(SeqCst)
    }
}

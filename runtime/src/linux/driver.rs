//! Only this adapter calls the NVIDIA process checkpoint API.
use super::*;
// CUDA CUcheckpointLockArgs. Only acquiring the lock has a driver timeout.
#[repr(C)]
#[derive(Default)]
struct LockArgs {
    timeout_ms: u32,
    reserved0: u32,
    reserved1: [u64; 7],
}
pub(super) const RUNNING: i32 = 0;
pub(super) const LOCKED: i32 = 1;
pub(super) const PARKED: i32 = 2;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    GetState,
    Lock,
    Checkpoint,
    Restore,
    Unlock,
}
impl Action {
    fn symbol(self) -> &'static [u8] {
        match self {
            Self::GetState => b"cuCheckpointProcessGetState\0",
            Self::Lock => b"cuCheckpointProcessLock\0",
            Self::Checkpoint => b"cuCheckpointProcessCheckpoint\0",
            Self::Restore => b"cuCheckpointProcessRestore\0",
            Self::Unlock => b"cuCheckpointProcessUnlock\0",
        }
    }
}
use Action::*;
pub(super) struct Driver(
    #[cfg(test)] pub(super) libloading::Library,
    #[cfg(not(test))] libloading::Library,
);
impl Driver {
    pub(super) fn new() -> Result<Self> {
        unsafe {
            let lib = libloading::Library::new("libcuda.so.1")
                .context("NVIDIA CUDA driver unavailable.")?;
            ensure!(
                lib.get::<unsafe extern "C" fn(u32) -> i32>(b"cuInit\0")?(0) == 0,
                "CUDA initialization failed."
            );
            for name in [GetState, Lock, Checkpoint, Restore, Unlock] {
                let _ = lib
                    .get::<CudaFn>(name.symbol())
                    .context("Driver lacks process checkpoint support.")?;
            }
            Ok(Self(lib))
        }
    }
    pub(super) fn call(&self, worker: &Worker, action: Action) -> Result<i32> {
        ensure!(worker.alive(), "Worker exited.");
        if matches!(action, Action::Checkpoint | Action::Restore) {
            if let Some(storage) = &worker.storage {
                storage
                    .borrow_mut()
                    .operate(worker.engine as i32, action == Action::Restore)?;
                return Ok(0);
            }
        }
        let mut state = -1i32;
        let mut lock = LockArgs {
            timeout_ms: 1800,
            ..Default::default()
        };
        let arg = if action == Action::Lock {
            std::ptr::addr_of_mut!(lock).cast()
        } else if action == Action::GetState {
            std::ptr::addr_of_mut!(state).cast()
        } else {
            std::ptr::null_mut()
        };
        let rc = unsafe { self.0.get::<CudaFn>(action.symbol())?(worker.engine as i32, arg) };
        if action == Action::GetState && rc == 3 {
            bail!("CUDA GetState failed (3). Check that this app loaded its CUDA backend and initialized the GPU.");
        }
        ensure!(rc == 0, "CUDA {action:?} failed ({rc})");
        Ok(state)
    }
    pub(super) fn expect(&self, w: &Worker, s: i32) -> Result<()> {
        ensure!(
            self.call(w, Action::GetState)? == s,
            "Unexpected CUDA checkpoint state."
        );
        Ok(())
    }
}
#[cfg(test)]
pub(super) fn verify_abi() {
    assert_eq!(size_of::<LockArgs>(), 64);
    assert_eq!(std::mem::offset_of!(LockArgs, reserved1), 8);
}

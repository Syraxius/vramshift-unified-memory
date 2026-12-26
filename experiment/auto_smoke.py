"""Exercise login-style inheritance in two ordinary CUDA processes. No app catalog."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def worker(allocator="sync"):
    import ctypes as c
    from driver_client import PTX, check

    d = c.WinDLL("nvcuda.dll") if os.name == "nt" else c.CDLL("libcuda.so.1")
    context, module, kernel = c.c_void_p(), c.c_void_p(), c.c_void_p()
    check(d.cuInit, 0)
    check(d.cuDevicePrimaryCtxRetain, c.byref(context), 0)
    check(d.cuCtxSetCurrent, context)
    check(d.cuModuleLoadData, c.byref(module), PTX)
    check(d.cuModuleGetFunction, c.byref(kernel), module, b"invert")
    free, total = c.c_size_t(), c.c_size_t()
    check(d.cuMemGetInfo_v2, c.byref(free), c.byref(total))
    size = 16 << 20
    ptr = c.c_uint64()
    if allocator == "vmm":
        # Keep a live allocation handle across a real park and restore.
        # Use the original ID for properties, a second view, and release.
        class Location(c.Structure):
            _fields_ = [("type", c.c_int), ("id", c.c_int)]

        class Props(c.Structure):
            _fields_ = [("type", c.c_int), ("requested", c.c_int),
                        ("location", Location), ("security", c.c_void_p),
                        ("flags", c.c_uint64)]

        class Access(c.Structure):
            _fields_ = [("location", Location), ("flags", c.c_int)]

        prop = Props(type=1, location=Location(1, 0))
        access = Access(prop.location, 3)
        handle = c.c_uint64()
        check(d.cuMemAddressReserve, c.byref(ptr), c.c_size_t(2*size), c.c_size_t(), c.c_uint64(), c.c_uint64())
        check(d.cuMemCreate, c.byref(handle), c.c_size_t(size), c.byref(prop), c.c_uint64())
        check(d.cuMemMap, ptr, c.c_size_t(size), c.c_size_t(), handle, c.c_uint64())
        check(d.cuMemSetAccess, ptr, c.c_size_t(size), c.byref(access), c.c_size_t(1))
    elif allocator == "async":
        stream, pool = c.c_void_p(), c.c_void_p()
        check(d.cuStreamCreate, c.byref(stream), 1)
        check(d.cuDeviceGetDefaultMemPool, c.byref(pool), 0)
        check(d.cuMemAllocAsync, c.byref(ptr), c.c_size_t(size), stream)
        check(d.cuStreamSynchronize, stream)
        # Include the per-thread default stream and a native small request.
        for n in (1024, 4 << 20, 8 << 20):
            temp = c.c_uint64()
            check(d.cuMemAllocFromPoolAsync_ptsz, c.byref(temp), c.c_size_t(n), pool, None)
            check(d.cuMemsetD8Async_ptsz, temp, 17, c.c_size_t(n), None)
            check(d.cuMemFreeAsync_ptsz, temp, None)
        check(d.cuCtxSynchronize)
        check(d.cuMemGetInfo_v2, c.byref(free), c.byref(total))
    elif allocator in ("opaque", "custom"):
        # Keep an existing mapping through withdrawal, then use both it and
        # the driver-owned pointer while a second process has the lease.
        check(d.cuMemAlloc_v2, c.byref(ptr), c.c_size_t(size))
        managed = c.c_uint64()
        if allocator == "custom":
            class PoolProps(c.Structure):
                _fields_ = [("allocType", c.c_int), ("handles", c.c_int),
                            ("locationType", c.c_int), ("device", c.c_int),
                            ("security", c.c_void_p), ("limit", c.c_size_t),
                            ("reserved", c.c_ubyte * 56)]
            pool = c.c_void_p()
            props = PoolProps(allocType=1, locationType=1)
            check(d.cuMemPoolCreate, c.byref(pool), c.byref(props))
            check(d.cuMemAllocFromPoolAsync, c.byref(managed), c.c_size_t(size), pool, None)
            check(d.cuCtxSynchronize)
            used = c.c_uint64()
            check(d.cuMemPoolGetAttribute, pool, 7, c.byref(used))  # USED_MEM_CURRENT
            assert used.value >= size
        else:
            check(d.cuMemAllocManaged, c.byref(managed), c.c_size_t(4096), 1)
    else:
        check(d.cuMemAlloc_v2, c.byref(ptr), c.c_size_t(size))
    if allocator == "small":
        # Reproduce the number of live small buffers at the vision preflight.
        # Even 2 KiB requests previously took a separate 2 MiB mapping here.
        check(d.cuMemGetInfo_v2, c.byref(free), c.byref(total))
        before = free.value
        small = []
        for i in range(658):
            buf = c.c_uint64()
            check(d.cuMemAlloc_v2, c.byref(buf), c.c_size_t(2048))
            check(d.cuMemsetD8_v2, buf, i % 251, c.c_size_t(2048))
            small.append(buf)
        check(d.cuCtxSynchronize)
        assert len({buf.value for buf in small}) == len(small)
        check(d.cuMemGetInfo_v2, c.byref(free), c.byref(total))
        print("658 buffers, free MiB before/after", before >> 20, free.value >> 20,
              file=sys.stderr, flush=True)
        assert before <= free.value + (256 << 20), "unexpected small allocation cost on an idle GPU"
    value = os.getpid() % 251
    check(d.cuMemsetD8_v2, ptr, value, c.c_size_t(size))
    params = (c.c_void_p * 1)(c.addressof(ptr))
    result = c.create_string_buffer(size)
    print("allocated", free.value, total.value, flush=True)
    for _ in sys.stdin:
        if allocator == "vmm":
            props = Props()
            check(d.cuMemGetAllocationPropertiesFromHandle, c.byref(props), handle)
            assert (props.type, props.location.type, props.location.id) == (1, 1, 0)
            other = c.c_uint64(ptr.value + size)
            check(d.cuMemMap, other, c.c_size_t(size), c.c_size_t(), handle, c.c_uint64())
            check(d.cuMemSetAccess, ptr, c.c_size_t(2*size), c.byref(access), c.c_size_t(1))
            ref = c.c_uint64()
            check(d.cuMemRetainAllocationHandle, c.byref(ref), other)
            assert ref.value == handle.value
            check(d.cuMemRelease, ref)
            check(d.cuMemcpyDtoH_v2, result, other, c.c_size_t(size))
            assert result.raw == bytes([value]) * size
            check(d.cuMemUnmap, other, c.c_size_t(size))
        if allocator in ("opaque", "custom"):
            check(d.cuMemsetD8_v2, managed, value, c.c_size_t(4096))
            check(d.cuMemcpyDtoH_v2, result, managed, c.c_size_t(4096))
            assert result.raw[:4096] == bytes([value]) * 4096
        check(d.cuLaunchKernel, kernel, size // 1024, 1, 1, 256, 1, 1,
              0, c.c_void_p(), params, c.c_void_p())
        check(d.cuCtxSynchronize)
        check(d.cuMemcpyDtoH_v2, result, ptr, c.c_size_t(size))
        value ^= 255
        if result.raw != bytes([value]) * size:
            raise RuntimeError("data changed across GPU handoff")
        if allocator == "small":
            sample = c.create_string_buffer(2048)
            for i, buf in enumerate(small):
                check(d.cuMemcpyDtoH_v2, sample, buf, c.c_size_t(2048))
                assert sample.raw == bytes([i % 251]) * 2048
        print("verified", flush=True)
    if allocator == "small":
        for i, buf in enumerate(small):
            if i % 2:
                check(d.cuMemFreeAsync, buf, None)
            else:
                check(d.cuMemFree_v2, buf)
        check(d.cuCtxSynchronize)
    if allocator == "vmm":
        check(d.cuMemUnmap, ptr, c.c_size_t(size))
        check(d.cuMemRelease, handle)
        check(d.cuMemAddressFree, ptr, c.c_size_t(2*size))
    elif allocator == "async":
        check(d.cuMemFreeAsync, ptr, stream)
        check(d.cuStreamSynchronize, stream)
        check(d.cuStreamDestroy_v2, stream)
        check(d.cuMemGetInfo_v2, c.byref(free), c.byref(total))
    else:
        check(d.cuMemFree_v2, ptr)
        if allocator == "opaque":
            check(d.cuMemFree_v2, managed)
        elif allocator == "custom":
            check(d.cuMemFreeAsync, managed, None)
            check(d.cuCtxSynchronize)
            check(d.cuMemPoolDestroy, pool)
    check(d.cuModuleUnload, module)
    check(d.cuDevicePrimaryCtxRelease_v2, 0)


def read_status(root, p):
    try:
        path = root / f"app-{p.pid}"
        if os.name == "nt":
            # Share deletion with the worker's delete-on-close handle.
            import ctypes as c
            import msvcrt

            open_shared = c.windll.kernel32.CreateFileW
            open_shared.restype = c.c_void_p
            handle = open_shared(str(path), 0x80000000, 7, None, 3, 0, None)
            if handle == c.c_void_p(-1).value:
                return []
            with os.fdopen(msvcrt.open_osfhandle(handle, os.O_RDONLY), encoding="utf-8") as f:
                return f.readline().strip().split("\t")
        return path.read_text(encoding="utf-8").partition("\n")[0].split("\t")
    except OSError:
        return []


def test(base, library, controller, contend=False, allocator="sync"):
    win = os.name == "nt"
    root = base / "vramshift-auto"
    env = dict(os.environ, **{("LOCALAPPDATA" if win else "XDG_CONFIG_HOME"): str(base)})
    env.pop("CUDA_INJECTION64_PATH", None)

    def cli(*args):
        return json.loads(subprocess.check_output([controller, "auto", *args], env=env))["result"]

    driver = None
    if controller:
        enabled = cli("enable", "--session")
        library = enabled["library"]
        driver = enabled.get("driver_dir")
    else:
        root.mkdir(mode=0o700)
        (root / "enabled").write_text(str(library), encoding="utf-8")
        (root / "rules").write_bytes(b"")
        if not win and library.name == "libcuda.so.1":
            driver = str(library.parent)
    env["CUDA_INJECTION64_PATH"] = str(library)
    if driver:
        env["LD_LIBRARY_PATH"] = os.pathsep.join(filter(None, (driver, env.get("LD_LIBRARY_PATH"))))
    if contend and not driver:
        raise RuntimeError("Three-client contention test requires a Linux live gate")
    children = []

    def start(mode="sync"):
        # A Windows venv launcher spawns the CUDA interpreter under a second
        # PID. Start the interpreter directly so app-<pid> tracks our worker.
        # This fixture only imports the standard library and driver_client.
        exe = getattr(sys, "_base_executable", None) if win else None
        p = subprocess.Popen([exe or sys.executable, "-B", __file__, "--worker", "--allocator", mode], env=env,
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        children.append(p)
        return p

    def status(p):
        return read_status(root, p)

    def wait_for(p, state, turn):
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline and p.poll() is None:
            row = status(p)
            if len(row) == 5 and row[0] == state and int(row[2]) >= turn:
                print(p.pid, *row, flush=True)
                return
            time.sleep(.025)
        raise RuntimeError(f"missing {state} {turn}: {[(c.poll(),status(c)) for c in children]}")

    try:
        a = start(allocator)
        native = allocator in ("opaque", "custom")
        wait_for(a, "bypassed" if native else "active", 1)
        assert a.stdout.readline().startswith("allocated")
        b = start()
        if not win and not driver:
            wait_for(b, "waiting", 0)
            assert status(a)[0] == "active"
            # Simulate an abrupt exit. File ownership must disappear even
            # without the first application's cooperation.
            a.kill()
            a.wait(timeout=10)
            wait_for(b, "active", 1)
            assert b.stdout.readline().startswith("allocated")
            b.stdin.write("step\n")
            b.stdin.flush()
            assert b.stdout.readline().strip() == "verified"
            if controller:
                assert len(cli("status")["apps"]) == 1
                cli("rule", status(b)[4], "exclude")
                c = start()
                assert c.stdout.readline().startswith("allocated") and not status(c)
                c.stdin.close()
                assert c.wait(timeout=10) == 0
                cli("rule", status(b)[4], "default")
                assert not cli("disable")["enabled"]
            b.stdin.close()
            assert b.wait(timeout=10) == 0
            if controller:
                assert not cli("status")["apps"]
            print("PASS Linux waiting, crash release and verified GPU output")
            return
        wait_for(b, "active", 1)
        assert b.stdout.readline().startswith("allocated")
        if native:
            for p in (a, b, a, b):
                p.stdin.write("step\n")
                p.stdin.flush()
                assert p.stdout.readline().strip() == "verified"
            assert status(a)[0] == "bypassed" and status(b)[0] == "active"
            for p in (b, a):
                p.stdin.close()
                assert p.wait(timeout=15) == 0
            print("PASS native CUDA and a scheduled peer both made progress without exiting")
            return
        assert status(a)[0] == "parked"
        if allocator == "async":
            assert int(status(a)[3]) == 16, "pending frees remained in the parked snapshot"
        if allocator == "small":
            assert int(status(a)[3]) == 16, "native buffers inflated the parked snapshot"
        if contend:
            c = start()
            wait_for(c, "active", 1)
            assert c.stdout.readline().startswith("allocated")
            for _ in range(8):
                for p in children:
                    p.stdin.write("step\n")
                    p.stdin.flush()
                for p in children:
                    assert p.stdout.readline().strip() == "verified"
            rows = [status(p) for p in children]
            assert min(int(row[2]) for row in rows) >= 3
            owners = [p for p in children if status(p)[0] == "active"]
            assert 1 <= len(owners) <= 2
            owner = owners[0]
            owner.kill()
            owner.wait(timeout=10)
            for p in children:
                if p != owner:
                    p.stdin.write("step\n")
                    p.stdin.flush()
                    assert p.stdout.readline().strip() == "verified"
                    p.stdin.close()
                    assert p.wait(timeout=15) == 0
            if controller:
                assert not cli("status")["apps"]
            print("PASS three live clients, 26 full-buffer checks and recovery after owner exit")
            return
        if controller:
            assert len(cli("status")["apps"]) == 2
            cli("rule", status(b)[4], "exclude")
        for _ in range(2):
            for p in (a, b):
                previous = status(p)
                assert len(previous) == 5 and previous[0] in ("active", "parked")
                needed = int(previous[2]) + (previous[0] == "parked")
                p.stdin.write("step\n")
                p.stdin.flush()
                wait_for(p, "active", needed)
                assert p.stdout.readline().strip() == "verified"
        assert int(status(a)[2]) >= 2
        if int(status(b)[2]) == 1:
            assert status(a)[0] == status(b)[0] == "active"
        if controller:
            c = start()
            assert c.stdout.readline().startswith("allocated") and not status(c)
            c.stdin.close()
            assert c.wait(timeout=10) == 0
            cli("rule", status(b)[4], "default")
            assert not cli("disable")["enabled"]
            c = start()
            assert c.stdout.readline().startswith("allocated") and not status(c)
            c.stdin.close()
            assert c.wait(timeout=10) == 0
        for p in (b, a):
            p.stdin.close()
            assert p.wait(timeout=15) == 0
        if controller:
            assert not cli("status")["apps"]
        print("PASS two unregistered CUDA clients, four full-buffer checks")
    finally:
        for p in children:
            if p.poll() is None:
                p.kill()
                p.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--worker", action="store_true")
    group.add_argument("--library", type=Path)
    group.add_argument("--controller", type=Path)
    parser.add_argument("--contend", action="store_true")
    parser.add_argument("--allocator", choices=("sync", "async", "vmm", "opaque", "custom", "small"), default="sync")
    args = parser.parse_args()
    if args.allocator != "sync" and (os.name != "nt" or args.contend):
        parser.error("allocator checks require the Windows automatic worker")
    if args.worker:
        worker(args.allocator)
    else:
        with tempfile.TemporaryDirectory() as tmp:
            test(Path(tmp), args.library and args.library.absolute(), args.controller and args.controller.absolute(),
                 args.contend, args.allocator)

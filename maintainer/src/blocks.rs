//! Standalone CUDA microbenchmark. The process owns all storage and the
//! entire capture. No application pointer, hook or host plugin is involved.
use super::*;
use std::io::{Read, Seek, SeekFrom};

pub(crate) const MODEL: &str = "7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5";
pub(crate) const PTX: &str = "c52de5f27dd98f8883c68934c2c382c061aa9a7960cab52807dda918127fdaf1";
const OFFSETS: [u64; 8] = [
    360893696, 424782080, 488670464, 552558848, 609350912, 666142976, 730031360, 786823424,
];
const ROWS: usize = 9728;
const K: usize = 10;
const COUNT: usize = 128;
const WIDTH: usize = 8;
fn scalar(block: &[u8], x: &[u8]) -> [i32; 2] {
    let h = &block[4..16];
    let (mut a, mut b) = (0, 0);
    for g in 0..8 {
        let (scale, offset) = if g < 4 {
            (h[g] & 63, h[g + 4] & 63)
        } else {
            (
                (h[g + 4] & 15) | ((h[g - 4] >> 6) << 4),
                (h[g + 4] >> 4) | ((h[g] >> 6) << 4),
            )
        };
        for j in 0..32 {
            let w = (block[16 + 32 * (g / 2) + j] >> (4 * (g % 2))) & 15;
            let v = i32::from(x[32 * g + j] as i8);
            a += v * i32::from(w) * i32::from(scale);
            b += v * i32::from(offset);
        }
    }
    [a, b]
}

pub(super) fn run(ptx: &Path, model: &Path, depth: usize) -> Result<()> {
    ensure!(matches!(depth, 1 | 8) && cfg!(target_pointer_width = "64"));
    ensure!(
        ["CUDA_INJECTION64_PATH", "LD_PRELOAD"]
            .iter()
            .all(|k| env::var_os(k).is_none()),
        "Use a clean lab environment"
    );
    ensure!(
        hash_file(model)? == MODEL,
        "Wrong weights for fixed tensor offsets"
    );
    let code = fs::read(ptx)?;
    ensure!(
        digest(&code) == PTX,
        "Expected the archived experiment 42 PTX"
    );
    let code = std::ffi::CString::new(code)?;
    let mut f = fs::File::open(model)?;
    let blocks = ROWS * K * depth;
    let mut weights = vec![0u8; 144 * blocks];
    for (part, &pos) in weights
        .as_chunks_mut::<{ ROWS * K * 144 }>()
        .0
        .iter_mut()
        .zip(&OFFSETS)
    {
        f.seek(SeekFrom::Start(pos))?;
        f.read_exact(part)?;
    }
    let mut seed = 24680u32;
    let values = 256 * K * depth;
    let x: Vec<u8> = (0..WIDTH * values)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        })
        .collect();
    let mut expected = Vec::with_capacity(WIDTH * blocks * 8);
    for input in x.chunks_exact(values) {
        for (i, block) in weights.as_chunks::<144>().0.iter().enumerate() {
            let k = i / (K * ROWS) * K + i % K;
            for value in scalar(block, &input[k * 256..][..256]) {
                expected.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    // This command has no other CUDA users. A private context owns every
    // graph, event and allocation, even when a validation error returns early.
    unsafe {
        let lib = libloading::Library::new(if cfg!(windows) {
            "nvcuda.dll"
        } else {
            "libcuda.so.1"
        })?;
        type Handle = usize;
        type Out = *mut Handle;
        macro_rules! api {
            ($name:ident, $($t:ty),*)=>{lib.get::<unsafe extern "system" fn($($t),*)->i32>(stringify!($name).as_bytes())?};
        }
        macro_rules! call {
            ($name:ident, $($t:ty => $v:expr),*)=>{{
                let r=api!($name,$($t),*)($($v),*);
                ensure!(r==0,"{} failed ({r})",stringify!($name));
            }};
        }
        call!(cuInit,u32=>0);
        let mut ctx = 0;
        let destroy = api!(cuCtxDestroy_v2, Handle);
        call!(cuCtxCreate_v2,Out=>&mut ctx,u32=>0,i32=>0);
        let measure = (|| -> Result<V> {
            let (mut module, mut stream, mut start, mut stop) = (0, 0, 0, 0);
            call!(cuModuleLoadData,Out=>&mut module,*const i8=>code.as_ptr());
            call!(cuStreamCreate,Out=>&mut stream,u32=>1);
            call!(cuEventCreate,Out=>&mut start,u32=>0);
            call!(cuEventCreate,Out=>&mut stop,u32=>0);
            let alloc = |n| -> Result<usize> {
                let mut ptr = 0;
                call!(cuMemAlloc_v2,Out=>&mut ptr,usize=>n);
                Ok(ptr)
            };
            let w = alloc(weights.len())?;
            let striped = alloc(weights.len())?;
            let inputs = alloc(x.len())?;
            let sums = alloc(48 * K * depth * WIDTH)?;
            let out = alloc(expected.len())?;
            for (ptr, source) in [(w, &weights), (inputs, &x)] {
                call!(cuMemcpyHtoD_v2,Handle=>ptr,*const u8=>source.as_ptr(),usize=>source.len());
            }
            call!(cuCtxSynchronize,);
            let function = |name: &str| -> Result<usize> {
                let mut ptr = 0;
                let name = std::ffi::CString::new(name)?;
                call!(cuModuleGetFunction,Out=>&mut ptr,Handle=>module,*const i8=>name.as_ptr());
                Ok(ptr)
            };
            let launch = api!(
                cuLaunchKernel,
                Handle,
                u32,
                u32,
                u32,
                u32,
                u32,
                u32,
                u32,
                Handle,
                *mut Out,
                usize
            );
            let submit = |f, groups: usize, threads, mut argv: [usize; 4]| -> Result<()> {
                let mut args = argv.each_mut().map(|a| a as Out);
                ensure!(
                    launch(
                        f,
                        groups as u32,
                        1,
                        1,
                        threads,
                        1,
                        1,
                        0,
                        stream,
                        args.as_mut_ptr(),
                        0
                    ) == 0,
                    "Kernel launch failed"
                );
                Ok(())
            };
            let mut graphs = vec![];
            let mut samples = [vec![], vec![], vec![]];
            let names = ["lanes8_1", "striped_1", "digits_1"];
            for (i, name) in names.iter().enumerate() {
                let kernel = function(name)?;
                let reduction = function(if i == 2 { "prepare" } else { "plain" })?;
                let pack = function("stripe")?;
                let (mut graph, mut exec) = (0, 0);
                call!(cuStreamBeginCapture_v2,Handle=>stream,i32=>1);
                if i != 0 {
                    submit(pack, blocks / 128, 128, [w, striped, 0, 0])?;
                }
                for n in 0..COUNT {
                    let slot = n % WIDTH;
                    let source = inputs + slot * values;
                    let sum = sums + slot * 48 * K * depth;
                    submit(reduction, K * depth, 8, [source, sum, 0, 0])?;
                    submit(
                        kernel,
                        blocks / 128 * if i == 0 { 8 } else { 1 },
                        128,
                        [
                            if i == 0 { w } else { striped },
                            source,
                            sum,
                            out + slot * 8 * blocks,
                        ],
                    )?;
                }
                call!(cuStreamEndCapture,Handle=>stream,Out=>&mut graph);
                call!(cuGraphInstantiateWithFlags,Out=>&mut exec,Handle=>graph,u64=>0);
                call!(cuGraphDestroy,Handle=>graph);
                call!(cuMemsetD8Async,Handle=>out,u8=>0x7f,usize=>expected.len(),Handle=>stream);
                call!(cuGraphLaunch,Handle=>exec,Handle=>stream);
                call!(cuStreamSynchronize,Handle=>stream);
                let mut result = vec![0u8; expected.len()];
                call!(cuMemcpyDtoH_v2,*mut u8=>result.as_mut_ptr(),Handle=>out,usize=>result.len());
                ensure!(result == expected, "{name} differs from scalar decode");
                graphs.push(exec);
            }
            for round in 0..12 {
                for offset in 0..3 {
                    let i = (round + offset) % 3;
                    call!(cuEventRecord,Handle=>start,Handle=>stream);
                    call!(cuGraphLaunch,Handle=>graphs[i],Handle=>stream);
                    call!(cuEventRecord,Handle=>stop,Handle=>stream);
                    call!(cuEventSynchronize,Handle=>stop);
                    let mut ms = 0.0;
                    call!(cuEventElapsedTime,*mut f32=>&mut ms,Handle=>start,Handle=>stop);
                    ensure!(ms.is_finite() && ms > 0.0);
                    samples[i].push(ms * 1000. / COUNT as f32);
                }
            }
            for g in graphs {
                call!(cuGraphExecDestroy,Handle=>g);
            }
            Ok(
                json!({"platform":env::consts::OS,"ptx":PTX,"model":MODEL,"matrices":depth,
                "products":COUNT,"scalar_blocks":blocks*WIDTH,"result":digest(&expected),"names":names,"us":samples}),
            )
        })();
        let closed = destroy(ctx);
        let report = measure?;
        ensure!(closed == 0, "CUDA context cleanup failed");
        println!("{report}");
    }
    Ok(())
}

#[test]
fn signed_extremes() {
    let w = [255u8; 144];
    for v in [-128i32, 127, 0, 1, -1] {
        assert_eq!(
            scalar(&w, &[v as u8; 256]),
            [v * 15 * 63 * 256, v * 63 * 256]
        );
    }
}

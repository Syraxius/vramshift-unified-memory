//! Rebuild the SysV x86-64 driver signature table using trusted local CUDA headers.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
fn types(header: &str) -> Result<BTreeMap<&str, Vec<&str>>> {
    let mut functions = BTreeMap::new();
    let word = |c: char| c == '_' || c.is_ascii_alphanumeric();
    for declaration in header.split(';') {
        let Some((_, signature)) = declaration.split_once("CUresult ") else {
            continue;
        };
        let Some((name, args)) = signature.split_once('(') else {
            continue;
        };
        let name = name.trim();
        if !name.starts_with("cu")
            || !name.chars().all(word)
            || !name.as_bytes().get(2).is_some_and(u8::is_ascii_uppercase)
        {
            continue;
        }
        let args = args
            .trim()
            .strip_suffix(')')
            .context("Unexpected prototype")?;
        let mut params = Vec::new();
        for arg in args.split(',').map(str::trim) {
            if arg.is_empty() || arg == "void" {
                continue;
            }
            let ty = arg.trim_end_matches(word).trim_end();
            ensure!(
                !ty.is_empty() && ty.chars().all(|c| word(c) || c == '*' || c == ' '),
                "Unsupported parameter in {name}"
            );
            params.push(ty);
        }
        if let Some(old) = functions.insert(name, params.clone()) {
            ensure!(old == params, "Conflicting prototypes for {name}");
        }
    }
    ensure!(
        functions.contains_key("cuMemAlloc_v2"),
        "Missing driver declarations"
    );
    Ok(functions)
}
fn classify(ty: &str, facts: &str) -> Result<&'static str> {
    Ok(match (ty, facts) {
        ("CUipcEventHandle" | "CUipcMemHandle", "12 64") => "Block",
        ("CUmemLocation", "12 8") => "W",
        (_, "1 1") => "B",
        (_, "1 2") => "H",
        (_, "1 4") => "U",
        (_, "1 8") => "W",
        (_, "5 8") => "P",
        (_, "8 4") => "F",
        _ => bail!("Unsupported argument class {facts} for {ty}"),
    })
}
pub fn generate(include: &Path) -> Result<()> {
    ensure!(
        cfg!(all(target_os = "linux", target_arch = "x86_64")),
        "Run on Linux x86-64"
    );
    let tmp = tempfile::tempdir()?;
    let src = tmp.path().join("types.c");
    let exe = tmp.path().join("types");
    let mut body = "#define __CUDA_API_VERSION_INTERNAL\n#include <cuda.h>\n".to_string();
    fs::write(&src, &body)?;
    let cc = || {
        let mut cmd = Command::new("cc");
        cmd.arg("-I").arg(include).arg(&src);
        cmd
    };
    let out = cc().args(["-E", "-P"]).output()?;
    ensure!(out.status.success(), "Header preprocessing failed");
    let header = std::str::from_utf8(&out.stdout)?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let functions = types(&header)?;
    let names: BTreeSet<_> = functions.values().flatten().copied().collect();
    // phase_linux.h reads only this public x86-64 prefix of cuLaunchKernelEx.
    body.push_str("#include <stddef.h>\n_Static_assert(offsetof(CUlaunchConfig, hStream)==32, \"launch stream\");\n");
    body.push_str("#include <stdio.h>\nint main(void) {\nprintf(\"%d\\n\", CUDA_VERSION);\n");
    for ty in &names {
        body +=
            &format!("printf(\"%d %zu\\n\", __builtin_classify_type(*({ty} *)0), sizeof({ty}));\n");
    }
    fs::write(&src, body + "}\n")?;
    ensure!(
        cc().arg("-o").arg(&exe).status()?.success(),
        "Type probe failed"
    );
    let output = Command::new(exe).output()?;
    ensure!(output.status.success());
    let mut lines = std::str::from_utf8(&output.stdout)?.lines();
    let version: u32 = lines.next().context("No version")?.parse()?;
    let mut abi = BTreeMap::new();
    for ty in names {
        abi.insert(ty, classify(ty, lines.next().context("Missing type")?)?);
    }
    ensure!(lines.next().is_none());
    println!(
        "/* Generated with vramshift-lab abi from the CUDA {}.{} public Driver API. */",
        version / 1000,
        version % 1000 / 10
    );
    for (name, types) in functions {
        let kind = match name {
            "cuGetProcAddress" | "cuGetProcAddress_v2" => continue,
            "cuMemAlloc" | "cuMemAlloc_v2" => "SIZED_API",
            "cuMemCreate" => "VMM_API",
            "cuMemGetInfo_v2" => "INFO_API",
            "cuMemAllocManaged" => "MANAGED_API",
            "cuMemFree" | "cuMemFree_v2" | "cuMemFreeAsync" | "cuMemFreeAsync_ptsz" => "FREE_API",
            "cuLaunchKernel" | "cuLaunchKernel_ptsz" => "KERNEL_API",
            "cuLaunchKernelEx" | "cuLaunchKernelEx_ptsz" => "EXTENDED_API",
            "cuGraphLaunch" | "cuGraphLaunch_ptsz" => "GRAPH_API",
            "cuMemcpyHtoDAsync" | "cuMemcpyHtoDAsync_v2" | "cuMemcpyHtoDAsync_v2_ptsz" => {
                "UPLOAD_API"
            }
            "cuMemcpyDtoHAsync" | "cuMemcpyDtoHAsync_v2" | "cuMemcpyDtoHAsync_v2_ptsz" => {
                "DOWNLOAD_API"
            }
            _ => "API",
        };
        let vars: Vec<_> = (0..types.len()).map(|i| format!("a{i}")).collect();
        let decl = if types.is_empty() {
            "void".to_string()
        } else {
            types
                .iter()
                .zip(&vars)
                .map(|(ty, var)| format!("{} {var}", abi[ty]))
                .collect::<Vec<_>>()
                .join(", ")
        };
        println!("{kind}({name}, ({decl}), ({}))", vars.join(", "));
    }
    Ok(())
}
#[test]
fn conflicting_prototypes_and_unknown_layouts_are_rejected() {
    assert!(types("CUresult cuMemAlloc_v2(int a);CUresult cuMemAlloc_v2(int *a);").is_err());
    assert!(classify("Foo", "12 64").is_err());
    assert_eq!(classify("CUipcMemHandle", "12 64").unwrap(), "Block");
}
#[test]
fn result_as_parameter_is_preserved() {
    let t=types("CUresult cuMemAlloc_v2(int a);CUresult cuGetErrorName(CUresult result, const char **pStr);").unwrap();
    assert_eq!(t["cuGetErrorName"], ["CUresult", "const char **"]);
}

# Test your stack

For everyday checks use [automatic sharing](automatic.md#verify-your-apps). The source tools below need an idle GPU, trusted local weights and curl on PATH. Build with `cargo build --locked --release --manifest-path maintainer/Cargo.toml`. Use the lab executable in `maintainer/target/release`.

## Separate catalog tests

The [package simulations](../maintainer/src/smoke/drivers) use isolated catalogs, driver simulations and the real controller. For saved profiles follow [the CLI guide](cli.md). The graph test below uses existing automatic workers.

## Preview

Use a dedicated loopback llama.cpp and ComfyUI with distinct ports, unauthenticated endpoints, an empty queue and ComfyUI caching disabled. Inspect your trusted API graph. Use a `KSampler` node with an integer step count, one to five increasing interior steps and `SaveImage` output. Ensure the sampler executes on both runs.

~~~text
vramshift-lab stack preview KIT GRAPH.json NODE 2,5 LLM_PORT COMFY_PORT LLM_PID COMFY_PID
~~~

Get the PIDs from `vramshiftctl auto status`. Preview checks the manifest, graph shape, worker identity and listener ownership. It prints a token bound to those inputs without submitting work.

## Run once

Approve **two generations** and local test prompts before using the token.

~~~text
vramshift-lab stack run KIT GRAPH.json NODE 2,5 LLM_PORT COMFY_PORT LLM_PID COMFY_PID HASH
~~~

A warmup records a deterministic answer. The first job runs the graph and then asks the questions. During the second, the client follows the original prompt ID on the ComfyUI WebSocket and asks at the chosen steps. If contact is lost, check the job ID from stderr against the queue and history. Never resubmit on timeout.

## Interpret results

Require exit code zero and `passed: true`. Compare both `total_ms` values, per-request timings and render time. The client checks reply hashes, decoded PNG frames, instance identity and GPU turns. Missing transitions or steps fail the check.

For a diagnostic server pair, compare a direct completion with six alternating completions in temporary llama.cpp instances. This launches processes using the supplied executable and model.

~~~text
vramshift-lab pair KIT LLAMA_SERVER GGUF CONTEXT
~~~

Before starting, run `LLAMA_SERVER --list-devices` from the same shell. Look for `CUDA0`. If it is missing, check that the server can load the matching CUDA runtime and cuBLAS. On Linux, `ldd /path/to/libggml-cuda.so` shows missing dependencies in a trusted build. Keep any library search path changes local to that shell. The lab also checks the server's own CUDA buffer log before recording a reply.

The first request goes to a separate direct launch. Then the client starts two servers in a temporary profile and alternates requests between them. Each managed reply must match the original text digest and record a new GPU turn for the requested worker. The report includes the context length, kit revision and manifest hash. Times exclude server startup.

When the servers fit together, use a separate test for shared residency.

~~~text
vramshift-lab pair --co-resident KIT LLAMA_SERVER GGUF CONTEXT
~~~

It records all ten managed requests. Allow three cycles for launch, initial parking and memory growth. For the last two cycles both workers must report `active` with unchanged GPU turn counters. The test stops after this fixed window. Use the [two context sizes](../evidence/v1/#windows) to see how to interpret the results.

## Contribute another GPU

Review locally first. Include revision, OS, GPU, driver, model, settings, launch order and failures. Remove paths, prompts, private endpoints, tokens and generated content. [Older formats](v1.md#what-moved)

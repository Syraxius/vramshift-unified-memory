# Set up VRAMShift Unified Memory with an agent

Paste the [README prompt](../README.md#setup-with-an-agent) into an agent that can work on your machine. The [setup skill](../skills/vramshift-setup/SKILL.md) selects the latest published release unless you request a specific tag. It checks the download and your GPU before enabling automatic sharing.

| Task | Instructions |
| --- | --- |
| Install the release and test the GPU | [vramshift-setup](../skills/vramshift-setup/SKILL.md) |
| Find existing apps for an optional test | [vramshift-discover](../skills/vramshift-discover/SKILL.md) |
| Manage an older saved launcher profile | [vramshift-add-app](../skills/vramshift-add-app/SKILL.md) |
| Manage priorities, saved rows and live workloads | [vramshift-operate](../skills/vramshift-operate/SKILL.md) · [CLI reference](cli.md) |
| Use a local LLM to run ComfyUI tools and review their output | [vramshift-workflow](../skills/vramshift-workflow/SKILL.md) · [Example workflow](local-agent.md) |

Read the [setup skill](../skills/vramshift-setup/SKILL.md) at the verified release tag. Other skills in this guide describe how to operate that version. No skill installation is required. Start with [automatic setup and verification](automatic.md). The catalog commands below support older profiles or explicit managed launches.

## Which apps should I launch?

Open your CUDA apps as usual. The dashboard lists the actual server process, such as llama-server or the Python interpreter running ComfyUI. Your editor or chat client keeps using the same API. No saved rows are needed.

| Tool | What stays connected |
| --- | --- |
| [Codex](https://developers.openai.com/codex/config-reference/) | Keep your configured model provider. For a local model, check that the server supports the Responses API and your tool calls. |
| [Claude Code](https://code.claude.com/docs/en/llm-gateway) | Keep your existing provider. An agent with an authorized local tool can submit jobs to ComfyUI even when its chat model runs in the cloud. |
| [Hermes Agent](https://github.com/NousResearch/hermes-agent/blob/main/plugins/model-providers/custom/__init__.py) | Use a compatible custom provider pointing to your local model server. Let the agent host wait for [job events](local-agent.md#wait-for-a-job-or-an-alarm). |
| [Open WebUI](https://docs.openwebui.com/getting-started/quick-start/connect-a-provider/starting-with-openai-compatible/) or [SillyTavern](https://docs.sillytavern.app/usage/api-connections/) | Keep the existing connection to llama.cpp while ComfyUI uses the GPU. |

These are client configuration examples. [Hardware results](qualification.md) name the specific servers and workflows tested. VRAMShift shares local GPU memory only. It does not translate APIs, provide a model or grant tools access to your machine. Give clients time for a restore. After a timeout, check the original job before submitting new work.

## Check a package

Use [release setup](install.md#verify-a-release-download) and the matching setup skill for published installers. For v1 use a trusted checkout, Git, Rust and an authenticated GitHub CLI. From a successful main checkout run the following in PowerShell or Bash.

~~~sh
cargo run --locked --release --manifest-path maintainer/Cargo.toml -- download main "$(git rev-parse HEAD)" kit ../VRAMShift-portable
~~~

The helper checks the exact successful main workflow, GitHub attestation, archive digest and manifest, then extracts the kit. For an installer, substitute `installer` for `kit`. For the published prerelease, use the [tagged download command](install.md#verify-a-release-download) from the matching checkout. Stop on failure. If the build expired, build from source or use a verified release. Local builds are not attested.

## Choose local apps

Use `vramshiftctl auto status` to identify live workers after a CUDA call. For a requested inventory, use `vramshiftctl discover` with optional repeated `--root PATH` arguments. Confirm the executable, model and intended settings with the user. Automatic sharing requires no catalog. Only add profiles on request.

## Add apps from a file

Only use this section when the user explicitly wants saved CLI launch profiles. Automatic sharing needs no file.

Run the helper from the extracted kit. Use the same [CLI](cli.md) as the operations skill. The helper never sends the catalog to a remote service. It reports app names, IDs, ports and status. Keep its output local. Opening a catalog through `status` migrates any legacy XML once and preserves the original. The preview can create the catalog directory and lock file. It leaves saved rows untouched.

~~~powershell
$ctl = '.\vramshiftctl.exe'
& $ctl status
if ($LASTEXITCODE) { throw 'Cannot read the catalog' }
& $ctl check-gpu
if ($LASTEXITCODE) { throw 'Check the GPU before continuing' }
$plan = & $ctl preview $inputFile | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'Check the proposed definitions' }
$plan.result.changes
# Apply only if the plan matches the requested setup.
& $ctl apply $inputFile --preview $plan.result.preview
~~~

On Linux use `./vramshiftctl` with the same arguments. The helper prints one JSON object. On failure it exits nonzero with an `error`. Read `result` only after success. Standard status omits environment values, arguments, working folders and stop tokens.

For kits offering `auto status`, follow [automatic sharing](../tray/README.md#automatic-gpu-sharing) before using catalog commands. On Linux, verify [session inheritance](linux.md#automatic-sharing), `live_swapping` and the expected process IDs. During a handoff look for an increasing turn count on the same processes. A resident workload may need to finish first. The [Linux test record](../evidence/linux-automatic-4070.json) covers two persistent llama.cpp servers and a local LLM answering during a video render.

Create a private JSON file outside the checkout. This example assumes two **existing** installations. Substitute real paths, models and supported launch flags. On Windows use absolute paths such as `C:/AI/llama/llama-server.exe` or `C:/AI/ComfyUI/.venv/Scripts/python.exe`. Keep the working directory separate from the interpreter location.

~~~json
[
  {
    "Name": "Local LLM", "Adapter": "llama", "Rank": "3",
    "File": "/opt/llama/llama-server", "Folder": "/opt/llama",
    "Arguments": "-m /models/local.gguf --host 127.0.0.1 --port 8080 -c 2048 -np 1 --slots",
    "Url": "http://127.0.0.1:8080/v1", "CopyUrl": "true"
  },
  {
    "Name": "Local renderer", "Adapter": "comfy", "Rank": "2",
    "File": "/opt/comfy/.venv/bin/python", "Folder": "/opt/comfy/ComfyUI",
    "Arguments": "main.py --listen 127.0.0.1 --port 8188 --disable-cuda-malloc --disable-all-custom-nodes --disable-auto-launch",
    "Url": "http://127.0.0.1:8188"
  }
]
~~~

Each entry is an ordinary editable row. The helper adds or reuses entries in one atomic catalog write. Preview binds the proposed fields and existing catalog revision. If a row name already has different settings, use `update ID FILE --revision REV` for an intended edit or choose a different name. Rows sharing a port are alternatives. Check for outside listeners before starting. For keys use an existing restricted file, for example `"Variables":"LLAMA_API_KEY=@file:C:/private/local.key"`. Never put secrets in the example, process arguments or reports.

Ordinary Windows Basalt launches use automatic sharing. A managed Basalt row requires a separately installed [host integration](v1.md#import-an-explicit-catalog).

## Verify a real handoff

For automatic sharing, [check the original PIDs, turns and job ID](automatic.md#verify-your-apps) after submitting a single workflow through the normal endpoint. The steps below only apply to saved launch profiles.

For existing llama.cpp and ComfyUI rows, [preview and run the stack checker](test-your-stack.md). It can compare the user's own workflow with an uninterrupted control. For other integrations or manual verification follow these steps.

1. Inspect the gpu_check field of status and wait for any running test. On an idle GPU, require a successful `check-gpu` result with positive `switches` and `bytes`. This tests small workers only. Start with disposable inputs and a workflow the user has approved. Leave unrelated apps alone.
2. Run `status` and then `start ID --revision REVISION` using the first row. Keep the resulting PID and instance ID in local memory. Send a small deterministic request directly to its loopback server. For llama.cpp, POST `{"prompt":"Hello","n_predict":6,"temperature":0}` to `/completion`. Require a nonempty reply and retain its hash. Use existing authentication without printing the key.
3. Start the ComfyUI row using fresh status. POST an approved API graph wrapped in `{"prompt": GRAPH}` to `/prompt`. Keep its returned prompt ID. Have the host [watch this job](local-agent.md#wait-for-a-job-or-an-alarm) with a bounded deadline. Wait for `/history/ID` to report success for that exact ID. Verify the output files and expected dimensions. A queue acknowledgement is insufficient. Use small inputs and adequate client timeouts. Avoid repeated health polling of parked servers.
4. Repeat the LLM request, verify the response and report any difference. Use `status` to check original PIDs, changes of owner and new `restored` or `Restored` transfers for this run. Distinguish waiting for idle from interrupting active sampling. Without a verified transfer, report the specific applications tested and leave GPU sharing unconfirmed. Without a matched solo run, pixel equality is unknown.
5. Unless asked to leave them running, use `stop ID --instance INSTANCE` on the disposable instances in reverse order. Recheck status. If a process changed or is busy, preserve it. For rollback, remove only your own new stopped rows using `remove ID --revision REV` from fresh status. Keep original app settings, model files and older kits.

See [local workload checks](test-your-stack.md) for dedicated automatic workers.

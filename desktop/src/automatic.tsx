import { useState } from "react";

export type AutoState = {
  error?: string;
  enabled: boolean;
  needs_setup?: boolean;
  login: boolean;
  this_install: boolean;
  live_swapping?: boolean;
  apps: {
    name: string;
    pid: number;
    started?: string;
    worker_matches?: boolean | null;
    state: string;
    priority: string;
    turns: number;
    tracked_mib: number | null;
    memory_owner?: "driver";
    scheduling?: {
      mode: "observe" | "once" | "driver" | "managed" | "pressure";
      pressure?: {
        drains: number;
        pending_probes: number;
        waits: number;
        delay_us: number;
      };
      samples: number;
      yields: number;
      delay_us: number;
      early_bytes: number;
      retained_bytes: number;
    };
    operation?: string;
    wait_reason?: string;
    elapsed_ms?: number;
    recovery_stage?: string;
    last_memory_outcome?: string;
    admission?: {
      policy: "fixed" | "adaptive" | "elastic";
      reason: string;
      peak_bytes: number;
      reserved_bytes: number;
      grants: number;
      conflicts: number;
      growth: number;
      preflights: number;
      deferred: number;
    };
  }[];
  rules: Record<string, string>;
};

export const states: Record<string, string> = {
  exited: "Exited",
  ready: "Ready",
  waiting: "Waiting for GPU",
  active: "Using GPU",
  parked: "In system RAM",
  saving: "Saving to RAM",
  restoring: "Restoring",
  retrying: "Waiting to restore",
  resident: "Stays resident",
  bypassed: "Native CUDA",
};
const admissionReasons: Record<string, string> = {
  sampling: "Measuring GPU memory",
  unstable: "Waiting for a stable memory estimate",
  oversize: "Working set exceeds the sharing budget",
  reserved: "Reserved a share of GPU memory",
  conflict: "Could not reserve both memory ranges",
  growth: "An allocation needed more room",
  recheck: "The app checked available memory",
  busy: "Waiting for a free slot or a queued app",
  cooldown: "Waiting before trying to share again",
  restore_low: "Too little free memory to restore alongside another app",
};

const waits: Record<string, string> = {
  lease: "Waiting for another app to yield",
  acquire: "Waiting to acquire the GPU lease",
  unlock: "Retrying lease release",
  driver: "Waiting for the driver to confirm state",
  fence: "Waiting for GPU work to finish",
  host_memory: "Waiting for system memory to save this app",
  restore: "Waiting for memory to restore this app",
};

const memory: Record<string, string> = {
  recovered: "Reached the free memory target",
  contention: "Another call was in progress",
  unsafe_mapping: "The mapping could not move safely",
  incomplete_fence: "GPU work had not finished",
  unsupported: "The driver lacks a required operation",
  budget_exhausted: "Reached the transfer limit",
  capacity: "Insufficient system memory",
  no_candidate: "No eligible buffers fit",
  scratch: "Temporary memory unavailable",
  move_failed: "Transfer failed",
  rolled_back: "Restored the original mapping",
  driver_error: "The driver could not report capacity",
  below_target: "Free memory remained below target",
};

export function WorkerDetails({ apps }: { apps: AutoState["apps"] }) {
  const details = apps.filter(
    (a) =>
      a.wait_reason || a.last_memory_outcome || a.admission || a.scheduling,
  );
  if (!details.length) return null;
  return (
    <div
      className="worker-details"
      role="region"
      aria-label="Worker diagnostics"
    >
      <h2>GPU handoffs</h2>
      {details.map((a) => (
        <div key={a.pid}>
          <b>
            {a.name} · PID {a.pid}
          </b>
          {a.wait_reason && (
            <p>
              {waits[a.wait_reason]} · {Math.floor((a.elapsed_ms ?? 0) / 1000)}{" "}
              s
            </p>
          )}
          {a.scheduling && (
            <p>
              {a.scheduling.mode === "observe"
                ? "Observing only"
                : a.scheduling.mode === "once"
                  ? "Upload timing"
                  : "Priority scheduling"}{" "}
              · {a.scheduling.samples} completion samples ·{" "}
              {a.scheduling.yields} waits ·{" "}
              {Math.round(a.scheduling.delay_us / 1000)} ms{" "}
              {a.scheduling.mode === "pressure"
                ? "yielding to a peer"
                : "total wait"}
              {a.scheduling.mode === "managed" &&
                " · " +
                  Math.round(a.scheduling.early_bytes / 1048576) +
                  " MiB restored early · " +
                  Math.round(a.scheduling.retained_bytes / 1048576) +
                  " MiB retained across handoffs"}
            </p>
          )}
          {a.scheduling?.mode === "pressure" && (
            <p>
              Background pacing ·{" "}
              {a.scheduling.pressure ? (
                <>
                  {a.scheduling.pressure.pending_probes} checks found unfinished
                  work · {a.scheduling.pressure.waits} waits ·{" "}
                  {Math.round(a.scheduling.pressure.delay_us / 1000)} ms before
                  submission
                </>
              ) : (
                "Stream timing unavailable"
              )}
            </p>
          )}
          {a.admission && (
            <>
              <p>
                Last sharing decision · {admissionReasons[a.admission.reason]}
              </p>
              <p>
                {
                  { adaptive: "Adaptive", fixed: "Fixed", elastic: "Elastic" }[
                    a.admission.policy
                  ]
                }{" "}
                budget
                {a.admission.peak_bytes > 0 &&
                  " · " +
                    Math.ceil(a.admission.peak_bytes / 1048576) +
                    " MiB observed"}
                {a.admission.reserved_bytes > 0 &&
                  " · " +
                    Math.ceil(a.admission.reserved_bytes / 1048576) +
                    " MiB reserved"}
              </p>
              <p>
                Grants {a.admission.grants} · Conflicts {a.admission.conflicts}{" "}
                · Growth requests {a.admission.growth} · Memory checks{" "}
                {a.admission.preflights} · Deferrals {a.admission.deferred}
              </p>
            </>
          )}
          {a.last_memory_outcome && (
            <p>Last memory check · {memory[a.last_memory_outcome]}</p>
          )}
        </div>
      ))}
    </div>
  );
}

const choices: Record<string, string> = {
  exclude: "Exclude",
  high: "High priority",
  normal: "Normal priority",
  low: "Low priority",
};

export function Automatic({
  state,
  linux,
  busy,
  act,
}: {
  state: AutoState;
  linux: boolean;
  busy: boolean;
  act: (args: string[]) => Promise<boolean>;
}) {
  const [name, setName] = useState("");
  const [rule, setRule] = useState("exclude");
  if (state.error) return <aside role="alert">{state.error}</aside>;
  const { enabled, apps, rules } = state;
  const notice = !enabled
    ? "New apps run without VRAMShift. Apps already sharing keep going."
    : !state.this_install
      ? "Another installed version is handling new apps."
      : !state.login
        ? "Sharing is on for this session only."
        : null;
  const saved = Object.entries(rules);
  const excluded = (name: string) =>
    saved.some(
      ([program, kind]) =>
        kind === "exclude" &&
        (linux
          ? program === name
          : program.toLowerCase() === name.toLowerCase()),
    );
  return (
    <div className="automatic">
      <section>
        <div className="auto-line">
          <h2>Automatic GPU sharing</h2>
          <button
            type="button"
            role="switch"
            aria-label="Automatic GPU sharing"
            aria-checked={enabled}
            disabled={busy}
            onClick={() => act([enabled ? "disable" : "enable"])}
          >
            {enabled ? "On" : "Off"}
            <span aria-hidden />
          </button>
        </div>
        <p>
          {linux && !state.live_swapping
            ? "Live switching is unavailable on this setup. Each app waits until the previous one exits."
            : linux
              ? "Keep your apps open. Supported CUDA workloads take turns and resume when they need the GPU."
              : "Automatically share GPU memory across CUDA applications. Restart existing apps to include them."}
          {linux &&
            !notice &&
            !apps.length &&
            " Sign out and back in once to apply the login settings."}
        </p>
        {notice && <div className="auto-note">{notice}</div>}
      </section>
      <section>
        <h2>CUDA processes · {apps.length}</h2>
        {!apps.length && (
          <p>
            {enabled
              ? "New CUDA apps will appear here."
              : "Turn on sharing, then open a CUDA app to see it here."}
          </p>
        )}
        {apps.map((app) => (
          <div className="auto-line auto-app" key={app.pid}>
            <div>
              <b>{app.name}</b>
              <small>
                PID {app.pid} · {app.priority} priority
              </small>
            </div>
            <div>
              <b>{states[app.state]}</b>
              {app.worker_matches === false && (
                <small>
                  Different build. Restart this app after its job finishes.
                </small>
              )}
              {app.worker_matches === null && (
                <small>Worker version unknown</small>
              )}
              {app.wait_reason && (app.elapsed_ms ?? 0) >= 2000 && (
                <small>
                  {waits[app.wait_reason]} ·{" "}
                  {Math.floor((app.elapsed_ms ?? 0) / 1000)} s
                </small>
              )}
              <small>
                {app.memory_owner === "driver"
                  ? "Windows manages GPU memory"
                  : app.turns + (app.turns === 1 ? " GPU turn" : " GPU turns")}
                {app.tracked_mib
                  ? " · " +
                    (app.tracked_mib >= 1024
                      ? (app.tracked_mib / 1024).toFixed(1) + " GiB"
                      : app.tracked_mib + " MiB") +
                    " tracked"
                  : ""}
              </small>
            </div>
            {excluded(app.name) ? (
              <small>Excluded next time</small>
            ) : (
              <button
                disabled={busy}
                onClick={() => act(["rule", app.name, "exclude"])}
              >
                Exclude next time
              </button>
            )}
          </div>
        ))}
        {apps.length > 0 && (
          <p>
            Turning sharing off leaves these processes running. Close them
            before starting a separate CLI session.
          </p>
        )}
        {apps.some((app) => app.state === "resident") && (
          <p>
            A process cannot safely pause. Other apps may wait until it closes.
          </p>
        )}
      </section>
      <section>
        <h2>Exclusions and priorities</h2>
        <p>
          Rules apply to every new process with the same executable name.
          Excluding {linux ? "python3" : "python.exe"} can affect several apps.
        </p>
        <form
          className="auto-line"
          onSubmit={async (e) => {
            e.preventDefault();
            if (await act(["rule", name.trim(), rule])) setName("");
          }}
        >
          <input
            aria-label="Executable name"
            value={name}
            required
            maxLength={255}
            placeholder={linux ? "e.g. llama-server" : "e.g. llama-server.exe"}
            onChange={(e) => setName(e.target.value)}
          />
          <select
            aria-label="Rule"
            value={rule}
            onChange={(e) => setRule(e.target.value)}
          >
            {Object.entries(choices).map(([value, title]) => (
              <option key={value} value={value}>
                {title}
              </option>
            ))}
          </select>
          <button className="primary" disabled={busy || !name.trim()}>
            Save rule
          </button>
        </form>
        {saved.map(([program, value]) => (
          <div className="auto-line auto-rule" key={program}>
            <b>{program}</b>
            <span>{choices[value]}</span>
            <button
              disabled={busy}
              aria-label={"Remove rule for " + program}
              onClick={() => act(["rule", program, "default"])}
            >
              Remove
            </button>
          </div>
        ))}
      </section>
    </div>
  );
}

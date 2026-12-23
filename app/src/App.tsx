import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { pickCheckpointSavePath, pickPath, sourceCommand } from "./files";
import { CommandButtons } from "./CommandButtons";
import { AppearanceMenu } from "./AppearanceMenu";
import { DEFAULT_APPEARANCE, applyAppearance, loadAppearance } from "./appearance";
import { ConnectPanel, type ConnectRequest } from "./ConnectPanel";
import { Prompt } from "./Prompt";
import { TraceView, watchLevel } from "./TraceView";
import { SettingsView } from "./SettingsView";
import { DEFAULT_SETTINGS, SOAR_WATCH, type Settings, loadSettings, writeStored } from "./settings";
import { Splitter, usePaneSizes } from "./Splitter";
import {
  CoreClient,
  startupOptions,
  type CompletionTarget,
  type DapEvent,
  type ThreadInfo,
  type TraceWindow,
  type Transport,
} from "./protocol";
import { isStopCommand } from "./soarText";
import { DatamapView } from "./DatamapView";
import { MemoriesView } from "./MemoriesView";
import { RulesView } from "./RulesView";
import { DesiredsPanel, GoalStack, Inspector } from "./StateViews";
import { WmIndex, type Selection, type WmView } from "./state";
import { Timeline } from "./Timeline";
import { BreakpointsPanel, useBreakpoints } from "./BreakpointsPanel";
import type { DecisionRecord, Hit } from "./history";

type Layout = "debug" | "rules" | "memories" | "datamap" | "settings";
const LAYOUTS: { key: Layout; label: string }[] = [
  { key: "debug", label: "Run" },
  { key: "rules", label: "Rules" },
  { key: "memories", label: "Memories & statistics" },
  { key: "datamap", label: "Datamap" },
  { key: "settings", label: "Settings" },
];

interface Connected {
  kernel: string;
  /** The kernel can restore earlier decisions (embedded Soar-Rust, stage 6). */
  stepBack?: boolean;
  /** Agents can be saved to checkpoint files (the debugger started the kernel). */
  checkpoints?: boolean;
}

/** Listens for keys for as long as the main window shows. */
function Shortcuts({ onKey }: { onKey: (e: KeyboardEvent) => void }) {
  const latest = useRef(onKey);
  useEffect(() => {
    latest.current = onKey;
  });
  useEffect(() => {
    const listen = (e: KeyboardEvent) => latest.current(e);
    document.addEventListener("keydown", listen);
    return () => document.removeEventListener("keydown", listen);
  }, []);
  return null;
}

// The main window's five regions, from docs/design (Figure 1): the toolbar,
// the trace and interaction window (stage 1), the goal stack and
// inspector (stage 2), and the decision timeline with breakpoints
// (stage 4). The rules layout (stage 3) and the memories layout (stage 5)
// replace them.
export function App({ transport }: { transport: Transport }) {
  const [appearance, setAppearance] = useState(DEFAULT_APPEARANCE);
  useEffect(() => {
    void loadAppearance().then((a) => {
      applyAppearance(a);
      setAppearance(a);
    });
  }, []);
  const appearanceMenu = <AppearanceMenu value={appearance} onChange={setAppearance} />;
  const [coreVersion, setCoreVersion] = useState<string | null>(null);
  const [coreError, setCoreError] = useState<string | null>(null);
  const [connected, setConnected] = useState<Connected | null>(null);
  const [connecting, setConnecting] = useState(false);
  const [connectError, setConnectError] = useState<string | null>(null);
  const [threads, setThreads] = useState<ThreadInfo[]>([]);
  const [current, setCurrent] = useState<number | null>(null);
  const [running, setRunning] = useState(false);
  const [decisions, setDecisions] = useState<Record<string, number>>({});
  /** The phase each thread runs next, from the last stop. */
  const [phases, setPhases] = useState<Record<string, string>>({});
  const [versions, setVersions] = useState<Record<number, number>>({});
  const [notice, setNotice] = useState<string | null>(null);
  // The kernel went away by itself (it crashed, or its program closed): the
  // window stays, so the trace and the last state can still be read.
  const [lost, setLost] = useState<string | null>(null);
  const lastOutput = useRef("");
  const leaving = useRef(false);
  const [lastConnect, setLastConnect] = useState<ConnectRequest | null>(null);
  // A step that cannot be undone, waiting for a yes.
  const [confirm, setConfirm] = useState<{ text: string; label: string; run: () => void } | null>(null);
  // Changes when a command is entered, so the trace shows its output.
  const [toEnd, setToEnd] = useState(0);
  const queue = useRef<{ threadId: number; command: string }[]>([]);
  const [queued, setQueued] = useState(0);
  const [runCount, setRunCount] = useState("10");
  const [newAgent, setNewAgent] = useState<string | null>(null);
  // Stage 2: working memory of the current agent and the shared selection.
  const [wm, setWm] = useState<WmIndex | null>(null);
  const [stateTick, setStateTick] = useState({ n: 0, refresh: false });
  const [selection, setSelection] = useState<Selection>({});
  const [locate, setLocate] = useState<{ index: number; n: number } | undefined>(undefined);
  // Stage 3: the rules layout, and a rule to open in it.
  const [layout, setLayoutRaw] = useState<Layout>("debug");
  // Choosing a layout by hand forgets where a rule click came from.
  // The layout a rule was opened from, for Back.
  const [backLayout, setBackLayout] = useState<Layout | null>(null);
  const setLayout = useCallback((l: Layout) => {
    setLayoutRaw(l);
    setBackLayout(null);
  }, []);
  // The Settings layout's choices, kept in the configuration file.
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [settingsLoaded, setSettingsLoaded] = useState(false);
  useEffect(() => {
    void loadSettings().then((s) => {
      setSettings(s);
      setSettingsLoaded(true);
    });
  }, []);
  const changeSettings = useCallback((patch: Partial<Settings>) => {
    setSettings((s) => ({ ...s, ...patch }));
    void writeStored(patch);
  }, []);
  const traceExtras = useMemo(() => new Set(settings.alsoShow), [settings.alsoShow]);
  // The Run layout's pane sizes, changed by dragging the bars between panes.
  const [paneSizes, setPaneSizes, resetPaneSizes] = usePaneSizes();
  const [openRule, setOpenRule] = useState<{ name: string; n: number } | undefined>(undefined);
  // The rule whose matches the Run layout's Rule matches tab shows; `n`
  // changes only when a rule is picked there, which opens the tab.
  const [matchRule, setMatchRule] = useState<{ name: string; n: number } | undefined>(undefined);
  const showRule = useCallback((name: string) => {
    setOpenRule((o) => ({ name, n: (o?.n ?? 0) + 1 }));
    setMatchRule((o) => ({ name, n: o?.n ?? 0 }));
    setLayoutRaw((from) => {
      if (from !== "rules") setBackLayout(from);
      return "rules";
    });
  }, []);
  const showMatches = useCallback((name: string) => setMatchRule((o) => ({ name, n: (o?.n ?? 0) + 1 })), []);
  // Stage 4: looking back at an earlier decision, and breakpoint hits.
  const [viewing, setViewing] = useState<number | null>(null);
  const [marksPerDecision, setMarksPerDecision] = useState(false);
  // Fast Execution (no trace, timeline or breakpoints while on).
  const [fast, setFast] = useState(false);
  const [lastHit, setLastHit] = useState<Hit | null>(null);
  // The hit the notice is about, so the notice can show it.
  const [noticeHit, setNoticeHit] = useState<Hit | null>(null);
  // Recent notices, newest last, for the Messages list.
  const [messages, setMessages] = useState<{ at: string; text: string }[]>([]);
  const [showMessages, setShowMessages] = useState(false);
  // While running: the decision the trace has reached.
  const [liveDecision, setLiveDecision] = useState<number | null>(null);
  // The agent's watch level, as the trace reports it (null: not a plain level).
  const [watchNow, setWatchNow] = useState<number | null | undefined>(undefined);
  // An unsaved rule edit, kept while the Rules layout is out of sight.
  const [ruleDraft, setRuleDraft] = useState<{ rule: string; text: string } | null>(null);
  // Datamap issues found so far, for the layout's tab.
  const [datamapIssues, setDatamapIssues] = useState(0);
  const [timelineFolded, setTimelineFolded] = useState(() => {
    try {
      return localStorage.getItem("soar-debugger.timelineFolded") === "1";
    } catch {
      return false;
    }
  });
  const bumpState = useCallback((refresh: boolean) => setStateTick((t) => ({ n: t.n + 1, refresh })), []);

  const bump = useCallback((threadId?: number) => {
    setVersions((v) => {
      const next = { ...v };
      for (const id of threadId === undefined ? Object.keys(next).map(Number) : [threadId]) {
        next[id] = (next[id] ?? 0) + 1;
      }
      return next;
    });
  }, []);

  const client = useMemo(() => new CoreClient(transport), [transport]);
  // The capabilities event can come before the launch request's answer.
  const stepBackRef = useRef(false);

  // Commands run one at a time, in the order typed.
  const chain = useRef<Promise<void>>(Promise.resolve());
  const execute = useCallback(
    (threadId: number, command: string) => {
      chain.current = chain.current.then(async () => {
        try {
          await client.request("evaluate", { expression: command, context: "repl", threadId });
        } catch (e) {
          setNotice(String(e));
        }
        bump(threadId);
        // A command may change working memory (init-soar, add-wme, ...).
        bumpState(true);
      });
    },
    [client, bump, bumpState],
  );

  // New agents start at the watch level chosen in Settings. One that is not
  // at Soar's own level was set by its files, and is left alone.
  const watchSeen = useRef(new Set<number>());
  const { startupWatch } = settings;
  useEffect(() => {
    if (!settingsLoaded || running) return;
    const start = async (threadId: number) => {
      // The core reads a new agent's watch settings shortly after it appears.
      for (let i = 0; i < 20; i++) {
        const { userTrace } = await client.request<TraceWindow>("soar/trace", { threadId, count: 0 });
        if (userTrace) {
          if (watchLevel(userTrace) === SOAR_WATCH) execute(threadId, `watch ${startupWatch}`);
          return;
        }
        await new Promise((r) => setTimeout(r, 250));
      }
    };
    for (const { id } of threads) {
      if (watchSeen.current.has(id)) continue;
      watchSeen.current.add(id);
      // A failure means the agent is gone.
      if (startupWatch !== SOAR_WATCH) start(id).catch(() => {});
    }
  }, [client, threads, running, settingsLoaded, startupWatch, execute]);

  // Commands typed during a run go out at the next stop.
  const flushQueue = useCallback(() => {
    const pending = queue.current;
    queue.current = [];
    setQueued(0);
    for (const q of pending) execute(q.threadId, q.command);
  }, [execute]);

  const refreshThreads = useCallback(async () => {
    try {
      const r = await client.request<{ threads: ThreadInfo[] }>("threads");
      setThreads(r.threads);
      setCurrent((c) => (c !== null && r.threads.some((t) => t.id === c) ? c : (r.threads[0]?.id ?? null)));
    } catch {
      // Not attached.
    }
  }, [client]);

  useEffect(() => {
    client.setEventHandler((e: DapEvent) => {
      const body = e.body ?? {};
      switch (e.event) {
        case "soar/traceChanged":
          bump(body.threadId as number);
          break;
        case "continued":
          setRunning(true);
          // A notice about the last stop is out of date once a run starts.
          setNotice(null);
          setNoticeHit(null);
          break;
        case "stopped": {
          setRunning(false);
          setLiveDecision(null);
          flushQueue();
          const soar = body.soar as
            | { decisions?: Record<string, number>; phases?: Record<string, string>; hits?: Hit[] }
            | undefined;
          if (soar?.decisions) setDecisions(soar.decisions);
          setPhases(soar?.phases ?? {});
          setViewing(null);
          const hit = soar?.hits?.[0];
          if (hit) {
            setLastHit(hit);
            setNoticeHit(hit);
            setNotice(`Breakpoint: ${hit.description} (decision ${hit.decision})`);
          }
          bump();
          bumpState(false);
          break;
        }
        case "thread":
          void refreshThreads();
          break;
        case "terminated":
          setRunning(false);
          if (leaving.current) {
            setConnected(null);
            setThreads([]);
            setCurrent(null);
          } else {
            setLost(lastOutput.current.replace(/^Kernel disconnected: /, "") || "the kernel closed the connection");
          }
          break;
        case "soar/ruleFromEditor": {
          // Visual Soar loaded a rule in the agent shown, or asks for its matches.
          const threadId = body.threadId as number;
          setNotice(String(body.message));
          bump(threadId);
          bumpState(true);
          if (body.action === "matches") {
            setCurrent(threadId);
            showRule(String(body.name));
          }
          break;
        }
        case "output":
          lastOutput.current = String(body.output ?? "").trim();
          setNotice(lastOutput.current);
          break;
        case "capabilities": {
          const caps = body.capabilities as { supportsStepBack?: boolean } | undefined;
          if (caps?.supportsStepBack) {
            stepBackRef.current = true;
            setConnected((c) => (c ? { ...c, stepBack: true } : c));
          }
          break;
        }
      }
    });
  }, [client, bump, bumpState, refreshThreads, flushQueue, showRule]);

  useEffect(() => client.listen(), [client]);

  useEffect(() => {
    let cancelled = false;
    client
      .request<{ supportsStepBack?: boolean; soar?: { coreVersion?: string; kernel?: string | null } }>("initialize", {
        adapterID: "soar",
        clientID: "soar-debugger",
      })
      .then((r) => {
        if (cancelled) return;
        setCoreVersion(r.soar?.coreVersion ?? "?");
        if (r.soar?.kernel) {
          setConnected({ kernel: r.soar.kernel, stepBack: r.supportsStepBack === true });
          void refreshThreads();
        }
      })
      .catch((e: unknown) => !cancelled && setCoreError(String(e)));
    return () => {
      cancelled = true;
    };
  }, [client, refreshThreads]);

  // Read working memory when the agent stops or a command may have changed it.
  const attached = connected !== null;
  useEffect(() => {
    if (!attached || current === null || running || lost !== null) return;
    let cancelled = false;
    const args =
      viewing !== null
        ? { threadId: current, decision: viewing }
        : { threadId: current, refresh: stateTick.refresh, marks: marksPerDecision ? "decision" : "stop" };
    client
      .request<WmView>("soar/state", args)
      .then((v) => {
        if (cancelled) return;
        setWm(new WmIndex(v));
        // A command such as init-soar changes the decision without a stop.
        if (viewing === null && typeof v.decision === "number") {
          setDecisions((d) => (d[String(current)] === v.decision ? d : { ...d, [String(current)]: v.decision }));
        }
      })
      .catch((e: unknown) => {
        if (cancelled) return;
        setWm(null);
        if (viewing !== null) setNotice(String(e));
      });
    return () => {
      cancelled = true;
    };
  }, [client, attached, current, running, lost, stateTick, viewing, marksPerDecision]);

  // A new agent tab starts with nothing selected.
  const [selectionAgent, setSelectionAgent] = useState(current);
  if (selectionAgent !== current) {
    setSelectionAgent(current);
    setSelection({});
    setWm(null);
    setViewing(null);
  }

  /** Connects; `agent` names the agent to show first, if it exists. */
  const connect = async (request: ConnectRequest, agent?: string | null) => {
    const { command, args } = request;
    setLastConnect(request);
    leaving.current = false;
    lastOutput.current = "";
    setLost(null);
    setConfirm(null);
    setNotice(null);
    setNoticeHit(null);
    setLastHit(null);
    setLocate(undefined);
    setOpenRule(undefined);
    setMatchRule(undefined);
    setRuleDraft(null);
    setViewing(null);
    setSelection({});
    setLayout("debug");
    setFast(false);
    setDatamapIssues(0);
    setWatchNow(undefined);
    setMessages([]);
    setConnecting(true);
    setConnectError(null);
    stepBackRef.current = false;
    try {
      const r = await client.request<{
        soar: {
          kernel: string;
          threads: ThreadInfo[];
          checkpoints?: boolean;
          checkpoint?: { threadId: number; decision: number; warnings: string[] };
        };
      }>(command, args);
      watchSeen.current.clear();
      setConnected({ kernel: r.soar.kernel, stepBack: stepBackRef.current, checkpoints: r.soar.checkpoints === true });
      setThreads(r.soar.threads);
      const named = agent ? r.soar.threads.find((t) => t.name === agent) : undefined;
      setCurrent(r.soar.checkpoint?.threadId ?? named?.id ?? r.soar.threads[0]?.id ?? null);
      const cp = r.soar.checkpoint;
      if (cp) {
        setNotice([`Restored the checkpoint at decision ${cp.decision}.`, ...cp.warnings].join(" "));
      }
      setDecisions({});
      bump();
    } catch (e) {
      setConnectError(String(e));
    } finally {
      setConnecting(false);
    }
  };

  // Started by an application's SpawnDebugger (`-remote -port N -agent
  // NAME`): attach to its kernel at once, as the Java debugger would.
  const startupDone = useRef(false);
  useEffect(() => {
    if (coreVersion === null || connected !== null || startupDone.current) return;
    startupDone.current = true;
    void startupOptions()
      .then((o) => {
        if (!o) return;
        if (o.ignored.length > 0) setNotice(`Ignored command-line options: ${o.ignored.join(" ")}`);
        if (!o.attach) return;
        return connect({ command: "attach", args: { host: o.host ?? "127.0.0.1", port: o.port ?? 12121 } }, o.agent);
      })
      .catch((e: unknown) => setNotice(String(e)));
    // eslint-disable-next-line react-hooks/exhaustive-deps -- runs once, when the core is ready
  }, [coreVersion, connected]);

  const disconnect = async () => {
    leaving.current = true;
    await client.request("disconnect", { terminateDebuggee: true }).catch(() => {});
    setLost(null);
    setConfirm(null);
    setConnected(null);
    setThreads([]);
    setCurrent(null);
    setRunning(false);
  };

  const runCommand = useCallback(
    (command: string) => {
      if (current === null) return;
      setToEnd((n) => n + 1);
      if (running && !isStopCommand(command)) {
        queue.current.push({ threadId: current, command });
        setQueued(queue.current.length);
      } else {
        execute(current, command);
      }
    },
    [current, running, execute],
  );

  const complete = useCallback(
    async (text: string, column: number) => {
      const r = await client.request<{ targets: CompletionTarget[] }>("completions", {
        text,
        column,
        threadId: current,
      });
      return r.targets;
    },
    [client, current],
  );

  const run = (command: string, args: Record<string, unknown> = {}) =>
    client.request(command, { threadId: current, ...args }).catch((e: unknown) => setNotice(String(e)));

  const toggleFast = async () => {
    try {
      const r = await client.request<{ fast: boolean }>("soar/setFast", { fast: !fast });
      setFast(r.fast);
      bumpState(false);
    } catch (e) {
      setNotice(String(e));
    }
  };

  const saveCheckpoint = async () => {
    const agentName = threads.find((t) => t.id === current)?.name ?? "agent";
    const d = current !== null ? decisions[String(current)] : undefined;
    const path = await pickCheckpointSavePath(`${agentName}-decision-${d ?? 0}.json`);
    if (!path) return;
    try {
      const r = await client.request<{ decision: number; warnings: string[] }>("soar/saveCheckpoint", {
        threadId: current,
        path,
      });
      setNotice([`Saved a checkpoint at decision ${r.decision} to ${path}.`, ...r.warnings].join(" "));
    } catch (e) {
      setNotice(String(e));
    }
  };

  const createAgent = async (name: string) => {
    setNewAgent(null);
    try {
      const r = await client.request<{ threadId: number }>("soar/createAgent", { name });
      await refreshThreads();
      setCurrent(r.threadId);
    } catch (e) {
      setNotice(String(e));
    }
  };

  // Every notice also goes in the Messages list, since the next one replaces it.
  useEffect(() => {
    if (!notice) return;
    const at = new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
    // eslint-disable-next-line react-hooks/set-state-in-effect -- a log of what the notice state held
    setMessages((m) => [...m.slice(-49), { at, text: notice }]);
  }, [notice]);

  // How many datamap issues there are, for the Datamap tab's label.
  useEffect(() => {
    if (!attached || current === null || running || lost !== null) return;
    let cancelled = false;
    client
      .request<{ loaded: boolean; issues?: unknown[] }>("soar/datamap", { threadId: current, coverage: false })
      .then((r) => !cancelled && setDatamapIssues(r.loaded ? (r.issues?.length ?? 0) : 0))
      .catch(() => !cancelled && setDatamapIssues(0));
    return () => {
      cancelled = true;
    };
  }, [client, attached, current, running, lost, stateTick]);

  // One list of breakpoints, shown in the Breakpoints panel and set from
  // the Rules layout's "Stop on fire".
  const breakpoints = useBreakpoints(client, connected !== null && current !== null && lost === null, stateTick.n);

  // Typing goes to the prompt. A toolbar button that was clicked does not
  // keep the keyboard, or the next space or Enter would press it again.
  useEffect(() => {
    const prompt = () => {
      const p = document.getElementById("command");
      return p instanceof HTMLTextAreaElement && p.offsetParent !== null && !p.disabled ? p : null;
    };
    const editable = (el: Element | null) =>
      el instanceof HTMLElement && (/^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName) || el.isContentEditable);
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey || e.altKey || e.key.length !== 1 || e.key === " ") return;
      if (editable(document.activeElement)) return;
      prompt()?.focus();
    };
    const onClick = (e: MouseEvent) => {
      // A click made with the keyboard leaves the keyboard where it is.
      if (e.detail === 0 || !(e.target instanceof Element)) return;
      const button = e.target.closest("button");
      if (!button?.closest(".command-bar, .toolbar, .timeline-panel .panel-head")) return;
      window.setTimeout(() => {
        const at = document.activeElement;
        if (at !== button && at !== document.body) return;
        const p = prompt();
        if (p) p.focus();
        else button.blur();
      }, 0);
    };
    document.addEventListener("keydown", onKey);
    document.addEventListener("click", onClick);
    return () => {
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("click", onClick);
    };
  }, []);

  if (!connected) {
    return (
      <div className="window disconnected">
        <header className="toolbar">
          <span className="status" role="status">
            {coreError ? `Not connected: ${coreError}` : `Soar debugger · core ${coreVersion ?? "…"}`}
          </span>
          {appearanceMenu}
        </header>
        <ConnectPanel busy={connecting} error={connectError} onConnect={(r) => void connect(r)} />
      </div>
    );
  }

  const agent = threads.find((t) => t.id === current);
  const decision = current !== null ? decisions[String(current)] : undefined;
  const nRuns = Math.max(1, Number.parseInt(runCount, 10) || 1);

  const lookBack = (d: number | null, record?: DecisionRecord) => {
    setViewing(d);
    if (record) setLocate((l) => ({ index: record.traceIndex, n: (l?.n ?? 0) + 1 }));
  };
  const rerunTo = (d: number) => {
    setViewing(null);
    void run("soar/rerunTo", { decision: d });
  };
  const canStepBack = connected.stepBack === true && lost === null;
  /** Nothing can be asked of the kernel: it is running, or gone. */
  const busy = running || lost !== null;
  // Back to the latest earlier breakpoint hit. With none, it would go to
  // the earliest decision kept and drop the rest of the run, so it asks.
  const goBack = async () => {
    try {
      const t = await client.request<{ decision: number; breakpoint: boolean; now: number }>("soar/backTarget", {
        threadId: current,
      });
      if (t.breakpoint) {
        void run("reverseContinue");
        return;
      }
      setConfirm({
        text: `There is no earlier breakpoint hit. Go back to decision ${t.decision.toLocaleString()}? Decisions ${(t.decision + 1).toLocaleString()} to ${t.now.toLocaleString()} leave the timeline and cannot be brought back.`,
        label: `Go back to decision ${t.decision.toLocaleString()}`,
        run: () => void run("reverseContinue"),
      });
    } catch (e) {
      setNotice(String(e));
    }
  };
  const restoreTo = (d: number) => {
    setViewing(null);
    void run("soar/restoreTo", { decision: d });
  };

  const goBackLayout = () => {
    if (backLayout) setLayout(backLayout);
  };
  const askDisconnect = () => {
    // A kernel the debugger started stops with it, and the session's trace
    // and timeline go too.
    if (lost === null && connected.checkpoints && (decision ?? 0) > 0) {
      setConfirm({
        text: `Disconnect? The ${connected.kernel} the debugger started stops, and this session's trace and timeline are discarded.`,
        label: "Disconnect",
        run: () => void disconnect(),
      });
    } else {
      void disconnect();
    }
  };
  const foldTimeline = (folded: boolean) => {
    setTimelineFolded(folded);
    try {
      localStorage.setItem("soar-debugger.timelineFolded", folded ? "1" : "0");
    } catch {
      // Then it lasts for this session only.
    }
  };
  // Keys for the run controls, the trace search and the layouts.
  const onShortcut = (e: KeyboardEvent) => {
    const plain = !e.ctrlKey && !e.metaKey && !e.altKey;
    if (e.key === "F5" && plain) {
      e.preventDefault();
      if (e.shiftKey) {
        if (running) void run("pause");
      } else if (!busy) void run("continue");
    } else if (e.key === "F10" && plain && !e.shiftKey) {
      e.preventDefault();
      if (!busy) void run("next");
    } else if (e.key === "F11" && plain && !e.shiftKey) {
      e.preventDefault();
      if (!busy) void run("stepIn");
    } else if (e.key.toLowerCase() === "f" && (e.ctrlKey || e.metaKey) && !e.altKey) {
      e.preventDefault();
      setLayout("debug");
      window.setTimeout(() => document.querySelector<HTMLInputElement>('input[aria-label="Search trace"]')?.focus(), 0);
    } else if (e.altKey && !e.ctrlKey && !e.metaKey && /^[1-5]$/.test(e.key)) {
      e.preventDefault();
      setLayout(LAYOUTS[Number(e.key) - 1]!.key);
    } else if (e.altKey && e.key === "ArrowLeft" && backLayout) {
      e.preventDefault();
      goBackLayout();
    } else if (e.key === "Escape" && confirm) {
      setConfirm(null);
    }
  };

  const noticeBox = notice && (
    <div className="notice" role="note">
      <span>{notice}</span>
      {noticeHit && noticeHit.decision !== decision && (
        <button
          type="button"
          className="show-hit"
          title="The run stopped a little after the hit; this shows every view as it was at the hit's decision"
          onClick={() => {
            setLayout("debug");
            lookBack(noticeHit.decision);
          }}
        >
          Show decision {noticeHit.decision.toLocaleString()}
        </button>
      )}
      <button type="button" aria-label="Dismiss" onClick={() => (setNotice(null), setNoticeHit(null))}>
        ×
      </button>
    </div>
  );

  return (
    <div
      className={`window layout-${layout}${running ? " is-running" : ""}${timelineFolded ? " timeline-folded" : ""}`}
      style={
        {
          "--left-w": `${paneSizes.left}px`,
          "--right-w": `${paneSizes.right}px`,
          "--bottom-h": `${paneSizes.bottom}px`,
        } as React.CSSProperties
      }
    >
      <Shortcuts onKey={onShortcut} />
      <header className="toolbar">
        <div className="layout-switch" role="tablist" aria-label="Layout">
          {LAYOUTS.map((l, i) => (
            <button
              key={l.key}
              type="button"
              role="tab"
              aria-selected={layout === l.key}
              title={`Alt+${i + 1}`}
              onClick={() => setLayout(l.key)}
            >
              {l.label}
              {l.key === "datamap" && datamapIssues > 0 && (
                <span className="tab-count" title={`${datamapIssues} datamap issue${datamapIssues === 1 ? "" : "s"}`}>
                  {datamapIssues}
                </span>
              )}
            </button>
          ))}
        </div>
        {backLayout && layout === "rules" && (
          <button type="button" className="back-layout" title="Back to where the rule was opened (Alt+Left)" onClick={goBackLayout}>
            ‹ Back to {LAYOUTS.find((l) => l.key === backLayout)?.label}
          </button>
        )}
        <nav className="agent-tabs" aria-label="Agents">
          {threads.map((t) => (
            <button
              key={t.id}
              type="button"
              className={`agent-tab ${t.id === current ? "current" : ""}`}
              aria-pressed={t.id === current}
              onClick={() => setCurrent(t.id)}
            >
              {t.name}
            </button>
          ))}
          {newAgent === null ? (
            <button type="button" className="agent-add" title="Create an agent" onClick={() => setNewAgent("")}>
              +
            </button>
          ) : (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                if (newAgent.trim()) void createAgent(newAgent.trim());
              }}
            >
              <input
                autoFocus
                aria-label="New agent name"
                placeholder="agent name"
                value={newAgent}
                onChange={(e) => setNewAgent(e.target.value)}
                onBlur={() => !newAgent && setNewAgent(null)}
                onKeyDown={(e) => e.key === "Escape" && setNewAgent(null)}
              />
            </form>
          )}
        </nav>
        {connected.checkpoints && (
          <button
            type="button"
            disabled={busy}
            title="Save this agent as it is now to a file, to resume from it in a later run (start page: Resume from a checkpoint)"
            onClick={() => void saveCheckpoint()}
          >
            Checkpoint…
          </button>
        )}
        <span className="decision">
          Decision {((running ? (liveDecision ?? decision) : decision) ?? 0).toLocaleString()}
        </span>
        <span className="status" role="status" title={notice ?? undefined}>
          <span className={`light ${running ? "running" : "idle"}`} aria-hidden="true" />
          {lost !== null ? "Kernel disconnected" : running ? "Running" : "Stopped"} · {connected.kernel} · core{" "}
          {coreVersion}
        </span>
        <span className="messages">
          <button
            type="button"
            aria-expanded={showMessages}
            disabled={messages.length === 0}
            title="The notices of this session, newest first"
            onClick={() => setShowMessages((o) => !o)}
          >
            Messages{messages.length > 0 ? ` (${messages.length})` : ""}
          </button>
          {showMessages && (
            <div className="popup messages-list" role="log">
              {[...messages].reverse().map((m, i) => (
                <div key={i}>
                  <span className="muted">{m.at}</span> {m.text}
                </div>
              ))}
            </div>
          )}
        </span>
        <button type="button" onClick={askDisconnect}>
          {lost !== null ? "Back to start" : "Disconnect"}
        </button>
        {lost !== null && (
          <div className="banner lost" role="alert">
            <span>
              <strong>The kernel disconnected:</strong> {lost}. The trace, the timeline and the last working memory
              are kept here to read; nothing more can be run.
            </span>
            {lastConnect?.command === "launch" && (
              <button
                type="button"
                className="primary"
                onClick={() => void disconnect().then(() => connect(lastConnect))}
              >
                Start it again
              </button>
            )}
            <button type="button" onClick={() => void disconnect()}>
              Back to start
            </button>
          </div>
        )}
        {confirm && (
          <div className="banner confirm" role="alertdialog" aria-label="Confirm">
            <span>{confirm.text}</span>
            <button
              type="button"
              className="primary"
              autoFocus
              onClick={() => {
                setConfirm(null);
                confirm.run();
              }}
            >
              {confirm.label}
            </button>
            <button type="button" onClick={() => setConfirm(null)}>
              Cancel
            </button>
          </div>
        )}
      </header>

      {/* The commands: between the middle panes and the decision timeline. */}
      <div className="command-bar" role="toolbar" aria-label="Commands">
        <div className="run-controls" role="group" aria-label="Run controls">
          <button
            type="button"
            disabled={busy}
            className="init-soar"
            onClick={() => runCommand("init-soar")}
            title="init-soar: start the agent over at decision 0 (working memory is cleared, rules are kept)"
          >
            init-soar
          </button>
          <button type="button" disabled={busy} onClick={() => void run("stepIn")} title="Run one phase (F11)">
            Phase
          </button>
          <button type="button" disabled={busy} onClick={() => void run("next")} title="Run one decision (F10)">
            Decision
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => void run("continue")}
            title="Run until a breakpoint, a halt or Stop (F5)"
          >
            Run
          </button>
          <button type="button" disabled={!running} onClick={() => void run("pause")} title="Stop the run (Shift+F5)">
            Stop
          </button>
          <span className="run-n">
            <button
              type="button"
              disabled={busy}
              onClick={() => void run("soar/run", { unit: "decision", count: nRuns })}
              aria-label={`Run ${nRuns} decision${nRuns === 1 ? "" : "s"}`}
              title="Run this many decisions, then stop"
            >
              Run for
            </button>
            <input
              aria-label="Decisions to run"
              value={runCount}
              inputMode="numeric"
              onChange={(e) => setRunCount(e.target.value)}
            />
            <span className="run-unit">decisions</span>
          </span>
          <button
            type="button"
            className="fast-toggle"
            aria-pressed={fast}
            disabled={lost !== null}
            onClick={() => void toggleFast()}
            title={
              fast
                ? "Fast Execution is on: no trace, decision timeline, breakpoints or memory sampling, so runs go about as fast as Soar alone; the agent's own writes still show. Click to turn it off."
                : "Fast Execution: turn off the trace, the decision timeline, breakpoints and memory sampling, so runs go about as fast as Soar alone"
            }
          >
            Fast Execution
          </button>
        </div>
        <div className="command-bar-end">
          <select
            aria-label="Watch level"
            defaultValue=""
            onChange={(e) => {
              if (e.target.value) runCommand(`watch ${e.target.value}`);
              e.target.value = "";
            }}
          >
            <option value="">
              {watchNow === undefined ? "Watch…" : watchNow === null ? "Watch: custom" : `Watch ${watchNow}`}
            </option>
            <option value="0">0 none</option>
            <option value="1">1 decisions</option>
            <option value="2">2 phases</option>
            <option value="3">3 firings</option>
            <option value="4">4 WMEs</option>
            <option value="5">5 preferences</option>
          </select>
          <button
            type="button"
            title="Choose a Soar file and source it into this agent"
            onClick={() =>
              void pickPath("soar-file", "Choose a Soar file to source").then((path) => {
                if (path) runCommand(sourceCommand(path));
              })
            }
          >
            Source…
          </button>
          {current !== null && agent && <CommandButtons onRun={runCommand} />}
        </div>
      </div>

      <aside className="left" hidden={layout !== "debug"}>
        <GoalStack
          index={wm}
          selection={selection}
          onSelect={setSelection}
          onLocate={(index) => setLocate((l) => ({ index, n: (l?.n ?? 0) + 1 }))}
          onStopOnOperator={(name) => {
            if (breakpoints.list.some((b) => b.kind === "operator" && b.name === name)) {
              setNotice(`There is already a breakpoint on operator ${name}.`);
              return;
            }
            void breakpoints.send([...breakpoints.list, { kind: "operator", name, enabled: true }]);
            setNotice(`Added a breakpoint: stop when operator ${name} is selected.`);
          }}
        />
        <DesiredsPanel index={wm} selection={selection} onSelect={setSelection} />
      </aside>

      <main className="center" hidden={layout !== "debug"}>
        {viewing !== null && (
          <div className="lookback" role="status">
            <span>
              <strong>Looking back at decision {viewing.toLocaleString()}.</strong> All views show the agent as it was
              then; the agent itself is stopped at {(decision ?? 0).toLocaleString()}.
            </span>
            <button type="button" disabled={viewing <= 0} onClick={() => setViewing(viewing - 1)}>
              ◀ 1
            </button>
            <button type="button" onClick={() => setViewing(viewing + 1 >= (decision ?? 0) ? null : viewing + 1)}>
              1 ▶
            </button>
            <button type="button" className="primary" onClick={() => setViewing(null)}>
              Return to now
            </button>
            {canStepBack ? (
              <button
                type="button"
                disabled={busy}
                title="Restore the agent to the end of this decision; running on continues from here"
                onClick={() => restoreTo(viewing)}
              >
                Go back to here
              </button>
            ) : (
              <button
                type="button"
                disabled={busy}
                title="init-soar, then run to this decision: exact only if the environment is deterministic"
                onClick={() => rerunTo(viewing)}
              >
                Re-run to here (init-soar)
              </button>
            )}
          </div>
        )}
        {current !== null && agent ? (
          <>
            <TraceView
              key={current}
              client={client}
              threadId={current}
              version={versions[current] ?? 0}
              onCommand={runCommand}
              onRule={showRule}
              onNotice={setNotice}
              onSelectId={(id) => setSelection({ id })}
              selectedId={selection.id}
              locate={locate}
              extras={traceExtras}
              foldFlags={settings.fold}
              toEnd={toEnd}
              viewing={viewing}
              onDecision={running ? setLiveDecision : undefined}
              onWatch={setWatchNow}
            />
            <Prompt
              agent={agent.name}
              running={running}
              lost={lost !== null}
              queued={queued}
              onSubmit={runCommand}
              complete={complete}
            />
          </>
        ) : (
          <p className="muted panel">The kernel has no agents. Create one with +.</p>
        )}
        {layout === "debug" && noticeBox}
      </main>

      <aside className="right" hidden={layout !== "debug"}>
        {current !== null && (
          <Inspector
            client={client}
            threadId={current}
            index={wm}
            selection={selection}
            onSelect={setSelection}
            onRule={showRule}
            onMatchRule={showMatches}
            version={stateTick.n}
            matchRule={matchRule}
            printDepth={settings.printDepth}
            onOpenInRules={showRule}
          />
        )}
      </aside>

      {layout === "debug" &&
        (["left", "right", "bottom"] as const).map((edge) => (
          <Splitter key={edge} edge={edge} sizes={paneSizes} onResize={setPaneSizes} onReset={resetPaneSizes} />
        ))}

      <footer className="timeline" hidden={layout !== "debug"}>
        {current !== null && (
          <>
            <Timeline
              stepBack={
                canStepBack ? (
                  <>
                    <button
                      type="button"
                      disabled={busy || !decision}
                      onClick={() => void goBack()}
                      title="Back to the latest earlier breakpoint hit. With no earlier hit it offers to go back as far as the snapshots go, and asks first."
                    >
                      ◀◀ Back
                    </button>
                    <button
                      type="button"
                      disabled={busy || !decision}
                      onClick={() => void run("stepBack")}
                      title="Put the agent back one decision; running on continues from there"
                    >
                      ◀ Step back
                    </button>
                  </>
                ) : undefined
              }
              key={current}
              client={client}
              threadId={current}
              version={stateTick.n}
              now={decision}
              viewing={viewing}
              onView={lookBack}
              marksPerDecision={marksPerDecision}
              onMarksPerDecision={setMarksPerDecision}
              folded={timelineFolded}
              onFold={foldTimeline}
              phase={running ? undefined : phases[String(current)]}
              fast={fast}
            />
            <BreakpointsPanel
              store={breakpoints}
              delayedStop={connected !== null && /^Soar \d/.test(connected.kernel)}
              lastHit={lastHit}
              onShowDecision={(d) => lookBack(d === decision ? null : d)}
            />
          </>
        )}
      </footer>

      {layout === "rules" && (
        <main className="rules-area">
          {current !== null ? (
            <RulesView
              key={current}
              client={client}
              threadId={current}
              version={stateTick.n}
              decision={decision ?? 0}
              open={openRule}
              draft={ruleDraft}
              onDraft={setRuleDraft}
              onSelectId={(id) => {
                setSelection({ id });
                setLayout("debug");
              }}
              onLocate={(index) => {
                setLocate((l) => ({ index, n: (l?.n ?? 0) + 1 }));
                setLayout("debug");
              }}
              onNotice={setNotice}
              breakpoints={breakpoints}
            />
          ) : (
            <p className="muted panel">The kernel has no agents.</p>
          )}
          {noticeBox}
        </main>
      )}

      {layout === "datamap" && (
        <main className="rules-area">
          {current !== null ? (
            <DatamapView
              key={current}
              client={client}
              threadId={current}
              version={stateTick.n}
              onNotice={setNotice}
              onRule={showRule}
              onSelectId={(id) => {
                setSelection({ id });
                setLayout("debug");
              }}
              onShowDecision={(d) => {
                lookBack(d === decision ? null : d);
                setLayout("debug");
              }}
            />
          ) : (
            <p className="muted panel">The kernel has no agents.</p>
          )}
          {noticeBox}
        </main>
      )}

      {layout === "settings" && (
        <main className="rules-area">
          {current !== null ? (
            <SettingsView
              appearance={<AppearanceMenu inline value={appearance} onChange={setAppearance} />}
              client={client}
              threadId={current}
              version={versions[current] ?? 0}
              onCommand={runCommand}
              settings={settings}
              onSettings={changeSettings}
            />
          ) : (
            <p className="muted panel">The kernel has no agents.</p>
          )}
          {noticeBox}
        </main>
      )}

      {layout === "memories" && (
        <main className="rules-area">
          {current !== null ? (
            <MemoriesView
              key={current}
              client={client}
              threadId={current}
              version={stateTick.n}
              onNotice={setNotice}
              onRule={showRule}
            />
          ) : (
            <p className="muted panel">The kernel has no agents.</p>
          )}
          {noticeBox}
        </main>
      )}
    </div>
  );
}

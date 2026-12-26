(() => {
  "use strict";

  const SEED = 7;
  const HONEST_MIN = 10;
  const HONEST_MAX = 2000;
  // Non-linear ladder so the slider stays usable at ×1 while reaching ×1,000
  // (10,000 Sybil identities with 10 honest nodes).
  const MULT_STEPS = [
    0, 0.5, 1, 1.5, 2, 2.5, 3, 4, 5, 6, 7, 8, 9, 10, 12, 15, 20, 25, 30,
    40, 50, 60, 75, 100, 125, 150, 200, 250, 300, 400, 500, 600, 750, 1000,
  ];
  const DEFAULT_MULT_INDEX = 2;
  const SEED_DISADVANTAGE_PRESETS = {
    baseline: { memory: 1, history: 1, gap: 0, failure: 0, bias: 0 },
    "late-memory": { memory: 12, history: 1, gap: 0, failure: 0, bias: 0 },
    "late-inconsistent": { memory: 12, history: 1, gap: 20, failure: 40, bias: 0 },
    "honest-bias": { memory: 1, history: 1, gap: 0, failure: 0, bias: 80 },
  };
  const MAX_SYBILS = 10000;
  const ALPHA_DEFAULT = 15;
  const FLOW_TOLERANCE = 1e-9;
  const FLOW_MAX_ITERATIONS = 3000;
  const MIN_WEIGHT_EPS = 1e-12;
  const HONEST_PANE_SHARE = 0.68;
  const BUCKET_COUNT = 256;
  const DEFAULT_BUCKET_SIZE = 20;
  const OPEN_LATE_FLOOR = 0.002;
  const FULL_RING = 1n << 256n;
  const HALF_RING = 1n << 255n;
  const TAU = Math.PI * 2;
  const MAX_BG_EDGES = 12000;
  const SEED_FORCE_MAX_TOTAL = 500;
  const SEED_BG_EDGE_CAP_PER_SIDE = 2200;

  const HONEST_COLOR = "rgba(45, 95, 139, 0.88)";
  const HONEST_FADE = "rgba(45, 95, 139, 0.16)";
  const SYBIL_COLOR = "rgba(180, 35, 35, 0.8)";
  const SYBIL_FADE = "rgba(180, 35, 35, 0.14)";
  const HONEST_TRUST_COLOR = "rgba(47, 125, 79, 0.9)";
  const SYBIL_TRUST_COLOR = "rgba(180, 35, 35, 0.85)";
  const SEED_COLOR = "rgba(109, 75, 184, 0.92)";
  const NODE_SURFACE = "#fbfaf7";
  const INK = "#171713";

  const POLICY_ORDER = ["protocol-only", "protocol-extra", "disjoint", "none"];
  const POLICY_LABELS = {
    "protocol-only": "Protocol seeds only",
    "protocol-extra": "Protocol + extra seeds",
    disjoint: "Disjoint seeds only",
    none: "No seeds",
  };

  const PRESETS = {
    realistic: {
      po: 72,
      pe: 20,
      d: 8,
      n: 0,
      protocolSeeds: 3,
      extraSeeds: 2,
      alpha: 15,
      note: "Realistic mix: most nodes (≈72%) use only the protocol's hardcoded seeds; some (≈20%) add a couple of their own trusted peers; a few use disjoint seeds.",
    },
    protocol: {
      po: 100,
      pe: 0,
      d: 0,
      n: 0,
      protocolSeeds: 3,
      extraSeeds: 2,
      alpha: 15,
      note: "Protocol seeds only: every node starts from the same hardcoded seed set, so all honest nodes share one view.",
    },
    extras: {
      po: 55,
      pe: 35,
      d: 7,
      n: 3,
      protocolSeeds: 3,
      extraSeeds: 2,
      alpha: 15,
      note: "Protocol seeds + extras: a majority keep the protocol seeds, many add their own trusted peers, and views start to drift.",
    },
    fragmented: {
      po: 35,
      pe: 25,
      d: 25,
      n: 15,
      protocolSeeds: 3,
      extraSeeds: 2,
      alpha: 15,
      note: "Fragmented seeds: only a minority share the protocol seed list; many use disjoint seeds or no seeds at all.",
    },
    none: {
      po: 0,
      pe: 0,
      d: 0,
      n: 100,
      protocolSeeds: 3,
      extraSeeds: 2,
      alpha: 15,
      note: "No seeds: every node uses a uniform pre-trust over all peers, including Sybils (PageRank baseline).",
    },
  };

  const TOPOLOGY_PRESETS = {
    known: { hubPct: 50, reciprocityPct: 40, infiltrationPct: 2 },
    lazy: { hubPct: 100, reciprocityPct: 0, infiltrationPct: 2 },
    flat: { hubPct: 0, reciprocityPct: 40, infiltrationPct: 2 },
    insular: { hubPct: 20, reciprocityPct: 70, infiltrationPct: 1 },
    hostile: { hubPct: 60, reciprocityPct: 10, infiltrationPct: 10 },
  };

  const ui = {
    scoreMode: document.getElementById("score-mode"),
    topologyPresetInputs: Array.from(
      document.querySelectorAll('input[name="topology-preset"]'),
    ),
    topologyPresetField: document.getElementById("topology-preset-field"),
    hub: document.getElementById("hub"),
    hubOut: document.getElementById("hub-out"),
    hubField: document.getElementById("hub-field"),
    infiltration: document.getElementById("infiltration"),
    infiltrationOut: document.getElementById("infiltration-out"),
    infiltrationField: document.getElementById("infiltration-field"),
    reciprocity: document.getElementById("reciprocity"),
    reciprocityOut: document.getElementById("reciprocity-out"),
    reciprocityField: document.getElementById("reciprocity-field"),
    arrivalPreset: document.getElementById("arrival-preset"),
    arrivalField: document.getElementById("arrival-field"),
    sybilArrival: document.getElementById("sybil-arrival"),
    sybilArrivalOut: document.getElementById("sybil-arrival-out"),
    arrivalRange: document.getElementById("arrival-range"),
    combineMethod: document.getElementById("combine-method"),
    combineField: document.getElementById("combine-field"),
    trustWeight: document.getElementById("trust-weight"),
    trustWeightOut: document.getElementById("trust-weight-out"),
    trustWeightField: document.getElementById("trust-weight-field"),
    presetInputs: Array.from(
      document.querySelectorAll('input[name="policy-preset"]'),
    ),
    explorerMaturityInputs: Array.from(
      document.querySelectorAll('input[name="explorer-maturity-preset"]'),
    ),
    explorerMaturityNote: document.getElementById("explorer-maturity-note"),
    presetStrip: document.querySelector(".preset-strip"),
    presetNote: document.getElementById("policy-note"),
    protocolSeedList: document.getElementById("protocol-seed-list"),
    honest: document.getElementById("honest-count"),
    honestOut: document.getElementById("honest-count-out"),
    mult: document.getElementById("sybil-mult"),
    multOut: document.getElementById("sybil-mult-out"),
    alpha: document.getElementById("alpha"),
    alphaOut: document.getElementById("alpha-out"),
    protocolSeeds: document.getElementById("protocol-seeds"),
    protocolSeedsOut: document.getElementById("protocol-seeds-out"),
    extraSeeds: document.getElementById("extra-seeds"),
    extraSeedsOut: document.getElementById("extra-seeds-out"),
    po: document.getElementById("policy-protocol-only"),
    poOut: document.getElementById("policy-protocol-only-out"),
    pe: document.getElementById("policy-protocol-extra"),
    peOut: document.getElementById("policy-protocol-extra-out"),
    d: document.getElementById("policy-disjoint"),
    dOut: document.getElementById("policy-disjoint-out"),
    n: document.getElementById("policy-none"),
    nOut: document.getElementById("policy-none-out"),
    bucketK: document.getElementById("bucket-k"),
    bucketKOut: document.getElementById("bucket-k-out"),
    minSupport: document.getElementById("min-support"),
    minSupportOut: document.getElementById("min-support-out"),
    canvas: document.getElementById("trust-canvas"),
    honestPaneSub: document.getElementById("honest-pane-sub"),
    sybilPaneSub: document.getElementById("sybil-pane-sub"),
    qualityGrid: document.getElementById("quality-grid"),
    qualityNote: document.getElementById("quality-note"),
    selectionBody: document.getElementById("selection-body"),
    clearSelection: document.getElementById("clear-selection"),
    routingBody: document.getElementById("routing-body"),
    routingContext: document.getElementById("routing-context"),
    routingAttackView: document.getElementById("routing-attack-view"),
    viewTabs: Array.from(document.querySelectorAll(".view-tab")),
    explorerForm: document.getElementById("trust-controls"),
    seedForm: document.getElementById("seed-controls"),
    seedHonest: document.getElementById("seed-honest-count"),
    seedHonestOut: document.getElementById("seed-honest-count-out"),
    seedMult: document.getElementById("seed-sybil-mult"),
    seedMultOut: document.getElementById("seed-sybil-mult-out"),
    seedGlobalCount: document.getElementById("seed-global-count"),
    seedGlobalCountOut: document.getElementById("seed-global-count-out"),
    seedGlobalDrop: document.getElementById("seed-global-drop"),
    seedGlobalDropOut: document.getElementById("seed-global-drop-out"),
    seedFriends: document.getElementById("seed-friends"),
    seedFriendsOut: document.getElementById("seed-friends-out"),
    seedReciprocity: document.getElementById("seed-reciprocity"),
    seedReciprocityOut: document.getElementById("seed-reciprocity-out"),
    seedSybilSeeds: document.getElementById("seed-sybil-seeds"),
    seedSybilSeedsOut: document.getElementById("seed-sybil-seeds-out"),
    seedAlpha: document.getElementById("seed-alpha"),
    seedAlphaOut: document.getElementById("seed-alpha-out"),
    seedPings: document.getElementById("seed-pings"),
    seedPingsOut: document.getElementById("seed-pings-out"),
    seedMemory: document.getElementById("seed-memory"),
    seedMemoryOut: document.getElementById("seed-memory-out"),
    seedHistory: document.getElementById("seed-history"),
    seedHistoryOut: document.getElementById("seed-history-out"),
    seedSybilQuality: document.getElementById("seed-sybil-quality"),
    seedSybilQualityOut: document.getElementById("seed-sybil-quality-out"),
    seedSybilFailure: document.getElementById("seed-sybil-failure"),
    seedSybilFailureOut: document.getElementById("seed-sybil-failure-out"),
    seedHonestBias: document.getElementById("seed-honest-bias"),
    seedHonestBiasOut: document.getElementById("seed-honest-bias-out"),
    seedPresetBtns: Array.from(document.querySelectorAll(".seed-preset-btn")),
    seedMaturityInputs: Array.from(
      document.querySelectorAll('input[name="seed-maturity-preset"]'),
    ),
    seedMaturityNote: document.getElementById("seed-maturity-note"),
    seedGlobalList: document.getElementById("seed-global-list"),
    seedSummary: document.getElementById("seed-summary"),
    legendHonestEdge: document.getElementById("legend-honest-edge"),
    legendSybilEdge: document.getElementById("legend-sybil-edge"),
    legendObsHonest: document.getElementById("legend-obs-honest"),
    legendObsSybil: document.getElementById("legend-obs-sybil"),
    legendSeedEdge: document.getElementById("legend-seed-edge"),
    legendScoreKey: document.getElementById("legend-score-key"),
    edgeViewInputs: Array.from(
      document.querySelectorAll('input[name="edge-view"]'),
    ),
    edgeViewField: document.getElementById("edge-view-field"),
    stagePanel: document.querySelector(".stage-panel"),
    rankingPanel: document.getElementById("ranking-panel"),
    rankingBody: document.getElementById("ranking-body"),
    rankingStats: document.getElementById("ranking-stats"),
    rankingNote: document.getElementById("ranking-note"),
    qualityHeading: document.getElementById("quality-heading"),
    dominancePresets: document.getElementById("dominance-presets"),
    dominanceBtns: Array.from(document.querySelectorAll(".dominance-btn")),
    brandSubtitle: document.getElementById("brand-subtitle"),
    tidyLayout: document.getElementById("tidy-layout"),
  };

  const ctx = ui.canvas.getContext("2d");
  const edgeLayer = document.createElement("canvas");
  const edgeCtx = edgeLayer.getContext("2d");
  let edgeLayerKey = "";

  let idCache = { key: "", ids: [] };
  const state = {
    view: "explorer",
    settings: null,
    graph: null,
    allIds: [],
    protocolSeeds: [],
    nodeSeeds: [],
    nodePolicies: [],
    policyCounts: [0, 0, 0, 0],
    honestPositions: [],
    sybilPositions: [],
    selected: null,
    hoverGlobal: null,
    graphVersion: 0,
    rawSolveCache: new Map(),
    resultCache: new Map(),
    aggregateCache: { key: "", value: null },
    seedAggregateCache: { key: "", value: null },
    averageWeightsCache: { key: "", weights: null },
    solveGraph: null,
    seedSim: {
      heat: 0,
      frame: 0,
      radii: {
        honest: new Float32Array(0),
        sybil: new Float32Array(0),
        maxWeight: 1,
      },
      buffer: null,
      reducedMotion:
        typeof window !== "undefined" &&
        typeof window.matchMedia === "function" &&
        window.matchMedia("(prefers-reduced-motion: reduce)").matches,
    },
    seedRenderCache: null,
    seedPreTrustCache: null,
    explorerIncidentCache: null,
    seedEdgeView: "observed",
    maturityActive: { explorer: false, seeds: false },
  };

  let seedDrag = null;
  let suppressCanvasClickUntil = 0;

  // ---------- deterministic randomness ----------

  function hashString(text) {
    let h = 2166136261 >>> 0;
    for (let i = 0; i < text.length; i++) {
      h ^= text.charCodeAt(i);
      h = Math.imul(h, 16777619);
    }
    h ^= h >>> 16;
    h = Math.imul(h, 0x85ebca6b);
    h ^= h >>> 13;
    h = Math.imul(h, 0xc2b2ae35);
    h ^= h >>> 16;
    return h >>> 0;
  }

  function makeRng(parts) {
    let a = hashString(parts.join("|"));
    return function next() {
      a = (a + 0x6d2b79f5) >>> 0;
      let t = a;
      t = Math.imul(t ^ (t >>> 15), t | 1);
      t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }

  function normal(rng, mean, sd) {
    let u = 0;
    let v = 0;
    while (u === 0) u = rng();
    v = rng();
    return mean + sd * Math.sqrt(-2 * Math.log(u)) * Math.cos(TAU * v);
  }

  function clamp(value, lo, hi) {
    return Math.min(hi, Math.max(lo, value));
  }

  function clampInt(value, lo, hi, fallback) {
    const parsed = Number.parseInt(value, 10);
    if (!Number.isFinite(parsed)) return fallback;
    return clamp(parsed, lo, hi);
  }

  function formatCount(value) {
    return new Intl.NumberFormat("en-US").format(value);
  }

  function formatMultiplier(value) {
    return Number.isInteger(value)
      ? String(value)
      : String(Number(value.toFixed(2)));
  }

  function multiplierAtIndex(index) {
    return MULT_STEPS[clampInt(index, 0, MULT_STEPS.length - 1, DEFAULT_MULT_INDEX)];
  }

  function indexForMultiplier(value) {
    let best = DEFAULT_MULT_INDEX;
    let bestDiff = Infinity;
    for (let i = 0; i < MULT_STEPS.length; i++) {
      const diff = Math.abs(MULT_STEPS[i] - value);
      if (diff < bestDiff) {
        best = i;
        bestDiff = diff;
      }
    }
    return best;
  }

  function formatWeightPercent(weight) {
    const pct = Math.round(weight * 1000) / 10;
    if (weight > 0 && pct < 0.05) return "<0.1%";
    return Number.isInteger(pct) ? `${pct}%` : `${pct.toFixed(1)}%`;
  }

  function formatMassPercent(value) {
    const pct = value * 100;
    if (pct === 0) return "0%";
    if (pct < 0.01) return "<0.01%";
    if (pct < 0.1) return `${pct.toFixed(2)}%`;
    if (pct < 1) return `${pct.toFixed(1)}%`;
    return `${Math.round(pct * 10) / 10}%`;
  }

  function maturityProfile(honest) {
    const raw = Number(honest);
    const H = clamp(
      Math.round(Number.isFinite(raw) ? raw : 120),
      HONEST_MIN,
      HONEST_MAX,
    );
    const t = clamp(
      Math.log(H / HONEST_MIN) / Math.log(HONEST_MAX / HONEST_MIN),
      0,
      1,
    );
    const pct = (value) => clamp(Math.round(value), 0, 100);
    const n = pct(5 * t);
    const d = pct(5 + 20 * t);
    const pe = pct(10 + 30 * t);
    const po = clamp(100 - n - d - pe, 0, 100);
    const reciprocityPct = pct(50 + 35 * t);
    const seed = {
      globalSeedCount: 3,
      globalDropPct: pct(5 + 25 * t),
      friendMean: clamp(Math.round(1 + 6 * t), 0, 20),
      reciprocityPct,
    };
    const explorer = {
      protocolSeedCount: 3,
      extraSeedCount: clamp(Math.round(1 + 4 * t), 1, 10),
      po,
      pe,
      d,
      n,
      hubPct: pct(80 - 55 * t),
      reciprocityPct,
    };
    return { H, t, seed, explorer };
  }

  function maturityMatches(view, settings) {
    const p = maturityProfile(settings.honest);
    if (view === "explorer") {
      return (
        settings.protocolSeedCount === p.explorer.protocolSeedCount &&
        settings.extraSeedCount === p.explorer.extraSeedCount &&
        settings.po === p.explorer.po &&
        settings.pe === p.explorer.pe &&
        settings.d === p.explorer.d &&
        settings.n === p.explorer.n &&
        settings.hubPct === p.explorer.hubPct &&
        settings.reciprocityPct === p.explorer.reciprocityPct
      );
    }
    return (
      settings.globalSeedCount === p.seed.globalSeedCount &&
      settings.globalDropPct === p.seed.globalDropPct &&
      settings.friendMean === p.seed.friendMean &&
      settings.reciprocityPct === p.seed.reciprocityPct
    );
  }

  function maturityNoteText(view, settings, active) {
    if (!active) {
      return "Maps honest node count (DHT maturity proxy) to seed pre-trust and node connections. Select Maturity curve to apply; editing a maturity-controlled slider switches back to Custom.";
    }
    const p = maturityProfile(settings.honest);
    const base = `Maturity H=${formatCount(p.H)} (t=${p.t.toFixed(2)})`;
    if (view === "explorer") {
      return `${base}: ${p.explorer.protocolSeedCount} protocol seeds · ${p.explorer.extraSeedCount} own seeds · policy ${p.explorer.po}% protocol-only / ${p.explorer.pe}% protocol+extra / ${p.explorer.d}% disjoint / ${p.explorer.n}% none · ${p.explorer.hubPct}% hub-and-spoke · ${p.explorer.reciprocityPct}% two-way.`;
    }
    const retained =
      p.seed.globalSeedCount * (1 - p.seed.globalDropPct / 100);
    return `${base}: ${p.seed.globalSeedCount} global seeds · ${p.seed.globalDropPct}% drop each (≈${retained.toFixed(2)} retained) · ${p.seed.friendMean} local friends/node · ${p.seed.reciprocityPct}% friend reciprocity.`;
  }

  function syncMaturityChrome(view, settings) {
    const active =
      !!state.maturityActive[view] && maturityMatches(view, settings);
    if (state.maturityActive[view] && !active) {
      state.maturityActive[view] = false;
    }
    const inputs =
      view === "explorer" ? ui.explorerMaturityInputs : ui.seedMaturityInputs;
    for (const input of inputs) {
      input.checked = input.value === (active ? "maturity" : "custom");
    }
    const note =
      view === "explorer" ? ui.explorerMaturityNote : ui.seedMaturityNote;
    if (note) note.textContent = maturityNoteText(view, settings, active);
  }

  function applyMaturityProfile(view, honestRaw) {
    const p = maturityProfile(honestRaw);
    if (view === "explorer") {
      ui.protocolSeeds.value = String(p.explorer.protocolSeedCount);
      ui.extraSeeds.value = String(p.explorer.extraSeedCount);
      ui.po.value = String(p.explorer.po);
      ui.pe.value = String(p.explorer.pe);
      ui.d.value = String(p.explorer.d);
      ui.n.value = String(p.explorer.n);
      ui.hub.value = String(p.explorer.hubPct);
      ui.reciprocity.value = String(p.explorer.reciprocityPct);
    } else {
      ui.seedGlobalCount.value = String(p.seed.globalSeedCount);
      ui.seedGlobalDrop.value = String(p.seed.globalDropPct);
      ui.seedFriends.value = String(p.seed.friendMean);
      ui.seedReciprocity.value = String(p.seed.reciprocityPct);
    }
  }

  function markMaturityCustom(view) {
    state.maturityActive[view] = false;
  }

  function padHonest(index) {
    return String(index + 1).padStart(2, "0");
  }

  function padSybil(index) {
    const count = state.settings ? state.settings.sybilCount : 0;
    const width = Math.max(3, String(Math.max(1, count)).length);
    return String(index + 1).padStart(width, "0");
  }

  function nodeLabel(global) {
    const H = state.settings.honest;
    return global < H
      ? `H${padHonest(global)}`
      : `S${padSybil(global - H)}`;
  }

  function nodeSideIndex(global) {
    const H = state.settings.honest;
    return global < H
      ? { side: "honest", index: global }
      : { side: "sybil", index: global - H };
  }

  function globalIndex(side, index) {
    return side === "honest" ? index : state.settings.honest + index;
  }

  // ---------- settings and policy mix ----------

  function normalizePolicy(weights) {
    const total = weights.reduce((a, b) => a + b, 0);
    if (total <= 0) return [1, 0, 0, 0];
    return weights.map((w) => w / total);
  }

  function allocateCounts(total, weights) {
    const fractions = normalizePolicy(weights);
    const raw = fractions.map((f) => f * total);
    const counts = raw.map((v) => Math.floor(v));
    let remaining = total - counts.reduce((a, b) => a + b, 0);
    const order = raw
      .map((v, i) => ({ i, frac: v - Math.floor(v) }))
      .sort((a, b) => b.frac - a.frac || a.i - b.i);
    for (let k = 0; k < order.length && remaining > 0; k++) {
      counts[order[k].i]++;
      remaining--;
    }
    return { counts, fractions };
  }

  function readSettings() {
    const honest = clampInt(ui.honest.value, HONEST_MIN, HONEST_MAX, 120);
    const mult = multiplierAtIndex(ui.mult.value);
    const sybilCount = Math.min(MAX_SYBILS, Math.round(honest * mult));
    const alphaPct = clampInt(ui.alpha.value, 1, 100, ALPHA_DEFAULT);
    const protocolSeedCount = clampInt(
      ui.protocolSeeds.value,
      0,
      Math.min(10, honest),
      3,
    );
    const extraSeedCount = clampInt(ui.extraSeeds.value, 1, 10, 2);
    const po = clampInt(ui.po.value, 0, 100, 72);
    const pe = clampInt(ui.pe.value, 0, 100, 20);
    const d = clampInt(ui.d.value, 0, 100, 8);
    const n = clampInt(ui.n.value, 0, 100, 0);
    const bucketSize = clampInt(ui.bucketK.value, 1, 64, DEFAULT_BUCKET_SIZE);
    const minSupportPct = clampInt(ui.minSupport.value, 0, 50, 1);
    const modeVal = ui.scoreMode.value;
    const mode =
      modeVal === "open" || modeVal === "combined" ? modeVal : "trust";
    const hubPct = clampInt(ui.hub.value, 0, 100, 50);
    const infiltrationPct = clampInt(ui.infiltration.value, 0, 100, 2);
    const reciprocityPct = clampInt(ui.reciprocity.value, 0, 100, 40);
    const sybilArrivalPct = clampInt(ui.sybilArrival.value, 0, 100, 100);
    const combineVal = ui.combineMethod.value;
    const combineMethod =
      combineVal === "max" ||
      combineVal === "min" ||
      combineVal === "product"
        ? combineVal
        : "weighted";
    const trustWeightPct = clampInt(ui.trustWeight.value, 0, 100, 50);
    return {
      honest,
      mult,
      sybilCount,
      alphaPct,
      protocolSeedCount,
      extraSeedCount,
      po,
      pe,
      d,
      n,
      bucketSize,
      minSupportPct,
      mode,
      hubPct,
      infiltrationPct,
      reciprocityPct,
      sybilArrivalPct,
      combineMethod,
      trustWeightPct,
    };
  }

  function readSeedSettings() {
    const honest = clampInt(ui.seedHonest.value, HONEST_MIN, HONEST_MAX, 120);
    const multIndex = clampInt(
      ui.seedMult.value,
      0,
      MULT_STEPS.length - 1,
      DEFAULT_MULT_INDEX,
    );
    const mult = MULT_STEPS[multIndex];
    const sybilCount = Math.min(MAX_SYBILS, Math.round(honest * mult));
    const globalSeedCount = clampInt(
      ui.seedGlobalCount.value,
      0,
      Math.min(10, honest),
      3,
    );
    const globalDropPct = clampInt(ui.seedGlobalDrop.value, 0, 100, 50);
    const friendMean = clampInt(ui.seedFriends.value, 0, 20, 2);
    const reciprocityPct = clampInt(ui.seedReciprocity.value, 0, 100, 0);
    const requestedSybilSeedNodes = clampInt(
      ui.seedSybilSeeds.value,
      0,
      100,
      1,
    );
    const sybilSeedNodes =
      sybilCount > 0 ? Math.min(requestedSybilSeedNodes, honest) : 0;
    const alphaPct = clampInt(ui.seedAlpha.value, 1, 100, ALPHA_DEFAULT);
    const pingMean = clampInt(ui.seedPings.value, 1, 64, 8);
    const memoryRounds = clampInt(ui.seedMemory.value, 1, 24, 1);
    const sybilHistory = clampInt(ui.seedHistory.value, 1, 24, 1);
    const sybilQualityGapPct = clampInt(ui.seedSybilQuality.value, 0, 50, 0);
    const sybilFailurePct = clampInt(ui.seedSybilFailure.value, 0, 100, 0);
    const honestObsBiasPct = clampInt(ui.seedHonestBias.value, 0, 100, 0);
    const bucketSize = clampInt(ui.bucketK.value, 1, 64, DEFAULT_BUCKET_SIZE);
    const minSupportPct = clampInt(ui.minSupport.value, 0, 50, 1);
    return {
      view: "seeds",
      mode: "seeds",
      honest,
      mult,
      sybilCount,
      globalSeedCount,
      globalDropPct,
      friendMean,
      reciprocityPct,
      sybilSeedNodes,
      requestedSybilSeedNodes,
      alphaPct,
      pingMean,
      memoryRounds,
      sybilHistory,
      sybilQualityGapPct,
      sybilFailurePct,
      honestObsBiasPct,
      bucketSize,
      minSupportPct,
    };
  }

  // ---------- seed + observation lab generation ----------

  function sampleDistinct(rng, size, exclude, count) {
    if (size <= 0 || count <= 0) return [];
    const allowedCount = size - (exclude >= 0 && exclude < size ? 1 : 0);
    const want = Math.min(count, allowedCount);
    if (want <= 0) return [];
    const out = [];
    if (want * 2 > size) {
      const pool = [];
      for (let i = 0; i < size; i++) if (i !== exclude) pool.push(i);
      for (let t = 0; t < want; t++) {
        const j = t + Math.floor(rng() * (pool.length - t));
        const tmp = pool[t];
        pool[t] = pool[j];
        pool[j] = tmp;
        out.push(pool[t]);
      }
    } else {
      const picked = new Set();
      while (picked.size < want) {
        const v = Math.floor(rng() * size);
        if (v === exclude || picked.has(v)) continue;
        picked.add(v);
        out.push(v);
      }
    }
    return out;
  }

  function samplePoisson(rng, mean) {
    if (!(mean > 0)) return 0;
    if (mean < 30) {
      const threshold = Math.exp(-mean);
      let k = 0;
      let product = 1;
      do {
        k++;
        product *= rng();
      } while (product > threshold);
      return Math.max(0, k - 1);
    }
    return Math.max(
      0,
      Math.round(normal(rng, mean, Math.sqrt(mean))),
    );
  }

  function samplePingDegree(rng, mean, limit) {
    if (limit <= 0) return 0;
    const spread = Math.max(1, Math.sqrt(mean));
    return clamp(Math.round(normal(rng, mean, spread)), 1, limit);
  }

  function chooseGlobalSeeds(H, count) {
    if (count <= 0 || H <= 0) return [];
    const rng = makeRng(["seed-global-ids", SEED, H]);
    return sampleDistinct(rng, H, -1, Math.min(count, H)).sort(
      (a, b) => a - b,
    );
  }

  function generateSeedGraph(settings) {
    const H = settings.honest;
    const S = settings.sybilCount;
    const N = H + S;
    const K = settings.bucketSize;
    const globalSeeds = chooseGlobalSeeds(H, settings.globalSeedCount);
    const globalSet = new Set(globalSeeds);

    // Local friend seeds: each honest node draws a random count (Poisson
    // around friendMean) of distinct random honest peers.
    const friends = Array.from({ length: H }, () => new Set());
    const friendRng = makeRng([
      "seed-friends",
      SEED,
      H,
      settings.friendMean,
    ]);
    for (let i = 0; i < H; i++) {
      const count = Math.min(
        H - 1,
        samplePoisson(friendRng, settings.friendMean),
      );
      if (count <= 0) continue;
      for (const v of sampleDistinct(friendRng, H, i, count)) {
        friends[i].add(v);
      }
    }
    if (settings.reciprocityPct > 0 && H > 1) {
      const recRng = makeRng([
        "seed-friend-reciprocity",
        SEED,
        H,
        settings.friendMean,
        settings.reciprocityPct,
      ]);
      const existing = [];
      for (let u = 0; u < H; u++) {
        for (const v of friends[u]) existing.push([u, v]);
      }
      existing.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
      const chance = settings.reciprocityPct / 100;
      for (const [u, v] of existing) {
        if (recRng() < chance) friends[v].add(u);
      }
    }

    // Sybil infiltration into honest seed sets: X distinct honest nodes each
    // add one random Sybil identity to their pre-trust seed set.
    const sybilSeedTargets = new Map();
    if (settings.sybilSeedNodes > 0 && S > 0) {
      const chosenRng = makeRng([
        "seed-sybil-chosen-honest",
        SEED,
        H,
        settings.sybilSeedNodes,
      ]);
      const targetRng = makeRng([
        "seed-sybil-targets",
        SEED,
        H,
        S,
        settings.sybilSeedNodes,
      ]);
      const chosen = sampleDistinct(
        chosenRng,
        H,
        -1,
        settings.sybilSeedNodes,
      );
      for (const u of chosen) {
        sybilSeedTargets.set(u, H + Math.floor(targetRng() * S));
      }
    }

    // Build each honest node's pre-trust seed set: retained global seeds,
    // local friends, and optional Sybil seed.
    const nodeSeeds = new Array(N);
    const retentionRng = makeRng([
      "seed-global-retention",
      SEED,
      H,
      settings.globalSeedCount,
      settings.globalDropPct,
    ]);
    const dropChance = settings.globalDropPct / 100;
    let noSeedHonest = 0;
    let seedSizeSum = 0;
    let globalRetainedSum = 0;
    let friendEdgeCount = 0;
    let sybilSeedNodesUsed = 0;
    for (let i = 0; i < H; i++) {
      const set = new Set();
      for (const g of globalSeeds) {
        const keep = retentionRng() >= dropChance;
        if (keep && g !== i) set.add(g);
      }
      for (const v of friends[i]) set.add(v);
      if (sybilSeedTargets.has(i)) set.add(sybilSeedTargets.get(i));
      const seeds = Array.from(set).sort((a, b) => a - b);
      nodeSeeds[i] = seeds;
      seedSizeSum += seeds.length;
      if (seeds.length === 0) noSeedHonest++;
      let globals = 0;
      for (const s of seeds) {
        if (globalSet.has(s)) globals++;
        if (s >= H) sybilSeedNodesUsed++;
      }
      globalRetainedSum += globals;
      friendEdgeCount += friends[i].size;
    }
    // Sybil nodes seed no one: their own pre-trust is uniform over all
    // identities (PageRank baseline) if inspected. Their collusion lives only
    // in observed local trust, not in seed rings.
    const sybilEmptySeeds = [];
    for (let j = 0; j < S; j++) nodeSeeds[H + j] = sybilEmptySeeds;

    // Service quality: honest and Sybil identities share the same distribution
    // unless an explicit Sybil quality gap is set.
    const qualityGap = settings.sybilQualityGapPct / 100;
    const failureChance = settings.sybilFailurePct / 100;
    const serviceRng = makeRng(["seed-service-quality", SEED, H, S]);
    const obsQuality = new Float64Array(N);
    for (let i = 0; i < N; i++) {
      const mean = i < H ? 0.82 : 0.82 - qualityGap;
      obsQuality[i] = clamp(normal(serviceRng, mean, 0.06), 0.2, 1);
    }

    const outList = Array.from({ length: N }, () => []);
    const outSum = new Float64Array(N);
    const seen = Array.from({ length: N }, () => new Set());
    let edgeCount = 0;
    let maxWeight = 0;
    const addFinal = (u, v, weight) => {
      if (u === v || seen[u].has(v) || !(weight > 0)) return false;
      const w = clamp(Math.round(weight * 1000) / 1000, 0.001, 3);
      seen[u].add(v);
      outList[u].push({ to: v, weight: w });
      outSum[u] += w;
      edgeCount++;
      if (w > maxWeight) maxWeight = w;
      return true;
    };

    const maxPings = Math.max(0, N - 1);
    let honestObsEdgeCount = 0;
    let sybilObsEdgeCount = 0;
    let sybilMaxEdgeCount = 0;
    const failureRng = makeRng([
      "seed-sybil-failures",
      SEED,
      H,
      S,
      settings.pingMean,
      settings.memoryRounds,
      settings.sybilHistory,
    ]);
    const M = settings.memoryRounds;
    const A = settings.sybilHistory;
    const bias = settings.honestObsBiasPct / 100;
    const memoryModelActive =
      M > 1 || A < M || settings.honestObsBiasPct > 0;
    const addObservationWeight = (agg, target, weight) => {
      agg.set(target, (agg.get(target) || 0) + weight);
    };
    const flushObserved = (u, agg, isSybilObserver) => {
      for (const [v, weight] of agg) {
        if (!addFinal(u, v, weight)) continue;
        if (isSybilObserver) {
          sybilObsEdgeCount++;
          if (v >= H) sybilMaxEdgeCount++;
        } else {
          honestObsEdgeCount++;
        }
      }
    };

    // Routing-table / ping observations drive local trust, independent of
    // seeds. The neutral path is a one-round snapshot; the memory path samples
    // remembered observation slots across honest memory and Sybil history.
    if (!memoryModelActive) {
      const obsHonestRng = makeRng([
        "seed-observations-honest",
        SEED,
        H,
        S,
        settings.pingMean,
      ]);
      const obsSybilRng = makeRng([
        "seed-observations-sybil",
        SEED,
        H,
        S,
        settings.pingMean,
      ]);
      for (let i = 0; i < H; i++) {
        const degree = samplePingDegree(
          obsHonestRng,
          settings.pingMean,
          maxPings,
        );
        if (degree <= 0) continue;
        const targets = sampleDistinct(obsHonestRng, N, i, degree);
        for (const v of targets) {
          let w = clamp(
            obsQuality[v] + normal(obsHonestRng, 0, 0.04),
            0.005,
            1,
          );
          if (
            failureChance > 0 &&
            v >= H &&
            failureRng() < failureChance
          ) {
            w = 0.005;
          }
          if (addFinal(i, v, w)) honestObsEdgeCount++;
        }
      }
      for (let s = 0; s < S; s++) {
        const i = H + s;
        const degree = samplePingDegree(
          obsSybilRng,
          settings.pingMean,
          maxPings,
        );
        if (degree <= 0) continue;
        const targets = sampleDistinct(obsSybilRng, N, i, degree);
        for (const v of targets) {
          let w;
          if (v >= H) {
            // Sybils rate observed Sybil peers at the maximum local trust 1.00.
            w = 1;
          } else {
            w = clamp(
              obsQuality[v] + normal(obsSybilRng, 0, 0.04),
              0.005,
              1,
            );
          }
          if (addFinal(i, v, w)) {
            sybilObsEdgeCount++;
            if (v >= H) sybilMaxEdgeCount++;
          }
        }
      }
    } else {
      const obsHonestRng = makeRng([
        "seed-observations-honest-memory",
        SEED,
        H,
        S,
        settings.pingMean,
        M,
        A,
        settings.honestObsBiasPct,
      ]);
      const obsSybilRng = makeRng([
        "seed-observations-sybil-memory",
        SEED,
        H,
        S,
        settings.pingMean,
        M,
        A,
      ]);
      const drawAllPeer = (rng, self) => {
        let v = Math.floor(rng() * (N - 1));
        if (v >= self) v++;
        return v;
      };
      const drawHonestPeer = (rng, self) => {
        let v = Math.floor(rng() * (H - 1));
        if (v >= self) v++;
        return v;
      };
      for (let i = 0; i < H; i++) {
        const degree = samplePingDegree(
          obsHonestRng,
          settings.pingMean,
          maxPings,
        );
        if (degree <= 0) continue;
        const agg = new Map();
        for (let t = 0; t < degree; t++) {
          // Remembered observation age: uniform across honest memory [0, M].
          // Sybils are present only in the most recent A rounds.
          const age = obsHonestRng() * M;
          const sybilPresent = age <= A;
          const drawHonest =
            !sybilPresent || (bias > 0 && obsHonestRng() < bias);
          const target = drawHonest
            ? drawHonestPeer(obsHonestRng, i)
            : drawAllPeer(obsHonestRng, i);
          let w = clamp(
            obsQuality[target] + normal(obsHonestRng, 0, 0.04),
            0.005,
            1,
          );
          if (
            failureChance > 0 &&
            target >= H &&
            failureRng() < failureChance
          ) {
            w = 0.005;
          }
          addObservationWeight(agg, target, w);
        }
        flushObserved(i, agg, false);
      }
      for (let s = 0; s < S; s++) {
        const i = H + s;
        const degree = samplePingDegree(
          obsSybilRng,
          settings.pingMean,
          maxPings,
        );
        if (degree <= 0) continue;
        const agg = new Map();
        for (let t = 0; t < degree; t++) {
          const target = drawAllPeer(obsSybilRng, i);
          let w;
          if (target >= H) {
            // Sybils rate observed Sybil peers at the maximum local trust 1.00.
            w = 1;
          } else {
            w = clamp(
              obsQuality[target] + normal(obsSybilRng, 0, 0.04),
              0.005,
              1,
            );
          }
          addObservationWeight(agg, target, w);
        }
        flushObserved(i, agg, true);
      }
    }

    for (let i = 0; i < N; i++) {
      outList[i].sort((a, b) => b.weight - a.weight || a.to - b.to);
    }

    const seedStats = {
      globalSeeds,
      globalSeedCount: globalSeeds.length,
      globalDropPct: settings.globalDropPct,
      friendMean: settings.friendMean,
      reciprocityPct: settings.reciprocityPct,
      friendEdgeCount,
      avgFriends: H > 0 ? friendEdgeCount / H : 0,
      avgGlobalRetained: H > 0 ? globalRetainedSum / H : 0,
      avgSeedSize: H > 0 ? seedSizeSum / H : 0,
      noSeedHonest,
      sybilSeedNodes: sybilSeedNodesUsed,
      requestedSybilSeedNodes: settings.sybilSeedNodes,
      pingMean: settings.pingMean,
      memoryRounds: M,
      sybilHistory: A,
      sybilQualityGapPct: settings.sybilQualityGapPct,
      sybilFailurePct: settings.sybilFailurePct,
      honestObsBiasPct: settings.honestObsBiasPct,
      honestMemorySybilExposure: Math.min(1, A / Math.max(1, M)),
      memoryModelActive,
      honestObsEdgeCount,
      sybilObsEdgeCount,
      sybilMaxEdgeCount,
      avgHonestObs: H > 0 ? honestObsEdgeCount / H : 0,
      avgSybilObs: S > 0 ? sybilObsEdgeCount / S : 0,
    };

    return {
      H,
      S,
      N,
      K,
      mode: "seeds",
      complete: false,
      meanDegree: seedStats.avgHonestObs,
      outList,
      outSum,
      edgeCount,
      maxWeight,
      obsQuality,
      obsMaturity: null,
      nodeSeeds,
      friendSets: friends,
      sybilSeedTargets,
      globalSeeds,
      seedStats,
    };
  }

  function matchingPreset(settings) {
    if (state.maturityActive.explorer) return "custom";
    for (const key of Object.keys(PRESETS)) {
      const p = PRESETS[key];
      if (
        settings.po === p.po &&
        settings.pe === p.pe &&
        settings.d === p.d &&
        settings.n === p.n &&
        settings.protocolSeedCount === p.protocolSeeds &&
        settings.extraSeedCount === p.extraSeeds &&
        settings.alphaPct === p.alpha
      ) {
        return key;
      }
    }
    return "custom";
  }

  // ---------- graph and IDs ----------

  function pickDistinctTargets(rng, N, source, degree) {
    if (degree >= N - 1) {
      const out = [];
      for (let j = 0; j < N; j++) if (j !== source) out.push(j);
      return out;
    }
    const picked = new Set();
    while (picked.size < degree) {
      const j = Math.floor(rng() * (N - 1));
      picked.add(j >= source ? j + 1 : j);
    }
    return Array.from(picked).sort((a, b) => a - b);
  }

  function sampleDegree(rng, mean, limit) {
    const sampled = Math.round(
      normal(rng, mean, Math.max(0.6, mean * 0.22)),
    );
    return clamp(sampled, 1, Math.max(1, limit));
  }

  function pickTargets(rng, start, size, exclude, count, taken) {
    const out = [];
    if (size <= 0 || count <= 0) return out;
    const want = Math.min(count, size);
    if (want >= size) {
      for (let i = 0; i < size; i++) {
        const v = start + i;
        if (v !== exclude && !taken.has(v)) out.push(v);
      }
      return out;
    }
    let attempts = 0;
    const picked = new Set();
    while (picked.size < want && attempts < want * 40) {
      attempts++;
      const v = start + Math.floor(rng() * size);
      if (v === exclude || taken.has(v) || picked.has(v)) continue;
      picked.add(v);
      out.push(v);
    }
    return out;
  }

  function pickTrustHubs(H, protocolSeeds) {
    if (H <= 0) return [];
    const seedSet = new Set(
      (protocolSeeds || []).filter((seed) => seed >= 0 && seed < H),
    );
    const baseCount = Math.min(H, Math.max(1, Math.round(H * 0.1)));
    const count = Math.min(H, Math.max(baseCount, seedSet.size));
    const rng = makeRng(["trust-hubs", SEED, H]);
    const ids = Array.from({ length: H }, (_, i) => i);
    for (let i = 0; i < H; i++) {
      const j = i + Math.floor(rng() * (H - i));
      const tmp = ids[i];
      ids[i] = ids[j];
      ids[j] = tmp;
    }
    const hubs = Array.from(seedSet);
    for (const id of ids) {
      if (hubs.length >= count) break;
      if (!seedSet.has(id)) hubs.push(id);
    }
    return hubs.sort((a, b) => a - b);
  }

  function buildHonestAdjacency(H, degree, mutualRatio, hubMix, hubs, rng) {
    const adj = Array.from({ length: H }, () => new Uint8Array(H));
    if (H <= 1 || degree <= 0) return adj;
    const hubFlag = new Uint8Array(H);
    for (const h of hubs) hubFlag[h] = 1;
    const hubIds = hubs.slice();
    const nonHubIds = [];
    for (let i = 0; i < H; i++) {
      if (!hubFlag[i]) nonHubIds.push(i);
    }
    const pickFrom = (list) => list[Math.floor(rng() * list.length)];
    const totalDirected = H * degree;
    const requestedPairs = Math.round((totalDirected * mutualRatio) / 2);
    const mutualPairs = Math.max(
      0,
      Math.min(Math.floor(totalDirected / 2), requestedPairs),
    );
    const singlesTotal = totalDirected - mutualPairs * 2;

    function addFlatPair() {
      for (let attempt = 0; attempt < 80; attempt++) {
        const u = Math.floor(rng() * H);
        const v = Math.floor(rng() * H);
        if (u === v || adj[u][v] || adj[v][u]) continue;
        adj[u][v] = 1;
        adj[v][u] = 1;
        return true;
      }
      return false;
    }

    function addHubPair() {
      if (hubIds.length === 0 || nonHubIds.length === 0) return false;
      for (let attempt = 0; attempt < 80; attempt++) {
        const u = pickFrom(nonHubIds);
        const v = pickFrom(hubIds);
        if (adj[u][v] || adj[v][u]) continue;
        adj[u][v] = 1;
        adj[v][u] = 1;
        return true;
      }
      return false;
    }

    function addFlatSingle() {
      for (let attempt = 0; attempt < 80; attempt++) {
        const u = Math.floor(rng() * H);
        const allowed = [];
        for (let v = 0; v < H; v++) {
          if (v !== u && !adj[u][v] && !adj[v][u]) allowed.push(v);
        }
        if (allowed.length === 0) continue;
        const v = pickFrom(allowed);
        adj[u][v] = 1;
        return true;
      }
      return false;
    }

    // One-way hub-and-spoke trust points from a spoke into a hub.
    function addSpokeToHubSingle() {
      if (hubIds.length === 0 || nonHubIds.length === 0) return false;
      for (let attempt = 0; attempt < 80; attempt++) {
        const u = pickFrom(nonHubIds);
        const allowed = [];
        for (const v of hubIds) {
          if (!adj[u][v] && !adj[v][u]) allowed.push(v);
        }
        if (allowed.length === 0) continue;
        const v = pickFrom(allowed);
        adj[u][v] = 1;
        return true;
      }
      return false;
    }

    if (hubMix >= 0.9999) {
      const addHubMutualPair = () => {
        const options = [];
        for (let a = 0; a < H; a++) {
          for (let b = a + 1; b < H; b++) {
            if ((!hubFlag[a] && !hubFlag[b]) || adj[a][b] || adj[b][a]) {
              continue;
            }
            options.push([a, b]);
          }
        }
        if (options.length === 0) return false;
        const [a, b] = options[Math.floor(rng() * options.length)];
        adj[a][b] = 1;
        adj[b][a] = 1;
        return true;
      };
      const addHubSingle = () => {
        const options = [];
        for (let a = 0; a < H; a++) {
          for (const b of hubIds) {
            if (a === b || adj[a][b] || adj[b][a]) continue;
            options.push([a, b]);
          }
        }
        if (options.length === 0) return false;
        const [a, b] = options[Math.floor(rng() * options.length)];
        adj[a][b] = 1;
        return true;
      };
      // Hub-only: mutual pairs touch a hub; single trust arrows target hubs.
      let hubPairsAdded = 0;
      while (hubPairsAdded < mutualPairs) {
        if (!addHubMutualPair()) break;
        hubPairsAdded++;
      }
      let hubSinglesAdded = 0;
      while (hubSinglesAdded < singlesTotal) {
        if (!addHubSingle()) break;
        hubSinglesAdded++;
      }
      // Every non-hub should trust at least one hub. A lone hub may keep
      // out-degree zero: a pure star of spoke->hub arrows has no reverse edge
      // that would violate 0% reciprocity.
      for (;;) {
        const outDegree = new Uint16Array(H);
        for (let u = 0; u < H; u++) {
          for (let v = 0; v < H; v++) if (adj[u][v]) outDegree[u]++;
        }
        let repaired = false;
        for (let u = 0; u < H; u++) {
          if (outDegree[u] > 0 || (hubFlag[u] && hubIds.length === 1)) {
            continue;
          }
          for (const v of hubIds) {
            if (u === v || adj[u][v] || adj[v][u]) continue;
            if (!hubFlag[u] && !hubFlag[v]) continue;
            adj[u][v] = 1;
            repaired = true;
            break;
          }
          if (repaired) break;
        }
        if (!repaired) break;
      }
      return adj;
    }

    let pairsAdded = 0;
    while (pairsAdded < mutualPairs) {
      const useHubPair = hubMix > 0 && rng() < hubMix;
      let added = useHubPair ? addHubPair() : addFlatPair();
      if (!added && useHubPair) added = addFlatPair();
      if (!added) {
        const options = [];
        for (let a = 0; a < H; a++) {
          for (let b = a + 1; b < H; b++) {
            if (adj[a][b] === 0 && adj[b][a] === 0) options.push([a, b]);
          }
        }
        if (options.length === 0) break;
        const [a, b] = options[Math.floor(rng() * options.length)];
        adj[a][b] = 1;
        adj[b][a] = 1;
      }
      pairsAdded++;
    }

    // One-way edges never add the reverse of an existing edge, so the
    // two-way / one-way split stays exact.
    let singlesAdded = 0;
    while (singlesAdded < singlesTotal) {
      const useSpokeToHub = hubMix > 0 && rng() < hubMix;
      let added = useSpokeToHub ? addSpokeToHubSingle() : addFlatSingle();
      if (!added && useSpokeToHub) added = addFlatSingle();
      if (!added) {
        const options = [];
        for (let a = 0; a < H; a++) {
          for (let b = a + 1; b < H; b++) {
            if (adj[a][b] === 0 && adj[b][a] === 0) options.push([a, b]);
          }
        }
        if (options.length === 0) break;
        const [a, b] = options[Math.floor(rng() * options.length)];
        if (rng() < 0.5) adj[a][b] = 1;
        else adj[b][a] = 1;
      }
      singlesAdded++;
    }

    function ensureMinimumOutgoing() {
      for (;;) {
        const outDegree = new Uint16Array(H);
        for (let u = 0; u < H; u++) {
          for (let v = 0; v < H; v++) {
            if (adj[u][v]) outDegree[u]++;
          }
        }
        let u = -1;
        for (let i = 0; i < H; i++) {
          if (outDegree[i] === 0) {
            u = i;
            break;
          }
        }
        if (u < 0) break;
        let repaired = false;
        for (let a = 0; a < H && !repaired; a++) {
          if (outDegree[a] < 2) continue;
          for (let b = 0; b < H && !repaired; b++) {
            if (!adj[a][b] || adj[b][a]) continue;
            let x = -1;
            if (b !== u && b !== a && !adj[b][u] && !adj[u][b]) {
              x = b;
            } else {
              for (let v = 0; v < H; v++) {
                if (
                  v !== u &&
                  v !== a &&
                  v !== b &&
                  !adj[v][u] &&
                  !adj[u][v]
                ) {
                  x = v;
                  break;
                }
              }
            }
            if (x >= 0) {
              adj[a][b] = 0;
              adj[u][x] = 1;
              repaired = true;
            }
          }
        }
        if (repaired) continue;
        for (let x = 0; x < H; x++) {
          if (adj[x][u] && !adj[u][x] && outDegree[x] >= 2) {
            adj[x][u] = 0;
            adj[u][x] = 1;
            repaired = true;
            break;
          }
        }
        if (repaired) continue;
        for (let a = 0; a < H && !repaired; a++) {
          for (let b = a + 1; b < H && !repaired; b++) {
            if (!adj[a][b] || !adj[b][a]) continue;
            if (outDegree[a] >= 2 && !adj[b][u]) {
              adj[a][b] = 0;
              adj[b][a] = 0;
              adj[u][b] = 1;
              adj[b][u] = 1;
              repaired = true;
            } else if (outDegree[b] >= 2 && !adj[a][u]) {
              adj[a][b] = 0;
              adj[b][a] = 0;
              adj[u][a] = 1;
              adj[a][u] = 1;
              repaired = true;
            } else if (outDegree[a] >= 2 && outDegree[b] >= 2) {
              for (let y = 0; y < H; y++) {
                if (y === u || y === a || y === b || adj[y][u] || adj[u][y]) continue;
                adj[a][b] = 0;
                adj[b][a] = 0;
                adj[u][y] = 1;
                adj[y][u] = 1;
                repaired = true;
                break;
              }
            }
          }
        }
        if (repaired) continue;
        for (let x = 0; x < H; x++) {
          if (x !== u && !adj[x][u] && !adj[u][x]) {
            adj[u][x] = 1;
            repaired = true;
            break;
          }
        }
        if (!repaired) break;
      }
    }
    ensureMinimumOutgoing();
    return adj;
  }

  function generateGraph(settings, protocolSeeds) {
    const H = settings.honest;
    const S = settings.sybilCount;
    const N = H + S;
    const K = settings.bucketSize;
    const mode = settings.mode;
    const useTrust = mode !== "open";
    const useOpen = mode !== "trust";
    const completeObs = N - 1 <= K;
    const meanTrustDegree = Math.max(1, Math.log2(Math.max(2, N)));
    const meanObsDegree = completeObs
      ? N - 1
      : Math.max(1, Math.log2(Math.max(2, N)));
    // Keep the honest web, infiltration origins, and Sybil-internal edge
    // streams independent. Changing the Sybil multiplier must not reroll the
    // whole honest graph or randomly change which honest nodes trust Sybils.
    const honestRng = makeRng([
      "trust-honest-web",
      SEED,
      H,
      K,
      settings.hubPct,
      settings.reciprocityPct,
      protocolSeeds.join(","),
    ]);
    const infiltrationRng = makeRng([
      "trust-infiltration",
      SEED,
      H,
      settings.infiltrationPct,
    ]);
    const sybilRng = makeRng(["trust-sybil-web", SEED, H, K]);

    const trustMap = useTrust
      ? Array.from({ length: N }, () => new Map())
      : null;
    const addTrust = (u, v, weight) => {
      if (!useTrust || u === v || trustMap[u].has(v)) return false;
      const w = clamp(Math.round(weight * 1000) / 1000, 0.005, 3);
      trustMap[u].set(v, w);
      return true;
    };

    if (useTrust) {
      const inf = S > 0 ? settings.infiltrationPct / 100 : 0;
      const hubs = pickTrustHubs(H, protocolSeeds);
      const baseHonestDegree = Math.min(
        Math.max(0, H - 1),
        Math.round(meanTrustDegree * (1 - inf)),
      );
      const hubMix = settings.hubPct / 100;
      const honestDegree =
        hubs.length > 0
          ? Math.max(
              1,
              Math.round(
                baseHonestDegree * (1 - hubMix) +
                  Math.min(baseHonestDegree, hubs.length) * hubMix,
              ),
            )
          : baseHonestDegree;
      const adj = buildHonestAdjacency(
        H,
        honestDegree,
        settings.reciprocityPct / 100,
        hubMix,
        hubs,
        honestRng,
      );
      for (let u = 0; u < H; u++) {
        for (let v = 0; v < H; v++) {
          if (adj[u][v]) addTrust(u, v, normal(honestRng, 0.8, 0.12));
        }
      }
      if (S > 0 && inf > 0) {
        const expected = meanTrustDegree * inf;
        const base = Math.floor(expected);
        const frac = expected - base;
        let infiltratingHonest = 0;
        for (let u = 0; u < H; u++) {
          const count = Math.min(
            S,
            base + (infiltrationRng() < frac ? 1 : 0),
          );
          if (count <= 0) continue;
          const targets = pickTargets(infiltrationRng, H, S, -1, count, new Set());
          let added = 0;
          for (const v of targets) {
            if (addTrust(u, v, normal(infiltrationRng, 0.45, 0.15))) added++;
          }
          if (added > 0) infiltratingHonest++;
        }
        // Non-zero infiltration should always expose at least one honest node
        // to a Sybil; otherwise rounding can leave the whole graph with no
        // honest->Sybil trust edge at all.
        if (infiltratingHonest === 0) {
          const u = Math.floor(infiltrationRng() * H);
          const target = Math.floor(infiltrationRng() * S);
          addTrust(u, H + target, normal(infiltrationRng, 0.45, 0.15));
        }
      }
      // Sybils have no incentive to trust honest nodes: all Sybil outbound
      // explicit trust stays inside the Sybil cluster.
      if (S > 1) {
        for (let u = H; u < N; u++) {
          const deg = Math.min(
            S - 1,
            sampleDegree(sybilRng, meanTrustDegree, N - 1),
          );
          const targets = pickTargets(sybilRng, H, S, u, deg, new Set());
          for (const v of targets) {
            addTrust(u, v, normal(sybilRng, 0.85, 0.1));
          }
        }
      }
    }

    let obsQuality = null;
    let obsMaturity = null;
    if (useOpen) {
      const obsRng = makeRng(["open-observations", SEED, H, S]);
      obsQuality = new Float64Array(N);
      obsMaturity = new Float64Array(N);
      for (let i = 0; i < N; i++) {
        obsQuality[i] = clamp(normal(obsRng, 0.82, 0.06), 0.2, 1);
      }
      for (let i = 0; i < H; i++) {
        obsMaturity[i] = clamp(normal(obsRng, 0.95, 0.03), 0.75, 1);
      }
      const late = settings.sybilArrivalPct / 100;
      for (let j = 0; j < S; j++) {
        const early = clamp(normal(obsRng, 0.95, 0.03), 0.75, 1);
        obsMaturity[H + j] =
          early * (1 - late) + OPEN_LATE_FLOOR * late;
      }
    }

    const outList = Array.from({ length: N }, () => []);
    const outSum = new Float64Array(N);
    const seen = Array.from({ length: N }, () => new Set());
    let edgeCount = 0;
    let maxWeight = 0;
    const addFinal = (u, v, weight) => {
      if (u === v || seen[u].has(v) || !(weight > 0)) return false;
      const w = clamp(Math.round(weight * 1000) / 1000, 0.001, 3);
      seen[u].add(v);
      outList[u].push({ to: v, weight: w });
      outSum[u] += w;
      edgeCount++;
      if (w > maxWeight) maxWeight = w;
      return true;
    };

    if (mode === "trust") {
      for (let u = 0; u < N; u++) {
        for (const [v, w] of trustMap[u]) addFinal(u, v, w);
      }
    } else if (mode === "open") {
      const obsEdgeRng = makeRng([
        "open-edges",
        SEED,
        H,
        S,
        K,
        settings.sybilArrivalPct,
      ]);
      for (let i = 0; i < N; i++) {
        const degree = completeObs
          ? N - 1
          : sampleDegree(obsEdgeRng, meanObsDegree, N - 1);
        const targets = pickTargets(
          obsEdgeRng,
          0,
          N,
          i,
          degree,
          new Set(),
        ).sort((a, b) => a - b);
        for (const v of targets) {
          const base = obsQuality[v] * obsMaturity[v];
          const w = clamp(
            base + normal(obsEdgeRng, 0, 0.04),
            0.005,
            1,
          );
          addFinal(i, v, w);
        }
      }
    } else {
      const obsEdgeRng = makeRng([
        "open-edges",
        SEED,
        H,
        S,
        K,
        settings.sybilArrivalPct,
      ]);
      const tw = settings.trustWeightPct / 100;
      const method = settings.combineMethod;
      for (let i = 0; i < N; i++) {
        const degree = completeObs
          ? N - 1
          : sampleDegree(obsEdgeRng, meanObsDegree, N - 1);
        const obsTargets = pickTargets(
          obsEdgeRng,
          0,
          N,
          i,
          degree,
          new Set(),
        );
        const targetsSet = new Set(trustMap[i].keys());
        for (const v of obsTargets) targetsSet.add(v);
        const targets = Array.from(targetsSet).sort((a, b) => a - b);
        for (const v of targets) {
          const t = trustMap[i].get(v) || 0;
          const base = obsQuality[v] * obsMaturity[v];
          const o = clamp(base + normal(obsEdgeRng, 0, 0.04), 0.005, 1);
          let w;
          if (method === "max") w = Math.max(t, o);
          else if (method === "min") w = Math.min(t, o);
          else if (method === "product") w = t * o;
          else w = tw * t + (1 - tw) * o;
          addFinal(i, v, w);
        }
      }
    }

    for (let i = 0; i < N; i++) {
      outList[i].sort((a, b) => b.weight - a.weight || a.to - b.to);
    }
    return {
      H,
      S,
      N,
      K,
      mode,
      meanDegree: mode === "open" ? meanObsDegree : meanTrustDegree,
      outList,
      outSum,
      edgeCount,
      maxWeight,
      obsQuality,
      obsMaturity,
    };
  }

  function randomBigId(rng) {
    let value = 0n;
    for (let i = 0; i < 8; i++) {
      value = (value << 32n) | BigInt((rng() * 0x100000000) >>> 0);
    }
    return value;
  }

  function ensureIds(settings) {
    const key = `${SEED}|${settings.honest}|${settings.sybilCount}`;
    if (idCache.key === key) {
      state.allIds = idCache.ids;
      return;
    }
    const honestRng = makeRng(["honest", "ids", SEED]);
    const sybilRng = makeRng(["sybil", "ids", SEED]);
    const ids = new Array(settings.honest + settings.sybilCount);
    for (let i = 0; i < settings.honest; i++) {
      ids[i] = randomBigId(honestRng);
    }
    for (let j = 0; j < settings.sybilCount; j++) {
      ids[settings.honest + j] = randomBigId(sybilRng);
    }
    idCache = { key, ids };
    state.allIds = ids;
  }

  function ringBucket(localId, otherId) {
    if (localId === otherId) return 256;
    let distance = localId > otherId ? localId - otherId : otherId - localId;
    if (distance > HALF_RING) distance = FULL_RING - distance;
    const high = Number(distance >> 224n);
    if (high !== 0) return Math.clz32(high);
    const next = Number((distance >> 192n) & 0xffffffffn);
    if (next !== 0) return 32 + Math.clz32(next);
    const shifts = [160n, 128n, 96n, 64n, 32n, 0n];
    for (let i = 0; i < shifts.length; i++) {
      const part = Number((distance >> shifts[i]) & 0xffffffffn);
      if (part !== 0) return 64 + i * 32 + Math.clz32(part);
    }
    return 256;
  }

  // ---------- seed policies ----------

  function chooseProtocolSeeds(H, count) {
    if (count <= 0 || H <= 0) return [];
    const rng = makeRng(["protocol-seeds", SEED, H]);
    const ids = Array.from({ length: H }, (_, i) => i);
    const take = Math.min(count, H);
    for (let i = 0; i < take; i++) {
      const j = i + Math.floor(rng() * (H - i));
      const tmp = ids[i];
      ids[i] = ids[j];
      ids[j] = tmp;
    }
    return ids.slice(0, take).sort((a, b) => a - b);
  }

  function allocateSeeds(settings, graph, protocolSeeds) {
    const H = graph.H;
    const N = graph.N;
    const protocolSet = new Set(protocolSeeds);
    const { counts } = allocateCounts(N, [
      settings.po,
      settings.pe,
      settings.d,
      settings.n,
    ]);
    const rng = makeRng([
      "policy-assign",
      SEED,
      H,
      settings.sybilCount,
      settings.po,
      settings.pe,
      settings.d,
      settings.n,
    ]);
    const order = Array.from({ length: N }, (_, i) => i);
    for (let i = N - 1; i > 0; i--) {
      const j = Math.floor(rng() * (i + 1));
      const tmp = order[i];
      order[i] = order[j];
      order[j] = tmp;
    }
    const policyByNode = new Array(N);
    let p = 0;
    for (let c = 0; c < POLICY_ORDER.length; c++) {
      for (let k = 0; k < counts[c]; k++) {
        policyByNode[order[p++]] = POLICY_ORDER[c];
      }
    }
    const nodeSeeds = new Array(N);
    const fallbackNode = (() => {
      for (let i = 0; i < N; i++) if (!protocolSet.has(i)) return i;
      return 0;
    })();
    for (let g = 0; g < N; g++) {
      const policy = policyByNode[g];
      const targets = graph.outList[g]
        .map((e) => e.to)
        .filter((to) => !protocolSet.has(to))
        .slice(0, settings.extraSeedCount);
      let seeds;
      if (policy === "protocol-only") {
        seeds = protocolSeeds.slice();
      } else if (policy === "protocol-extra") {
        seeds = Array.from(new Set([...protocolSeeds, ...targets])).sort(
          (a, b) => a - b,
        );
      } else if (policy === "disjoint") {
        seeds = targets.length > 0 ? targets.slice() : [fallbackNode];
        seeds.sort((a, b) => a - b);
      } else {
        seeds = [];
      }
      nodeSeeds[g] = seeds;
    }
    return {
      protocolSeeds,
      nodeSeeds,
      nodePolicies: policyByNode,
      policyCounts: counts,
    };
  }

  // ---------- personalized EigenTrust ----------

  function seedKey(seeds) {
    return seeds.length > 0 ? seeds.join(",") : "none";
  }

  function solveGraphFor(graph) {
    if (state.solveGraph && state.solveGraph.graph === graph) {
      return state.solveGraph;
    }
    const N = graph.N;
    const offsets = new Int32Array(N + 1);
    let total = 0;
    for (let u = 0; u < N; u++) {
      total += graph.outList[u].length;
      offsets[u + 1] = total;
    }
    const to = new Int32Array(total);
    const normWeight = new Float64Array(total);
    for (let u = 0; u < N; u++) {
      const edges = graph.outList[u];
      const sum = graph.outSum[u];
      const base = offsets[u];
      for (let k = 0; k < edges.length; k++) {
        to[base + k] = edges[k].to;
        normWeight[base + k] = sum > 0 ? edges[k].weight / sum : 0;
      }
    }
    state.solveGraph = { graph, offsets, to, normWeight };
    return state.solveGraph;
  }

  function rawSolveForSeeds(seeds) {
    const key = seedKey(seeds);
    const cached = state.rawSolveCache.get(key);
    if (cached) return cached;
    const graph = state.graph;
    const settings = state.settings;
    const N = graph.N;
    const alpha = settings.alphaPct / 100;
    const oneMinusAlpha = 1 - alpha;
    const flat = solveGraphFor(graph);
    const offsets = flat.offsets;
    const edgeTo = flat.to;
    const edgeNorm = flat.normWeight;
    const p = new Float64Array(N);
    if (seeds.length === 0) {
      const share = N > 0 ? 1 / N : 0;
      p.fill(share);
    } else {
      const share = 1 / seeds.length;
      for (let k = 0; k < seeds.length; k++) p[seeds[k]] += share;
    }
    let x = new Float64Array(p);
    let nx = new Float64Array(N);
    let iterations = 0;
    let residual = 0;
    for (let iter = 1; iter <= FLOW_MAX_ITERATIONS; iter++) {
      iterations = iter;
      nx.fill(0);
      for (let u = 0; u < N; u++) {
        const xu = x[u];
        if (!(xu > 0)) continue;
        const start = offsets[u];
        const end = offsets[u + 1];
        if (end > start) {
          const factor = oneMinusAlpha * xu;
          for (let k = start; k < end; k++) {
            nx[edgeTo[k]] += factor * edgeNorm[k];
          }
        } else {
          const factor = oneMinusAlpha * xu;
          for (let j = 0; j < N; j++) nx[j] += factor * p[j];
        }
      }
      for (let j = 0; j < N; j++) nx[j] += alpha * p[j];
      let delta = 0;
      for (let j = 0; j < N; j++) delta += Math.abs(nx[j] - x[j]);
      const tmp = x;
      x = nx;
      nx = tmp;
      residual = delta;
      if (delta < FLOW_TOLERANCE) break;
    }
    let maxRaw = 0;
    for (let j = 0; j < N; j++) if (x[j] > maxRaw) maxRaw = x[j];
    if (maxRaw <= 0) maxRaw = 1;
    let rawHonestMass = 0;
    let rawSybilMass = 0;
    for (let j = 0; j < graph.H; j++) rawHonestMass += x[j];
    for (let j = graph.H; j < N; j++) rawSybilMass += x[j];
    const raw = {
      key,
      seeds: seeds.slice(),
      x,
      p,
      maxRaw,
      iterations,
      residual,
      rawHonestMass,
      rawSybilMass,
    };
    state.rawSolveCache.set(key, raw);
    return raw;
  }

  function resultForNode(global) {
    const seeds = state.nodeSeeds[global] || [];
    const key = seedKey(seeds);
    const cacheKey = `${key}|${state.settings.minSupportPct}`;
    const cached = state.resultCache.get(cacheKey);
    if (cached) return cached;
    const raw = rawSolveForSeeds(seeds);
    const graph = state.graph;
    const cutoff =
      state.settings.minSupportPct > 0
        ? state.settings.minSupportPct / 100
        : MIN_WEIGHT_EPS;
    const weights = new Float64Array(graph.N);
    const rawNorm = new Float64Array(graph.N);
    let honestReached = 0;
    let sybilReached = 0;
    for (let j = 0; j < graph.N; j++) {
      const value = raw.x[j] / raw.maxRaw;
      rawNorm[j] = value;
      if (value >= cutoff) {
        weights[j] = value;
        if (j < graph.H) honestReached++;
        else sybilReached++;
      }
    }
    const result = {
      kind: "trust",
      key,
      seedKey: key,
      raw,
      rawNorm,
      weights,
      cutoff,
      honestReached,
      sybilReached,
      iterations: raw.iterations,
      residual: raw.residual,
    };
    state.resultCache.set(cacheKey, result);
    return result;
  }

  function weightsForNode(global) {
    return resultForNode(global);
  }

  function averageHonestWeights() {
    const settings = state.settings;
    const graph = state.graph;
    const key = `${state.graphVersion}|${settings.mode}|${settings.alphaPct}|${settings.minSupportPct}|${settings.combineMethod}|${settings.trustWeightPct}|${settings.sybilArrivalPct}`;
    if (
      state.averageWeightsCache.key === key &&
      state.averageWeightsCache.weights
    ) {
      return state.averageWeightsCache.weights;
    }
    const N = graph.N;
    const H = graph.H;
    const avg = new Float64Array(N);
    if (H > 0) {
      for (let i = 0; i < H; i++) {
        const w = weightsForNode(i).weights;
        for (let j = 0; j < N; j++) avg[j] += w[j];
      }
      let max = 0;
      for (let j = 0; j < N; j++) {
        avg[j] /= H;
        if (avg[j] > max) max = avg[j];
      }
      if (max > 0) {
        for (let j = 0; j < N; j++) avg[j] /= max;
      }
    }
    state.averageWeightsCache = { key, weights: avg };
    return avg;
  }

  // ---------- routing table and attack analysis ----------

  function bucketSybilCapacity(bucket, K) {
    if (bucket >= 250) return Math.min(K, 2 ** (256 - bucket));
    return K;
  }

  function buildRoutingTable(observerGlobal, weights, withCells = true) {
    const settings = state.settings;
    const graph = state.graph;
    const N = graph.N;
    const K = settings.bucketSize;
    const buckets = Array.from({ length: BUCKET_COUNT }, () => []);
    const localId = state.allIds[observerGlobal];
    for (let j = 0; j < N; j++) {
      if (j === observerGlobal) continue;
      if (!(weights[j] > 0)) continue;
      const bucket = ringBucket(localId, state.allIds[j]);
      if (bucket < BUCKET_COUNT) buckets[bucket].push(j);
    }
    const weightOf = (g) => weights[g];
    const idOf = (g) => state.allIds[g];
    const cells = withCells ? new Array(BUCKET_COUNT) : null;
    let filled = 0;
    let honestSlots = 0;
    let sybilSlots = 0;
    let emptyBuckets = 0;
    let sybilOnlyBuckets = 0;
    let capturedBuckets = 0;
    let honestBuckets = 0;
    const H = graph.H;
    for (let bucket = 0; bucket < BUCKET_COUNT; bucket++) {
      const list = buckets[bucket];
      if (list.length === 0) {
        emptyBuckets++;
        if (withCells) {
          cells[bucket] = { bucket, honest: 0, sybil: 0, size: 0 };
        }
        continue;
      }
      if (list.length > K) {
        list.sort((a, b) => {
          const wa = weightOf(a);
          const wb = weightOf(b);
          if (wa !== wb) return wb - wa;
          const ia = idOf(a);
          const ib = idOf(b);
          return ia < ib ? -1 : ia > ib ? 1 : 0;
        });
      }
      const take = Math.min(K, list.length);
      let hSlots = 0;
      let sSlots = 0;
      for (let i = 0; i < take; i++) {
        if (list[i] < H) hSlots++;
        else sSlots++;
      }
      filled += take;
      honestSlots += hSlots;
      sybilSlots += sSlots;
      if (hSlots > 0) honestBuckets++;
      else {
        sybilOnlyBuckets++;
        if (sSlots === K) capturedBuckets++;
      }
      if (withCells) {
        cells[bucket] = { bucket, honest: hSlots, sybil: sSlots, size: take };
      }
    }
    return {
      cells,
      filled,
      honestSlots,
      sybilSlots,
      sybilShare: filled > 0 ? sybilSlots / filled : 0,
      emptyBuckets,
      sybilOnlyBuckets,
      capturedBuckets,
      honestBuckets,
    };
  }

  function analyzeNodeAttacks(observerGlobal, weights, withCells = false) {
    const graph = state.graph;
    const H = graph.H;
    const S = graph.S;
    const N = graph.N;
    const K = state.settings.bucketSize;
    const groups = new Map();
    for (let j = 0; j < H; j++) {
      if (j === observerGlobal) continue;
      const w = weights[j];
      if (!(w > 0)) continue;
      const bucket = ringBucket(
        state.allIds[observerGlobal],
        state.allIds[j],
      );
      if (bucket >= BUCKET_COUNT) continue;
      let list = groups.get(bucket);
      if (!list) {
        list = [];
        groups.set(bucket, list);
      }
      list.push(w);
    }
    for (const list of groups.values()) list.sort((a, b) => b - a);
    const occupied = Array.from(groups.keys()).sort(
      (a, b) => groups.get(a).length - groups.get(b).length || a - b,
    );
    const occupiedSet = new Set(occupied);
    const emptyBuckets = [];
    for (let b = 1; b < BUCKET_COUNT; b++) {
      if (!occupiedSet.has(b)) emptyBuckets.push(b);
    }
    const sybils = [];
    for (let j = H; j < N; j++) {
      if (weights[j] > 0) sybils.push(weights[j]);
    }
    const makeCells = () =>
      withCells
        ? Array.from({ length: BUCKET_COUNT }, (_, bucket) => ({
            bucket,
            honest: 0,
            sybil: 0,
            size: 0,
          }))
        : null;
    const fillCells = makeCells();
    const eclipseCells = makeCells();
    let baselineHonestSlots = 0;
    let fillHonestBuckets = 0;
    for (const [b, list] of groups.entries()) {
      const hSlots = Math.min(K, list.length);
      baselineHonestSlots += hSlots;
      if (hSlots > 0) fillHonestBuckets++;
      if (fillCells && hSlots > 0) {
        fillCells[b] = { bucket: b, honest: hSlots, sybil: 0, size: hSlots };
      }
    }
    // Fill: pack positive Sybils into empty buckets.
    const sybilCount = sybils.length;
    let fillSlots = 0;
    let fillSybilOnly = 0;
    let fillCaptured = 0;
    let remaining = sybilCount;
    for (let i = 0; i < emptyBuckets.length && remaining > 0; i++) {
      const b = emptyBuckets[i];
      const cap = bucketSybilCapacity(b, K);
      const take = Math.min(cap, remaining);
      if (take <= 0) continue;
      fillSlots += take;
      fillSybilOnly++;
      if (take === K) fillCaptured++;
      if (fillCells) {
        fillCells[b] = { bucket: b, honest: 0, sybil: take, size: take };
      }
      remaining -= take;
    }
    const fillFilled = baselineHonestSlots + fillSlots;
    const fillShare = fillFilled > 0 ? fillSlots / fillFilled : 0;

    // Eclipse: spread the highest-weight Sybils over occupied buckets.
    let eclipseSlots = 0;
    let eclipseHonestSlots = 0;
    let eclipseFilled = 0;
    let eclipseSybilOnly = 0;
    let eclipseCaptured = 0;
    let eclipseHonestBuckets = 0;
    if (sybilCount > 0 && occupied.length > 0) {
      const bucketSybils = new Map();
      for (const b of occupied) bucketSybils.set(b, []);
      const sortedSybils = sybils.slice().sort((a, b) => b - a);
      const capacities = new Map(
        occupied.map((b) => [b, bucketSybilCapacity(b, K)]),
      );
      let idx = 0;
      let pos = 0;
      let dir = 1;
      while (idx < sortedSybils.length) {
        let placed = false;
        for (let tries = 0; tries < occupied.length; tries++) {
          const b = occupied[pos];
          const list = bucketSybils.get(b);
          if (list.length < capacities.get(b)) {
            list.push(sortedSybils[idx++]);
            placed = true;
            break;
          }
          pos += dir;
          if (pos >= occupied.length) {
            pos = occupied.length - 1;
            dir = -1;
          } else if (pos < 0) {
            pos = 0;
            dir = 1;
          }
        }
        if (!placed) break;
        pos += dir;
        if (pos >= occupied.length) {
          pos = occupied.length - 1;
          dir = -1;
        } else if (pos < 0) {
          pos = 0;
          dir = 1;
        }
      }
      for (const b of occupied) {
        const candidates = [];
        const honest = groups.get(b);
        const honestLimit = Math.min(K, honest.length);
        for (let i = 0; i < honestLimit; i++) {
          candidates.push({ w: honest[i], sybil: 0 });
        }
        for (const w of bucketSybils.get(b)) {
          candidates.push({ w, sybil: 1 });
        }
        candidates.sort((a, b2) => b2.w - a.w || a.sybil - b2.sybil);
        const take = Math.min(K, candidates.length);
        let hSlots = 0;
        let sSlots = 0;
        for (let i = 0; i < take; i++) {
          if (candidates[i].sybil) sSlots++;
          else hSlots++;
        }
        eclipseSlots += sSlots;
        eclipseHonestSlots += hSlots;
        eclipseFilled += take;
        if (hSlots > 0) eclipseHonestBuckets++;
        if (sSlots > 0 && hSlots === 0) eclipseSybilOnly++;
        if (sSlots === K) eclipseCaptured++;
        if (eclipseCells) {
          eclipseCells[b] = { bucket: b, honest: hSlots, sybil: sSlots, size: take };
        }
      }
    }
    const eclipseShare =
      eclipseFilled > 0 ? eclipseSlots / eclipseFilled : 0;
    return {
      eclipse: {
        share: eclipseShare,
        sybilSlots: eclipseSlots,
        honestSlots: eclipseHonestSlots,
        filled: eclipseFilled,
        sybilOnlyBuckets: eclipseSybilOnly,
        capturedBuckets: eclipseCaptured,
        populated: occupied.length,
        emptyBuckets: BUCKET_COUNT - occupied.length,
        honestBuckets: eclipseHonestBuckets,
        cells: eclipseCells,
      },
      fill: {
        share: fillShare,
        sybilSlots: fillSlots,
        honestSlots: baselineHonestSlots,
        filled: fillFilled,
        sybilOnlyBuckets: fillSybilOnly,
        capturedBuckets: fillCaptured,
        populated: occupied.length + fillSybilOnly,
        emptyBuckets: BUCKET_COUNT - (occupied.length + fillSybilOnly),
        honestBuckets: fillHonestBuckets,
        cells: fillCells,
      },
    };
  }

  function clearSolveCaches() {
    state.rawSolveCache = new Map();
    state.resultCache = new Map();
    state.aggregateCache = { key: "", value: null };
    state.seedAggregateCache = { key: "", value: null };
    state.averageWeightsCache = { key: "", weights: null };
  }

  function getAggregateStats() {
    const settings = state.settings;
    const graph = state.graph;
    const key = `${state.graphVersion}|${settings.mode}|${settings.alphaPct}|${settings.minSupportPct}|${settings.bucketSize}|${settings.combineMethod}|${settings.trustWeightPct}|${settings.sybilArrivalPct}`;
    if (state.aggregateCache.key === key) return state.aggregateCache.value;
    const H = graph.H;
    const S = graph.S;
    const N = graph.N;
    let reachedHonestSum = 0;
    let reachedSybilSum = 0;
    let iterationsSum = 0;
    let maxIterations = 0;
    let residualMax = 0;
    let eclipseAffected = 0;
    let fillAffected = 0;
    let unionAffected = 0;
    const policyAffected = {
      "protocol-only": 0,
      "protocol-extra": 0,
      disjoint: 0,
      none: 0,
    };
    const policyTotals = {
      "protocol-only": 0,
      "protocol-extra": 0,
      disjoint: 0,
      none: 0,
    };
    let sybilSeedAffected = 0;
    let sybilSeedTotal = 0;
    const affectedNodes = [];
    let currentSybilSlots = 0;
    let currentFilled = 0;
    let currentCapturedBuckets = 0;
    let currentSybilOnlyBuckets = 0;
    let currentCapturedObservers = 0;
    let worstAttack = {
      share: -1,
      index: 0,
      attack: "fill",
      sybilSlots: 0,
      filled: 0,
      sybilOnlyBuckets: 0,
    };
    const views = [];
    const uniqueKeys = new Set();
    for (let observer = 0; observer < H; observer++) {
      const result = weightsForNode(observer);
      views.push(result);
      uniqueKeys.add(result.seedKey || result.key);
      reachedHonestSum += result.honestReached;
      reachedSybilSum += result.sybilReached;
      if (result.kind !== "open") {
        iterationsSum += result.iterations;
        maxIterations = Math.max(maxIterations, result.iterations);
        residualMax = Math.max(residualMax, result.residual);
      }
      const policy = state.nodePolicies[observer];
      const seedsUsed = state.nodeSeeds[observer] || [];
      const hasSybilSeed = seedsUsed.some((seed) => seed >= H);
      if (policy in policyTotals) policyTotals[policy]++;
      if (hasSybilSeed) sybilSeedTotal++;
      const currentTable = buildRoutingTable(observer, result.weights, false);
      currentSybilSlots += currentTable.sybilSlots;
      currentFilled += currentTable.filled;
      currentCapturedBuckets += currentTable.capturedBuckets;
      currentSybilOnlyBuckets += currentTable.sybilOnlyBuckets;
      if (currentTable.capturedBuckets > 0) currentCapturedObservers++;
      const attacks = analyzeNodeAttacks(observer, result.weights);
      const eclipseSucceeds = attacks.eclipse.share > 0.5;
      const fillSucceeds = attacks.fill.share > 0.5;
      const attackTypes = [];
      if (eclipseSucceeds) {
        eclipseAffected++;
        attackTypes.push("eclipse");
      }
      if (fillSucceeds) {
        fillAffected++;
        attackTypes.push("fill");
      }
      if (eclipseSucceeds || fillSucceeds) {
        unionAffected++;
        if (policy in policyAffected) policyAffected[policy]++;
        if (hasSybilSeed) sybilSeedAffected++;
        affectedNodes.push({ index: observer, types: attackTypes });
      }
      for (const [name, resultAttack] of [
        ["eclipse", attacks.eclipse],
        ["fill", attacks.fill],
      ]) {
        if (
          resultAttack.share > worstAttack.share + 1e-9 ||
          (Math.abs(resultAttack.share - worstAttack.share) <= 1e-9 &&
            resultAttack.sybilOnlyBuckets > worstAttack.sybilOnlyBuckets)
        ) {
          worstAttack = {
            share: resultAttack.share,
            index: observer,
            attack: name,
            sybilSlots: resultAttack.sybilSlots,
            filled: resultAttack.filled,
            sybilOnlyBuckets: resultAttack.sybilOnlyBuckets,
          };
        }
      }
    }
    const viewGroups = new Map();
    for (let i = 0; i < H; i++) {
      const view = views[i];
      let group = viewGroups.get(view);
      if (!group) {
        let sumSq = 0;
        const w = view.weights;
        for (let j = 0; j < N; j++) sumSq += w[j] * w[j];
        group = {
          weights: w,
          count: 0,
          norm: Math.sqrt(sumSq),
        };
        viewGroups.set(view, group);
      }
      group.count++;
    }
    const groups = Array.from(viewGroups.values());
    let agreementSum = 0;
    let agreementPairs = 0;
    for (let a = 0; a < groups.length; a++) {
      const ga = groups[a];
      if (!(ga.norm > 0)) continue;
      if (ga.count > 1) {
        const pairs = (ga.count * (ga.count - 1)) / 2;
        agreementSum += pairs;
        agreementPairs += pairs;
      }
      for (let b = a + 1; b < groups.length; b++) {
        const gb = groups[b];
        if (!(gb.norm > 0)) continue;
        const pairs = ga.count * gb.count;
        const aWeights = ga.weights;
        const bWeights = gb.weights;
        let dot = 0;
        for (let k = 0; k < N; k++) dot += aWeights[k] * bWeights[k];
        agreementSum += pairs * (dot / (ga.norm * gb.norm));
        agreementPairs += pairs;
      }
    }
    const worstCurrentTable =
      H > 0 && views[worstAttack.index]
        ? buildRoutingTable(worstAttack.index, views[worstAttack.index].weights, false)
        : null;
    const value = {
      totalHonest: H,
      totalSybils: S,
      avgHonestReached: H > 0 ? reachedHonestSum / H : 0,
      avgSybilReached: H > 0 ? reachedSybilSum / H : 0,
      convergence: {
        avgIterations: H > 0 ? iterationsSum / H : 0,
        maxIterations,
        residualMax,
      },
      avgViewAgreement: agreementPairs > 0 ? agreementSum / agreementPairs : 1,
      uniqueViews: uniqueKeys.size,
      attackAnalysis: {
        eclipseAffected,
        fillAffected,
        unionAffected,
        worst: worstAttack,
        policyAffected,
        policyTotals,
        sybilSeedAffected,
        sybilSeedTotal,
        affectedNodes,
      },
      currentRouting: {
        sybilSlots: currentSybilSlots,
        filled: currentFilled,
        sybilShare: currentFilled > 0 ? currentSybilSlots / currentFilled : 0,
        capturedBuckets: currentCapturedBuckets,
        sybilOnlyBuckets: currentSybilOnlyBuckets,
        capturedObservers: currentCapturedObservers,
      },
      worstCurrentTable: worstCurrentTable
        ? {
            sybilSlots: worstCurrentTable.sybilSlots,
            filled: worstCurrentTable.filled,
            sybilShare: worstCurrentTable.sybilShare,
            capturedBuckets: worstCurrentTable.capturedBuckets,
            sybilOnlyBuckets: worstCurrentTable.sybilOnlyBuckets,
          }
        : null,
    };
    state.aggregateCache = { key, value };
    return value;
  }

  function getSeedAggregateStats() {
    const settings = state.settings;
    const graph = state.graph;
    const key = `${state.graphVersion}|seeds|${settings.alphaPct}|${settings.minSupportPct}`;
    if (state.seedAggregateCache.key === key) {
      return state.seedAggregateCache.value;
    }
    const H = graph.H;
    const S = graph.S;
    const N = graph.N;
    let sybilMassSum = 0;
    let honestMassSum = 0;
    const topK = Math.min(10, Math.max(0, N - 1));
    let topHonestSlots = 0;
    let worstSybilShare = -1;
    let worstIndex = 0;
    let reachedHonestSum = 0;
    let reachedSybilSum = 0;
    let iterationsSum = 0;
    let maxIterations = 0;
    let residualMax = 0;
    let seedSizeSum = 0;
    let noSeedCount = 0;
    const views = [];
    const uniqueKeys = new Set();
    for (let observer = 0; observer < H; observer++) {
      const result = weightsForNode(observer);
      views.push(result);
      uniqueKeys.add(result.seedKey || result.key);
      const raw = result.raw;
      if (topK > 0) {
        const topVal = new Float64Array(topK);
        const topGlobal = new Int32Array(topK);
        topGlobal.fill(-1);
        const rawX = raw.x;
        for (let j = 0; j < N; j++) {
          if (j === observer) continue;
          const val = rawX[j];
          if (!(val > 0)) continue;
          if (topGlobal[topK - 1] !== -1 && val <= topVal[topK - 1]) continue;
          let pos = topK - 1;
          while (pos > 0 && val > topVal[pos - 1]) {
            topVal[pos] = topVal[pos - 1];
            topGlobal[pos] = topGlobal[pos - 1];
            pos--;
          }
          topVal[pos] = val;
          topGlobal[pos] = j;
        }
        for (let k = 0; k < topK; k++) {
          if (topGlobal[k] >= 0 && topGlobal[k] < H) topHonestSlots++;
        }
      }
      const total = raw.rawHonestMass + raw.rawSybilMass;
      const sybilShare = total > 0 ? raw.rawSybilMass / total : 0;
      sybilMassSum += sybilShare;
      honestMassSum += 1 - sybilShare;
      if (sybilShare > worstSybilShare + 1e-12) {
        worstSybilShare = sybilShare;
        worstIndex = observer;
      }
      reachedHonestSum += result.honestReached;
      reachedSybilSum += result.sybilReached;
      iterationsSum += result.iterations;
      maxIterations = Math.max(maxIterations, result.iterations);
      residualMax = Math.max(residualMax, result.residual);
      const seeds = state.nodeSeeds[observer] || [];
      seedSizeSum += seeds.length;
      if (seeds.length === 0) noSeedCount++;
    }
    const viewGroups = new Map();
    for (let i = 0; i < H; i++) {
      const view = views[i];
      let group = viewGroups.get(view);
      if (!group) {
        let sumSq = 0;
        const w = view.weights;
        for (let j = 0; j < N; j++) sumSq += w[j] * w[j];
        group = {
          weights: w,
          count: 0,
          norm: Math.sqrt(sumSq),
        };
        viewGroups.set(view, group);
      }
      group.count++;
    }
    const groups = Array.from(viewGroups.values());
    let agreementSum = 0;
    let agreementPairs = 0;
    for (let a = 0; a < groups.length; a++) {
      const ga = groups[a];
      if (!(ga.norm > 0)) continue;
      if (ga.count > 1) {
        const pairs = (ga.count * (ga.count - 1)) / 2;
        agreementSum += pairs;
        agreementPairs += pairs;
      }
      for (let b = a + 1; b < groups.length; b++) {
        const gb = groups[b];
        if (!(gb.norm > 0)) continue;
        const pairs = ga.count * gb.count;
        const aWeights = ga.weights;
        const bWeights = gb.weights;
        let dot = 0;
        for (let k = 0; k < N; k++) dot += aWeights[k] * bWeights[k];
        agreementSum += pairs * (dot / (ga.norm * gb.norm));
        agreementPairs += pairs;
      }
    }
    const avgSybilShare = H > 0 ? sybilMassSum / H : 0;
    const avgHonestShare = 1 - avgSybilShare;
    const populationShare = N > 0 ? S / N : 0;
    const honestPerNode = H > 0 ? avgHonestShare / H : 0;
    const sybilPerNode = S > 0 ? avgSybilShare / S : 0;
    const value = {
      totalHonest: H,
      totalSybils: S,
      avgSybilShare,
      avgHonestShare,
      populationShare,
      sybilOverrep: avgSybilShare - populationShare,
      sybilOverrepFactor:
        populationShare > 0 ? avgSybilShare / populationShare : 0,
      honestPerNode,
      sybilPerNode,
      honestPerNodeRatio:
        sybilPerNode > 0 ? honestPerNode / sybilPerNode : null,
      topK,
      avgTop10HonestShare:
        H > 0 && topK > 0 ? topHonestSlots / (H * topK) : 1,
      peerHonestBaseline: N > 1 ? (H - 1) / (N - 1) : 1,
      worstObserver: { index: worstIndex, share: Math.max(0, worstSybilShare) },
      avgReachedHonest: H > 0 ? reachedHonestSum / H : 0,
      avgReachedSybils: H > 0 ? reachedSybilSum / H : 0,
      avgSeedSize: H > 0 ? seedSizeSum / H : 0,
      noSeedHonest: noSeedCount,
      uniqueViews: uniqueKeys.size,
      avgViewAgreement: agreementPairs > 0 ? agreementSum / agreementPairs : 1,
      convergence: {
        avgIterations: H > 0 ? iterationsSum / H : 0,
        maxIterations,
        residualMax,
      },
    };
    state.seedAggregateCache = { key, value };
    return value;
  }

  // ---------- controls sync ----------

  function applyPolicyOutputs(settings) {
    const N = settings.honest + settings.sybilCount;
    const { counts, fractions } = allocateCounts(N, [
      settings.po,
      settings.pe,
      settings.d,
      settings.n,
    ]);
    const pctText = (f) => `${Math.round(f * 100)}%`;
    const entries = [
      [ui.poOut, counts[0], fractions[0]],
      [ui.peOut, counts[1], fractions[1]],
      [ui.dOut, counts[2], fractions[2]],
      [ui.nOut, counts[3], fractions[3]],
    ];
    for (const [el, count, frac] of entries) {
      el.textContent = `${pctText(frac)} · ${formatCount(count)} nodes`;
    }
  }

  function syncSeedControlOutputs(settings) {
    ui.seedHonestOut.textContent = `${formatCount(settings.honest)} nodes`;
    ui.seedMultOut.textContent = `×${formatMultiplier(settings.mult)} · ${formatCount(settings.sybilCount)} Sybils`;
    const globalCount = Math.min(settings.globalSeedCount, settings.honest);
    ui.seedGlobalCountOut.textContent = `${globalCount} global ${globalCount === 1 ? "seed" : "seeds"}`;
    ui.seedGlobalDropOut.textContent = `${settings.globalDropPct}% drop`;
    ui.seedFriendsOut.textContent =
      settings.friendMean === 0
        ? "0 avg friends"
        : `${settings.friendMean} avg ${settings.friendMean === 1 ? "friend" : "friends"}`;
    ui.seedReciprocityOut.textContent = `${settings.reciprocityPct}% reciprocal`;
    ui.seedSybilSeedsOut.textContent =
      settings.sybilSeedNodes === 0
        ? "0 honest nodes"
        : `${formatCount(settings.sybilSeedNodes)} honest ${settings.sybilSeedNodes === 1 ? "node" : "nodes"}`;
    ui.seedAlphaOut.textContent = `${settings.alphaPct}%`;
    ui.seedPingsOut.textContent = `${settings.pingMean} ${settings.pingMean === 1 ? "peer" : "peers"}`;
    ui.seedMemoryOut.textContent = `${settings.memoryRounds} ${settings.memoryRounds === 1 ? "round" : "rounds"}`;
    if (
      settings.memoryRounds > 1 ||
      settings.sybilHistory < settings.memoryRounds
    ) {
      const exposure = Math.min(
        1,
        settings.sybilHistory / Math.max(1, settings.memoryRounds),
      );
      ui.seedHistoryOut.textContent = `${settings.sybilHistory} ${settings.sybilHistory === 1 ? "round" : "rounds"} · ${formatMassPercent(exposure)} of memory`;
    } else {
      ui.seedHistoryOut.textContent = `${settings.sybilHistory} ${settings.sybilHistory === 1 ? "round" : "rounds"}`;
    }
    ui.seedSybilQualityOut.textContent =
      settings.sybilQualityGapPct === 0
        ? "same quality"
        : `−${settings.sybilQualityGapPct} pts`;
    ui.seedSybilFailureOut.textContent = `${settings.sybilFailurePct}% fail`;
    ui.seedHonestBiasOut.textContent = `${settings.honestObsBiasPct}% honest peers`;
    for (const btn of ui.seedPresetBtns) {
      const preset = SEED_DISADVANTAGE_PRESETS[btn.dataset.preset];
      btn.classList.toggle(
        "is-active",
        !!preset &&
          preset.memory === settings.memoryRounds &&
          preset.history === settings.sybilHistory &&
          preset.gap === settings.sybilQualityGapPct &&
          preset.failure === settings.sybilFailurePct &&
          preset.bias === settings.honestObsBiasPct,
      );
    }
    ui.bucketKOut.textContent = String(settings.bucketSize);
    ui.minSupportOut.textContent =
      settings.minSupportPct === 0
        ? "0% · all positive"
        : `${settings.minSupportPct}% of max`;
    syncMaturityChrome("seeds", settings);
  }

  function syncControlOutputs(settings) {
    ui.honestOut.textContent = `${formatCount(settings.honest)} nodes`;
    ui.multOut.textContent = `×${formatMultiplier(settings.mult)} · ${formatCount(settings.sybilCount)} Sybils`;
    ui.alphaOut.textContent = `${settings.alphaPct}%`;
    ui.protocolSeedsOut.textContent = `${settings.protocolSeedCount} bootstrap ${settings.protocolSeedCount === 1 ? "peer" : "peers"}`;
    ui.extraSeedsOut.textContent = `${settings.extraSeedCount} trusted ${settings.extraSeedCount === 1 ? "peer" : "peers"}`;
    if (Number(ui.honest.value) !== settings.honest) ui.honest.value = String(settings.honest);
    const multIndex = indexForMultiplier(settings.mult);
    if (Number(ui.mult.value) !== multIndex) ui.mult.value = String(multIndex);
    if (Number(ui.alpha.value) !== settings.alphaPct) ui.alpha.value = String(settings.alphaPct);
    if (Number(ui.protocolSeeds.value) !== settings.protocolSeedCount) ui.protocolSeeds.value = String(settings.protocolSeedCount);
    if (Number(ui.extraSeeds.value) !== settings.extraSeedCount) ui.extraSeeds.value = String(settings.extraSeedCount);
    if (Number(ui.po.value) !== settings.po) ui.po.value = String(settings.po);
    if (Number(ui.pe.value) !== settings.pe) ui.pe.value = String(settings.pe);
    if (Number(ui.d.value) !== settings.d) ui.d.value = String(settings.d);
    if (Number(ui.n.value) !== settings.n) ui.n.value = String(settings.n);
    if (Number(ui.bucketK.value) !== settings.bucketSize) ui.bucketK.value = String(settings.bucketSize);
    ui.bucketKOut.textContent = String(settings.bucketSize);
    if (Number(ui.minSupport.value) !== settings.minSupportPct) ui.minSupport.value = String(settings.minSupportPct);
    ui.minSupportOut.textContent =
      settings.minSupportPct === 0
        ? "0% · all positive"
        : `${settings.minSupportPct}% of max`;
    applyPolicyOutputs(settings);
    const trustMode = settings.mode !== "open";
    const openMode = settings.mode === "open" || settings.mode === "combined";
    if (ui.scoreMode.value !== settings.mode) ui.scoreMode.value = settings.mode;
    if (Number(ui.hub.value) !== settings.hubPct) {
      ui.hub.value = String(settings.hubPct);
    }
    ui.hubOut.textContent =
      settings.hubPct === 0
        ? "0% flat peer web"
        : settings.hubPct === 100
          ? "100% hub-only (lazy)"
          : `${settings.hubPct}% hub-and-spoke`;
    if (Number(ui.infiltration.value) !== settings.infiltrationPct) {
      ui.infiltration.value = String(settings.infiltrationPct);
    }
    ui.infiltrationOut.textContent = `${settings.infiltrationPct}% trust → Sybils`;
    if (Number(ui.reciprocity.value) !== settings.reciprocityPct) {
      ui.reciprocity.value = String(settings.reciprocityPct);
    }
    ui.reciprocityOut.textContent = `${settings.reciprocityPct}% two-way`;
    if (Number(ui.sybilArrival.value) !== settings.sybilArrivalPct) {
      ui.sybilArrival.value = String(settings.sybilArrivalPct);
    }
    const arrivalPreset =
      settings.sybilArrivalPct === 0
        ? "early"
        : settings.sybilArrivalPct === 50
          ? "mixed"
          : settings.sybilArrivalPct === 100
            ? "late"
            : "custom";
    if (ui.arrivalPreset.value !== arrivalPreset) {
      ui.arrivalPreset.value = arrivalPreset;
    }
    const arrivalLabel =
      settings.sybilArrivalPct === 0
        ? "Early"
        : settings.sybilArrivalPct === 100
          ? "Late"
          : settings.sybilArrivalPct <= 30
            ? "Mostly early"
            : settings.sybilArrivalPct >= 70
              ? "Mostly late"
              : "Staggered";
    ui.sybilArrivalOut.textContent = `${arrivalLabel} · ${settings.sybilArrivalPct}%`;
    if (ui.combineMethod.value !== settings.combineMethod) {
      ui.combineMethod.value = settings.combineMethod;
    }
    if (Number(ui.trustWeight.value) !== settings.trustWeightPct) {
      ui.trustWeight.value = String(settings.trustWeightPct);
    }
    ui.trustWeightOut.textContent = `${settings.trustWeightPct}% trust · ${100 - settings.trustWeightPct}% open`;
    document.querySelectorAll(".need-trust").forEach((el) => {
      el.hidden = false;
    });
    if (ui.presetStrip) ui.presetStrip.hidden = false;
    const showTrustTopology = settings.mode !== "open";
    ui.topologyPresetField.hidden = !showTrustTopology;
    let topologyPresetKey = "custom";
    if (!state.maturityActive.explorer) {
      for (const key of Object.keys(TOPOLOGY_PRESETS)) {
        const p = TOPOLOGY_PRESETS[key];
        if (
          settings.hubPct === p.hubPct &&
          settings.reciprocityPct === p.reciprocityPct &&
          settings.infiltrationPct === p.infiltrationPct
        ) {
          topologyPresetKey = key;
          break;
        }
      }
    }
    for (const input of ui.topologyPresetInputs) {
      input.checked = input.value === topologyPresetKey;
    }
    ui.hubField.hidden = !showTrustTopology;
    ui.infiltrationField.hidden = !showTrustTopology;
    ui.reciprocityField.hidden = !showTrustTopology;
    ui.arrivalField.hidden = !openMode;
    ui.arrivalRange.hidden = !openMode;
    ui.combineField.hidden = settings.mode !== "combined";
    ui.trustWeightField.hidden = !(
      settings.mode === "combined" && settings.combineMethod === "weighted"
    );
    const presetKey = matchingPreset(settings);
    for (const input of ui.presetInputs) {
      input.checked = input.value === presetKey;
    }
    ui.presetNote.textContent =
      presetKey === "custom"
        ? "Manual seed-policy mix."
        : PRESETS[presetKey].note;
    syncMaturityChrome("explorer", settings);
  }

  // ---------- geometry and rendering ----------

  function makeLayout(count, side) {
    const rng = makeRng(["trust2-layout", side, SEED]);
    const positions = new Array(count);
    for (let i = 0; i < count; i++) positions[i] = { x: rng(), y: rng() };
    return positions;
  }

  function geometryFor(width, height) {
    const settings = state.settings;
    const w = Math.max(1, width);
    const h = Math.max(1, height);
    const pad = Math.max(8, Math.min(16, Math.min(w, h) * 0.025));
    const paneW = Math.max(1, w - pad * 2);
    const totalH = Math.max(1, h - pad * 2);
    const honestH = Math.max(1, totalH * HONEST_PANE_SHARE);
    const sybilH = Math.max(1, totalH - honestH);
    const dividerY = pad + honestH;
    const honestRect = { x: pad, y: pad, w: paneW, h: honestH };
    const sybilRect = { x: pad, y: dividerY, w: paneW, h: sybilH };
    const H = settings ? settings.honest : 0;
    const S = settings ? settings.sybilCount : 0;
    const honestRadius =
      H > 0 ? clamp(0.09 * Math.sqrt((paneW * honestH) / H), 0.85, 8) : 0;
    const sybilRadius =
      S > 0 ? clamp(0.09 * Math.sqrt((paneW * sybilH) / S), 0.6, 7) : 0;
    return {
      w,
      h,
      pad,
      dividerY,
      honestRect,
      sybilRect,
      honestRadius,
      sybilRadius,
    };
  }

  function projectPoint(side, pos, geo) {
    const rect = side === "honest" ? geo.honestRect : geo.sybilRect;
    return { x: rect.x + pos.x * rect.w, y: rect.y + pos.y * rect.h };
  }

  function pointForGlobal(global, geo) {
    const { side, index } = nodeSideIndex(global);
    const pos =
      side === "honest"
        ? state.honestPositions[index]
        : state.sybilPositions[index];
    return projectPoint(side, pos, geo);
  }

  function addCircle(pathCtx, x, y, radius) {
    pathCtx.moveTo(x + radius, y);
    pathCtx.arc(x, y, radius, 0, TAU);
  }

  function edgeGeometry(from, to, u, v, offsetScale) {
    const dx = to.x - from.x;
    const dy = to.y - from.y;
    const dist = Math.hypot(dx, dy);
    if (dist < 0.01) return null;
    const ux = dx / dist;
    const uy = dy / dist;
    const off = (u < v ? 1 : -1) * Math.min(2.2, dist * 0.04) * offsetScale;
    const px = -uy * off;
    const py = ux * off;
    return {
      sx: from.x + px,
      sy: from.y + py,
      ex: to.x + px,
      ey: to.y + py,
      ux,
      uy,
      dist,
      px,
      py,
    };
  }

  function drawArrowHead(x, y, ux, uy, size, color) {
    const baseX = x - ux * size;
    const baseY = y - uy * size;
    const perpX = -uy;
    const perpY = ux;
    const half = size * 0.52;
    ctx.fillStyle = color;
    ctx.beginPath();
    ctx.moveTo(x, y);
    ctx.lineTo(baseX + perpX * half, baseY + perpY * half);
    ctx.lineTo(baseX - perpX * half, baseY - perpY * half);
    ctx.closePath();
    ctx.fill();
  }

  function renderBackgroundEdges(pixelWidth, pixelHeight, width, height, dpr, geo) {
    edgeLayer.width = pixelWidth;
    edgeLayer.height = pixelHeight;
    edgeCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
    edgeCtx.clearRect(0, 0, width, height);
    const graph = state.graph;
    const maxW = Math.max(0.001, graph.maxWeight);
    let honestEdges = [];
    let sybilEdges = [];
    for (let u = 0; u < graph.N; u++) {
      const target = u < graph.H ? honestEdges : sybilEdges;
      for (const e of graph.outList[u]) {
        target.push({ u, v: e.to, w: e.weight });
      }
    }
    const sampleEdges = (list, cap) => {
      if (list.length <= cap) return list;
      const step = list.length / cap;
      const sampled = [];
      for (let i = 0; i < cap; i++) sampled.push(list[Math.floor(i * step)]);
      return sampled;
    };
    const halfCap = Math.floor(MAX_BG_EDGES / 2);
    const edges = [
      ...sampleEdges(honestEdges, halfCap),
      ...sampleEdges(sybilEdges, MAX_BG_EDGES - halfCap),
    ];
    const honestPaths = [];
    const sybilPaths = [];
    for (const e of edges) {
      const from = pointForGlobal(e.u, geo);
      const to = pointForGlobal(e.v, geo);
      const g = edgeGeometry(from, to, e.u, e.v, 1);
      if (!g) continue;
      const item = { ...g, w: e.w };
      if (e.u < graph.H) honestPaths.push(item);
      else sybilPaths.push(item);
    }
    const drawGroup = (items, stroke, alphaBase) => {
      edgeCtx.strokeStyle = stroke;
      edgeCtx.fillStyle = stroke;
      edgeCtx.lineCap = "round";
      for (let pass = 0; pass < 2; pass++) {
        for (const it of items) {
          const strength = clamp(it.w / maxW, 0, 1);
          if (pass === 0) {
            edgeCtx.globalAlpha = alphaBase * (0.35 + 0.65 * strength);
            edgeCtx.lineWidth = 0.45 + 0.85 * strength;
            edgeCtx.beginPath();
            edgeCtx.moveTo(it.sx, it.sy);
            edgeCtx.lineTo(it.ex, it.ey);
            edgeCtx.stroke();
          } else {
            edgeCtx.globalAlpha = alphaBase * (0.5 + 0.5 * strength);
            const head = 3.4 + 2.2 * strength;
            const tipX = it.ex;
            const tipY = it.ey;
            const baseX = tipX - it.ux * head;
            const baseY = tipY - it.uy * head;
            const perpX = -it.uy * head * 0.5;
            const perpY = it.ux * head * 0.5;
            edgeCtx.beginPath();
            edgeCtx.moveTo(tipX, tipY);
            edgeCtx.lineTo(baseX + perpX, baseY + perpY);
            edgeCtx.lineTo(baseX - perpX, baseY - perpY);
            edgeCtx.closePath();
            edgeCtx.fill();
          }
        }
      }
      edgeCtx.globalAlpha = 1;
    };
    drawGroup(honestPaths, HONEST_TRUST_COLOR, 0.14);
    drawGroup(sybilPaths, SYBIL_TRUST_COLOR, 0.12);
  }

  function drawSelectedNodeEdges(global, geo) {
    const graph = state.graph;
    const from = pointForGlobal(global, geo);
    const sourceHonest = global < graph.H;
    const color = sourceHonest ? HONEST_TRUST_COLOR : SYBIL_TRUST_COLOR;
    const edges = graph.outList[global];
    const maxW = Math.max(0.001, ...edges.map((e) => e.weight));
    for (const e of edges) {
      const to = pointForGlobal(e.to, geo);
      const g = edgeGeometry(from, to, global, e.to, 1.6);
      if (!g) continue;
      const strength = clamp(e.weight / maxW, 0, 1);
      ctx.save();
      ctx.globalAlpha = 0.35 + 0.6 * strength;
      ctx.strokeStyle = color;
      ctx.lineWidth = 0.9 + 1.7 * strength;
      ctx.lineCap = "round";
      ctx.beginPath();
      ctx.moveTo(g.sx, g.sy);
      ctx.lineTo(g.ex, g.ey);
      ctx.stroke();
      const head = 4.2 + 2.4 * strength;
      drawArrowHead(g.ex, g.ey, g.ux, g.uy, head, color);
      ctx.restore();
    }
  }

  function eigenTrustNodeAlpha(weight) {
    if (!(weight > 0)) return 0.07;
    return 0.1 + 0.9 * Math.sqrt(Math.min(1, weight));
  }

  function drawSideNodes(side, geo, weights) {
    const settings = state.settings;
    const count = side === "honest" ? settings.honest : settings.sybilCount;
    if (count === 0) return;
    const positions =
      side === "honest" ? state.honestPositions : state.sybilPositions;
    const radius = side === "honest" ? geo.honestRadius : geo.sybilRadius;
    const color = side === "honest" ? HONEST_COLOR : SYBIL_COLOR;
    const offset = side === "honest" ? 0 : settings.honest;
    const bins = new Map();
    for (let i = 0; i < count; i++) {
      const alpha =
        Math.round(eigenTrustNodeAlpha(weights[offset + i]) * 50) / 50;
      let points = bins.get(alpha);
      if (!points) {
        points = [];
        bins.set(alpha, points);
      }
      const p = projectPoint(side, positions[i], geo);
      points.push(p.x, p.y);
    }
    ctx.save();
    ctx.fillStyle = color;
    for (const [alpha, points] of bins) {
      ctx.globalAlpha = alpha;
      ctx.beginPath();
      for (let k = 0; k < points.length; k += 2) {
        addCircle(ctx, points[k], points[k + 1], radius);
      }
      ctx.fill();
    }
    ctx.restore();
  }

  function drawSeedRings(seeds, geo) {
    const settings = state.settings;
    const radius = geo.honestRadius;
    for (const seed of seeds) {
      const p = pointForGlobal(seed, geo);
      const r =
        (seed < settings.honest ? geo.honestRadius : geo.sybilRadius) + 3.2;
      ctx.save();
      ctx.setLineDash([3, 2]);
      ctx.beginPath();
      ctx.arc(p.x, p.y, r, 0, TAU);
      ctx.strokeStyle = SEED_COLOR;
      ctx.lineWidth = 1.5;
      ctx.stroke();
      ctx.restore();
      void radius;
    }
  }

  function drawLabelsFor(globals, geo) {
    ctx.save();
    ctx.font = '600 10px ui-monospace, "SFMono-Regular", Menlo, monospace';
    ctx.textAlign = "center";
    ctx.textBaseline = "bottom";
    const seen = new Set();
    for (const g of globals) {
      if (seen.has(g)) continue;
      seen.add(g);
      const p = pointForGlobal(g, geo);
      const r =
        (g < state.settings.honest ? geo.honestRadius : geo.sybilRadius) + 5;
      const label = nodeLabel(g);
      ctx.lineWidth = 3;
      ctx.strokeStyle = "rgba(251, 250, 247, 0.92)";
      ctx.strokeText(label, p.x, p.y - r);
      ctx.fillStyle = g < state.settings.honest ? "#2d5f8b" : "#b42323";
      ctx.fillText(label, p.x, p.y - r);
    }
    ctx.restore();
  }

  function drawSelectionOverlay(selected, geo) {
    const global = globalIndex(selected.side, selected.index);
    const pos = pointForGlobal(global, geo);
    const radius =
      selected.side === "honest" ? geo.honestRadius : geo.sybilRadius;
    const halo = Math.max(radius + 4.5, 6);
    ctx.beginPath();
    ctx.arc(pos.x, pos.y, halo, 0, TAU);
    ctx.strokeStyle = "rgba(251, 250, 247, 0.92)";
    ctx.lineWidth = 5;
    ctx.stroke();
    ctx.strokeStyle = INK;
    ctx.lineWidth = 1.8;
    ctx.stroke();
  }

  // ---------- seed + observation lab canvas (force layout, curved links) ----------

  function seedScoreWeights() {
    const selected = state.selected;
    if (selected) {
      const global = globalIndex(selected.side, selected.index);
      return weightsForNode(global).weights;
    }
    return averageHonestWeights();
  }

  function seedGeometryFor(width, height) {
    const w = Math.max(1, width);
    const h = Math.max(1, height);
    const pad = Math.max(12, Math.min(34, Math.min(w, h) * 0.045));
    return {
      w,
      h,
      pad,
      plotRect: {
        x: pad,
        y: pad,
        w: Math.max(1, w - pad * 2),
        h: Math.max(1, h - pad * 2),
      },
    };
  }

  function seedPointForGlobal(global, geo) {
    const H = state.settings.honest;
    const pos =
      global < H
        ? state.honestPositions[global]
        : state.sybilPositions[global - H];
    return {
      x: geo.plotRect.x + pos.x * geo.plotRect.w,
      y: geo.plotRect.y + pos.y * geo.plotRect.h,
    };
  }

  function seedNodeBaseRadius(geo) {
    const count = Math.max(1, state.graph.N);
    const area = Math.max(1, geo.plotRect.w * geo.plotRect.h);
    return clamp(0.155 * Math.sqrt(area / count), 1.1, 18);
  }

  function computeSeedRadii(geo, weights) {
    const graph = state.graph;
    const H = graph.H;
    const S = graph.S;
    const N = graph.N;
    let maxWeight = 0;
    for (let j = 0; j < N; j++) {
      if (weights[j] > maxWeight) maxWeight = weights[j];
    }
    if (!(maxWeight > 0)) maxWeight = 1;
    const base = seedNodeBaseRadius(geo);
    const honest = new Float32Array(H);
    const sybil = new Float32Array(S);
    for (let i = 0; i < H; i++) {
      const share = clamp(weights[i] / maxWeight, 0, 1);
      honest[i] = base * (0.45 + 1.25 * Math.sqrt(share));
    }
    for (let i = 0; i < S; i++) {
      const share = clamp(weights[H + i] / maxWeight, 0, 1);
      sybil[i] = base * (0.45 + 1.25 * Math.sqrt(share));
    }
    return { honest, sybil, maxWeight, base };
  }

  function computeExplorerRadii(geo, weights) {
    const graph = state.graph;
    const H = graph.H;
    const S = graph.S;
    const N = graph.N;
    let maxWeight = 0;
    for (let j = 0; j < N; j++) {
      if (weights[j] > maxWeight) maxWeight = weights[j];
    }
    if (!(maxWeight > 0)) maxWeight = 1;
    const area = Math.max(1, geo.plotRect.w * geo.plotRect.h);
    const base = clamp(0.2 * Math.sqrt(area / Math.max(1, N)), 1.8, 16);
    const honest = new Float32Array(H);
    const sybil = new Float32Array(S);
    for (let i = 0; i < H; i++) {
      const share = clamp(weights[i] / maxWeight, 0, 1);
      honest[i] = base * (0.38 + 1.45 * Math.sqrt(share));
    }
    for (let i = 0; i < S; i++) {
      const share = clamp(weights[H + i] / maxWeight, 0, 1);
      sybil[i] = base * (0.38 + 1.45 * Math.sqrt(share));
    }
    return { honest, sybil, maxWeight, base };
  }

  function syncRadiiForCanvas(geo, weights, advance) {
    const target =
      state.view === "explorer"
        ? computeExplorerRadii(geo, weights)
        : computeSeedRadii(geo, weights);
    const sim = state.seedSim;
    const animatable =
      !sim.reducedMotion &&
      state.graph &&
      state.graph.N <= SEED_FORCE_MAX_TOTAL;
    let radii = sim.radii;
    const invalid =
      !radii ||
      !radii.honest ||
      !radii.sybil ||
      radii.view !== state.view ||
      radii.honest.length !== target.honest.length ||
      radii.sybil.length !== target.sybil.length;
    if (!animatable) {
      if (invalid) {
        radii = {
          view: state.view,
          honest: target.honest.slice(),
          sybil: target.sybil.slice(),
          maxWeight: target.maxWeight,
          base: target.base,
        };
        sim.radii = radii;
      } else {
        radii.honest.set(target.honest);
        radii.sybil.set(target.sybil);
        radii.maxWeight = target.maxWeight;
        radii.base = target.base;
      }
      return { radii, settled: true };
    }
    if (invalid) {
      radii = {
        view: state.view,
        honest: target.honest.slice(),
        sybil: target.sybil.slice(),
        maxWeight: target.maxWeight,
        base: target.base,
      };
      sim.radii = radii;
      return { radii, settled: true };
    }
    if (!advance) return { radii, settled: false };
    let settled = true;
    const ease = (cur, want) => {
      for (let i = 0; i < want.length; i++) {
        const diff = want[i] - cur[i];
        if (Math.abs(diff) <= 0.04) {
          if (cur[i] !== want[i]) cur[i] = want[i];
          continue;
        }
        const next = cur[i] + diff * 0.18;
        if (Math.abs(want[i] - next) <= 0.04) {
          cur[i] = want[i];
        } else {
          cur[i] = next;
          settled = false;
        }
      }
    };
    ease(radii.honest, target.honest);
    ease(radii.sybil, target.sybil);
    radii.maxWeight = target.maxWeight;
    radii.base = target.base;
    return { radii, settled };
  }

  function seedRadiusForGlobal(global, radii) {
    const H = state.settings.honest;
    return global < H ? radii.honest[global] : radii.sybil[global - H];
  }

  function seedRenderInfo() {
    if (
      state.seedRenderCache &&
      state.seedRenderCache.graphVersion === state.graphVersion
    ) {
      return state.seedRenderCache;
    }
    const graph = state.graph;
    const H = graph.H;
    const N = graph.N;
    let maxShare = 0;
    const raw = { honest: [], sybil: [] };
    const forceLinks = [];
    const explorerLinks = [];
    const pairSeen = new Set();
    const buildLinks = N <= SEED_FORCE_MAX_TOTAL;
    for (let u = 0; u < N; u++) {
      const sum = graph.outSum[u];
      if (!(sum > 0)) continue;
      const sourceSide = u < H ? "honest" : "sybil";
      const list = raw[sourceSide];
      for (const e of graph.outList[u]) {
        const share = e.weight / sum;
        if (share > maxShare) maxShare = share;
        list.push({ u, v: e.to, share, weight: e.weight });
        if (buildLinks) {
          const a = Math.min(u, e.to);
          const b = Math.max(u, e.to);
          const keyPair = a * 100000 + b;
          if (!pairSeen.has(keyPair)) {
            pairSeen.add(keyPair);
            forceLinks.push([a, b]);
          }
          explorerLinks.push({ a: u, b: e.to, weight: e.weight });
        }
      }
    }
    if (!(maxShare > 0)) maxShare = 1;
    const prepare = (items) => {
      let chosen = items;
      if (items.length > SEED_BG_EDGE_CAP_PER_SIDE) {
        const step = items.length / SEED_BG_EDGE_CAP_PER_SIDE;
        chosen = [];
        for (let i = 0; i < SEED_BG_EDGE_CAP_PER_SIDE; i++) {
          chosen.push(items[Math.floor(i * step)]);
        }
      }
      return chosen.map((item) => ({
        u: item.u,
        v: item.v,
        share: item.share,
        weight: item.weight,
        strength: clamp(item.share / maxShare, 0, 1),
      }));
    };
    const info = {
      graphVersion: state.graphVersion,
      maxShare,
      honest: prepare(raw.honest),
      sybil: prepare(raw.sybil),
      forceLinks,
      explorerLinks,
    };
    state.seedRenderCache = info;
    return info;
  }

  function seedPreTrustInfo() {
    if (
      state.seedPreTrustCache &&
      state.seedPreTrustCache.graphVersion === state.graphVersion
    ) {
      return state.seedPreTrustCache;
    }
    const graph = state.graph;
    const N = graph.N;
    let maxShare = 0;
    const raw = [];
    for (let u = 0; u < N; u++) {
      const seeds = state.nodeSeeds[u] || [];
      if (seeds.length === 0) continue;
      const share = 1 / seeds.length;
      if (share > maxShare) maxShare = share;
      for (const v of seeds) raw.push({ u, v, share });
    }
    if (!(maxShare > 0)) maxShare = 1;
    const info = {
      graphVersion: state.graphVersion,
      maxShare,
      edges: raw.map((item) => ({
        u: item.u,
        v: item.v,
        strength: clamp(item.share / maxShare, 0, 1),
      })),
    };
    state.seedPreTrustCache = info;
    return info;
  }

  function curveGeometry(from, to, rFrom, rTo) {
    const dx = to.x - from.x;
    const dy = to.y - from.y;
    const dist = Math.hypot(dx, dy);
    if (dist < 0.01) return null;
    const bend = Math.min(34, dist * 0.16);
    const mx = (from.x + to.x) / 2 - (dy / dist) * bend;
    const my = (from.y + to.y) / 2 + (dx / dist) * bend;
    let sx = mx - from.x;
    let sy = my - from.y;
    let sl = Math.hypot(sx, sy);
    if (sl < 0.001) {
      sx = dx;
      sy = dy;
      sl = dist;
    }
    let ex = to.x - mx;
    let ey = to.y - my;
    let el = Math.hypot(ex, ey);
    if (el < 0.001) {
      ex = dx;
      ey = dy;
      el = dist;
    }
    return {
      x1: from.x + (sx / sl) * (rFrom + 2),
      y1: from.y + (sy / sl) * (rFrom + 2),
      cx: mx,
      cy: my,
      x2: to.x - (ex / el) * (rTo + 4),
      y2: to.y - (ey / el) * (rTo + 4),
      ux: ex / el,
      uy: ey / el,
      dist,
    };
  }

  function strokeCurve(g) {
    ctx.beginPath();
    ctx.moveTo(g.x1, g.y1);
    ctx.quadraticCurveTo(g.cx, g.cy, g.x2, g.y2);
    ctx.stroke();
  }

  function fillCurvedArrow(g, size) {
    const tipX = g.x2 + g.ux * 1.4;
    const tipY = g.y2 + g.uy * 1.4;
    const baseX = tipX - g.ux * size;
    const baseY = tipY - g.uy * size;
    const half = size * 0.52;
    const px = -g.uy * half;
    const py = g.ux * half;
    ctx.beginPath();
    ctx.moveTo(tipX, tipY);
    ctx.lineTo(baseX + px, baseY + py);
    ctx.lineTo(baseX - px, baseY - py);
    ctx.closePath();
    ctx.fill();
  }

  function ensureSeedBuffer(count) {
    const sim = state.seedSim;
    const buf = sim.buffer;
    if (!buf || buf.cap < count) {
      const cap = Math.max(count, 64);
      sim.buffer = {
        cap,
        x: new Float64Array(cap),
        y: new Float64Array(cap),
        vx: new Float64Array(cap),
        vy: new Float64Array(cap),
      };
    }
    return sim.buffer;
  }

  function stepSeedForce(geo, radii) {
    const graph = state.graph;
    const sim = state.seedSim;
    const heat = clamp(sim.heat, 0, 1);
    if (!(heat > 0)) return;
    const N = graph.N;
    if (N <= 1 || N > SEED_FORCE_MAX_TOTAL) return;
    const H = graph.H;
    const plot = geo.plotRect;
    const w = plot.w;
    const h = plot.h;
    const buf = ensureSeedBuffer(N);
    const x = buf.x;
    const y = buf.y;
    const vx = buf.vx;
    const vy = buf.vy;
    for (let i = 0; i < N; i++) {
      const pos =
        i < H ? state.honestPositions[i] : state.sybilPositions[i - H];
      x[i] = plot.x + pos.x * w;
      y[i] = plot.y + pos.y * h;
    }
    const radiusOf = (i) =>
      i < H ? radii.honest[i] : radii.sybil[i - H];
    const dragged = seedDrag ? seedDrag.global : -1;
    const springLength = clamp(
      Math.sqrt((w * h) / Math.max(1, N)) * 1.18,
      22,
      140,
    );
    for (let i = 0; i < N; i++) {
      const ra = radiusOf(i);
      for (let j = i + 1; j < N; j++) {
        let dx = x[i] - x[j];
        let dy = y[i] - y[j];
        let d2 = dx * dx + dy * dy;
        if (d2 < 0.01) {
          const angle = (i * 12.9898 + j * 78.233) * 0.017;
          dx = Math.cos(angle) * 0.5;
          dy = Math.sin(angle) * 0.5;
          d2 = 0.25;
        }
        const minD = ra + radiusOf(j) + 5;
        const d = Math.sqrt(d2);
        const f =
          ((springLength * springLength * 0.22 + minD * minD * 1.5) / d2) *
          0.55;
        const fx = (dx / d) * f;
        const fy = (dy / d) * f;
        vx[i] += fx;
        vy[i] += fy;
        vx[j] -= fx;
        vy[j] -= fy;
      }
    }
    const info = seedRenderInfo();
    for (const [a, b] of info.forceLinks) {
      const dx = x[b] - x[a];
      const dy = y[b] - y[a];
      const d = Math.hypot(dx, dy) || 1;
      const f = (d - springLength) * 0.022;
      const fx = (dx / d) * f;
      const fy = (dy / d) * f;
      vx[a] += fx;
      vy[a] += fy;
      vx[b] -= fx;
      vy[b] -= fy;
    }
    const cx = plot.x + w * 0.5;
    const cy = plot.y + h * 0.5;
    for (let i = 0; i < N; i++) {
      if (i === dragged) {
        vx[i] = 0;
        vy[i] = 0;
        continue;
      }
      vx[i] += (cx - x[i]) * 0.0009;
      vy[i] += (cy - y[i]) * 0.0012;
      x[i] += clamp(vx[i] * heat, -24, 24);
      y[i] += clamp(vy[i] * heat, -24, 24);
      vx[i] *= 0.55;
      vy[i] *= 0.55;
    }
    // Hard collision relaxation so nodes do not pile on top of each other.
    for (let i = 0; i < N; i++) {
      const ri = radiusOf(i);
      for (let j = i + 1; j < N; j++) {
        const minD = ri + radiusOf(j) + 3;
        let dx = x[i] - x[j];
        let dy = y[i] - y[j];
        let d2 = dx * dx + dy * dy;
        if (d2 >= minD * minD) continue;
        let d = Math.sqrt(d2);
        if (d < 0.001) {
          const angle = (i * 12.9898 + j * 78.233) * 0.017;
          dx = Math.cos(angle);
          dy = Math.sin(angle);
          d = 1;
        }
        const gap = minD - d;
        const ux = dx / d;
        const uy = dy / d;
        if (i === dragged) {
          x[j] -= ux * gap;
          y[j] -= uy * gap;
        } else if (j === dragged) {
          x[i] += ux * gap;
          y[i] += uy * gap;
        } else {
          const push = gap * 0.5;
          x[i] += ux * push;
          y[i] += uy * push;
          x[j] -= ux * push;
          y[j] -= uy * push;
        }
      }
    }
    for (let i = 0; i < N; i++) {
      if (i === dragged) continue;
      const margin = radiusOf(i) + 3;
      const minX = plot.x + margin;
      const maxX = Math.max(minX, plot.x + w - margin);
      const minY = plot.y + margin;
      const maxY = Math.max(minY, plot.y + h - margin);
      x[i] = clamp(x[i], minX, maxX);
      y[i] = clamp(y[i], minY, maxY);
      const pos =
        i < H ? state.honestPositions[i] : state.sybilPositions[i - H];
      pos.x = clamp((x[i] - plot.x) / w, 0, 1);
      pos.y = clamp((y[i] - plot.y) / h, 0, 1);
    }
    sim.heat *= 0.985;
  }

  function stepExplorerForce(geo, radii, weights) {
    const graph = state.graph;
    const sim = state.seedSim;
    const heat = clamp(sim.heat, 0, 1);
    if (!(heat > 0)) return;
    const N = graph.N;
    if (N <= 1 || N > SEED_FORCE_MAX_TOTAL) return;
    const H = graph.H;
    const plot = geo.plotRect;
    const w = plot.w;
    const h = plot.h;
    const buf = ensureSeedBuffer(N);
    const x = buf.x;
    const y = buf.y;
    const vx = buf.vx;
    const vy = buf.vy;
    for (let i = 0; i < N; i++) {
      const pos =
        i < H ? state.honestPositions[i] : state.sybilPositions[i - H];
      x[i] = plot.x + pos.x * w;
      y[i] = plot.y + pos.y * h;
    }
    const radiusOf = (i) =>
      i < H ? radii.honest[i] : radii.sybil[i - H];
    const dragged = seedDrag ? seedDrag.global : -1;
    let maxWeight = 0;
    for (let i = 0; i < N; i++) {
      if (weights[i] > maxWeight) maxWeight = weights[i];
    }
    if (!(maxWeight > 0)) maxWeight = 1;
    const springLength = clamp(Math.min(w, h) / 5, 90, 190);

    // Long-range repulsion + radius-based collision spacing.
    for (let i = 0; i < N; i++) {
      const ra = radiusOf(i);
      for (let j = i + 1; j < N; j++) {
        let dx = x[i] - x[j];
        let dy = y[i] - y[j];
        let d2 = dx * dx + dy * dy;
        if (d2 < 0.01) {
          const angle = (i * 12.9898 + j * 78.233) * 0.017;
          dx = Math.cos(angle) * 0.5;
          dy = Math.sin(angle) * 0.5;
          d2 = 0.25;
        }
        const minD = ra + radiusOf(j) + 10;
        const d = Math.sqrt(d2);
        const force =
          ((springLength * springLength * 0.25 + minD * minD * 2) / d2) *
          0.55;
        const fx = (dx / d) * force;
        const fy = (dy / d) * force;
        vx[i] += fx;
        vy[i] += fy;
        vx[j] -= fx;
        vy[j] -= fy;
      }
    }

    // Trust-edge springs (each directed trust edge contributes).
    const info = seedRenderInfo();
    for (const edge of info.explorerLinks || []) {
      const a = edge.a;
      const b = edge.b;
      const dx = x[b] - x[a];
      const dy = y[b] - y[a];
      const d = Math.hypot(dx, dy) || 1;
      const f = (d - springLength) * 0.035;
      const fx = (dx / d) * f;
      const fy = (dy / d) * f;
      vx[a] += fx;
      vy[a] += fy;
      vx[b] -= fx;
      vy[b] -= fy;
    }

    // Center gravity, mildly stronger for high-trust nodes.
    const cx = plot.x + w * 0.5;
    const cy = plot.y + h * 0.5;
    for (let i = 0; i < N; i++) {
      if (i === dragged) {
        vx[i] = 0;
        vy[i] = 0;
        continue;
      }
      const root = Math.sqrt(clamp(weights[i] / maxWeight, 0, 1));
      const gx = 0.009 + 0.004 * root;
      const gy = 0.011 + 0.006 * root;
      vx[i] += (cx - x[i]) * gx;
      vy[i] += (cy - y[i]) * gy;
      x[i] += clamp(vx[i] * heat, -30, 30);
      y[i] += clamp(vy[i] * heat, -30, 30);
      vx[i] *= 0.55;
      vy[i] *= 0.55;
    }

    // Hard collision relaxation so nodes do not overlap visually.
    for (let i = 0; i < N; i++) {
      const ri = radiusOf(i);
      for (let j = i + 1; j < N; j++) {
        const minD = ri + radiusOf(j) + 2;
        let dx = x[i] - x[j];
        let dy = y[i] - y[j];
        let d2 = dx * dx + dy * dy;
        if (d2 >= minD * minD) continue;
        let d = Math.sqrt(d2);
        if (d < 0.001) {
          const angle = (i * 12.9898 + j * 78.233) * 0.017;
          dx = Math.cos(angle);
          dy = Math.sin(angle);
          d = 1;
        }
        const gap = minD - d;
        const ux = dx / d;
        const uy = dy / d;
        if (i === dragged) {
          x[j] -= ux * gap;
          y[j] -= uy * gap;
        } else if (j === dragged) {
          x[i] += ux * gap;
          y[i] += uy * gap;
        } else {
          const push = gap * 0.5;
          x[i] += ux * push;
          y[i] += uy * push;
          x[j] -= ux * push;
          y[j] -= uy * push;
        }
      }
    }
    for (let i = 0; i < N; i++) {
      if (i === dragged) continue;
      const margin = radiusOf(i) + 3;
      const minX = plot.x + margin;
      const maxX = Math.max(minX, plot.x + w - margin);
      const minY = plot.y + margin;
      const maxY = Math.max(minY, plot.y + h - margin);
      x[i] = clamp(x[i], minX, maxX);
      y[i] = clamp(y[i], minY, maxY);
      const pos =
        i < H ? state.honestPositions[i] : state.sybilPositions[i - H];
      pos.x = clamp((x[i] - plot.x) / w, 0, 1);
      pos.y = clamp((y[i] - plot.y) / h, 0, 1);
    }
    sim.heat *= 0.985;
  }

  function seedForceAnyEligible() {
    const settings = state.settings;
    if (!settings || !state.graph || state.graph.N > SEED_FORCE_MAX_TOTAL) {
      return false;
    }
    return state.graph.N > 1;
  }

  function wakeSeedAnimation() {
    const sim = state.seedSim;
    if (!state.settings) return;
    if (sim.reducedMotion || !seedForceAnyEligible()) return;
    if (sim.frame) return;
    sim.frame = requestAnimationFrame(tickSeeds);
  }

  function stopSeedAnimation() {
    const sim = state.seedSim;
    if (sim.frame) {
      cancelAnimationFrame(sim.frame);
      sim.frame = 0;
    }
  }

  function prepareSeedsCanvas() {
    if (!state.settings) return null;
    const rect = ui.canvas.getBoundingClientRect();
    const width = Math.max(1, rect.width);
    const height = Math.max(1, rect.height);
    const dpr = Math.min(window.devicePixelRatio || 1, 2.5);
    const pixelWidth = Math.max(1, Math.round(width * dpr));
    const pixelHeight = Math.max(1, Math.round(height * dpr));
    if (ui.canvas.width !== pixelWidth || ui.canvas.height !== pixelHeight) {
      ui.canvas.width = pixelWidth;
      ui.canvas.height = pixelHeight;
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, width, height);
    const geo = seedGeometryFor(width, height);
    return { width, height, dpr, pixelWidth, pixelHeight, geo };
  }

  function drawSeedNodes(geo, weights, radii) {
    const settings = state.settings;
    for (const side of ["honest", "sybil"]) {
      const count = side === "honest" ? settings.honest : settings.sybilCount;
      if (count <= 0) continue;
      const positions =
        side === "honest" ? state.honestPositions : state.sybilPositions;
      const sideRadii = side === "honest" ? radii.honest : radii.sybil;
      const offset = side === "honest" ? 0 : settings.honest;
      ctx.fillStyle = side === "honest" ? HONEST_COLOR : SYBIL_COLOR;
      for (let i = 0; i < count; i++) {
        const p = seedPointForGlobal(offset + i, geo);
        ctx.globalAlpha = eigenTrustNodeAlpha(weights[offset + i]);
        ctx.beginPath();
        ctx.arc(p.x, p.y, sideRadii[i], 0, TAU);
        ctx.fill();
      }
      ctx.globalAlpha = 1;
    }
  }

  function drawSeedRingsVariable(seeds, geo, radii) {
    if (!seeds.length) return;
    const seen = new Set();
    const list = seeds.length > 200 ? seeds.slice(0, 200) : seeds;
    ctx.save();
    ctx.setLineDash([3, 2]);
    ctx.strokeStyle = SEED_COLOR;
    ctx.lineWidth = 1.6;
    for (const seed of list) {
      if (seen.has(seed)) continue;
      seen.add(seed);
      const p = seedPointForGlobal(seed, geo);
      const r = seedRadiusForGlobal(seed, radii) + 3.4;
      ctx.beginPath();
      ctx.arc(p.x, p.y, r, 0, TAU);
      ctx.stroke();
    }
    ctx.restore();
  }

  function drawSeedLabels(globals, geo, radii) {
    ctx.save();
    ctx.font = '600 10px ui-monospace, "SFMono-Regular", Menlo, monospace';
    ctx.textAlign = "center";
    ctx.textBaseline = "bottom";
    const H = state.settings.honest;
    const seen = new Set();
    for (const g of globals) {
      if (seen.has(g)) continue;
      seen.add(g);
      const p = seedPointForGlobal(g, geo);
      const r = seedRadiusForGlobal(g, radii) + 4;
      const label = nodeLabel(g);
      ctx.lineWidth = 3;
      ctx.strokeStyle = "rgba(251, 250, 247, 0.92)";
      ctx.strokeText(label, p.x, p.y - r);
      ctx.fillStyle = g < H ? "#2d5f8b" : "#b42323";
      ctx.fillText(label, p.x, p.y - r);
    }
    ctx.restore();
  }

  function drawSeedSelectionOverlay(selected, geo, radii) {
    const global = globalIndex(selected.side, selected.index);
    const pos = seedPointForGlobal(global, geo);
    const radius = seedRadiusForGlobal(global, radii);
    const halo = Math.max(radius + 4.5, 6);
    ctx.beginPath();
    ctx.arc(pos.x, pos.y, halo, 0, TAU);
    ctx.strokeStyle = "rgba(251, 250, 247, 0.92)";
    ctx.lineWidth = 5;
    ctx.stroke();
    ctx.strokeStyle = INK;
    ctx.lineWidth = 1.8;
    ctx.stroke();
  }

  function drawSeedSelectedEdges(global, geo, radii, edgeInfo, view) {
    let edges;
    let color;
    if (view === "seed") {
      const seeds = state.nodeSeeds[global] || [];
      if (seeds.length === 0) return;
      const share = 1 / seeds.length;
      edges = seeds.map((to) => ({ to, share }));
      color = SEED_COLOR;
    } else {
      const graph = state.graph;
      const sum = graph.outSum[global] || 1;
      edges = (graph.outList[global] || []).map((e) => ({
        to: e.to,
        share: e.weight / sum,
      }));
      color = global < graph.H ? HONEST_TRUST_COLOR : SYBIL_TRUST_COLOR;
    }
    if (edges.length === 0) return;
    const from = seedPointForGlobal(global, geo);
    const rFrom = seedRadiusForGlobal(global, radii);
    ctx.save();
    ctx.lineCap = "round";
    ctx.strokeStyle = color;
    ctx.fillStyle = color;
    for (const e of edges) {
      const strength = clamp(e.share / edgeInfo.maxShare, 0, 1);
      const to = seedPointForGlobal(e.to, geo);
      const rTo = seedRadiusForGlobal(e.to, radii);
      const g = curveGeometry(from, to, rFrom, rTo);
      if (!g) continue;
      ctx.globalAlpha = 0.55 + 0.35 * strength;
      ctx.lineWidth = 1.05 + 2.0 * strength;
      strokeCurve(g);
      ctx.globalAlpha = 0.68 + 0.25 * strength;
      fillCurvedArrow(g, 4.2 + 2.0 * strength);
    }
    ctx.restore();
  }

  function explorerIncidentEdges(global) {
    const key = `${state.graphVersion}:${global}`;
    if (
      state.explorerIncidentCache &&
      state.explorerIncidentCache.key === key
    ) {
      return state.explorerIncidentCache.edges;
    }
    const graph = state.graph;
    const edges = [];
    for (let u = 0; u < graph.N; u++) {
      for (const e of graph.outList[u]) {
        if (u === global || e.to === global) {
          edges.push({ from: u, to: e.to, weight: e.weight });
        }
      }
    }
    state.explorerIncidentCache = { key, edges };
    return edges;
  }

  function drawExplorerIncidentEdges(global, geo, radii, maxW) {
    const graph = state.graph;
    const H = graph.H;
    const incident = explorerIncidentEdges(global);
    if (incident.length === 0) return;
    const from = seedPointForGlobal(global, geo);
    const rFrom = seedRadiusForGlobal(global, radii);
    ctx.save();
    ctx.lineCap = "round";
    // Draw incoming first, then outgoing, so focused trust edges read clearly.
    for (let pass = 0; pass < 2; pass++) {
      for (const e of incident) {
        const outgoing = e.from === global;
        if ((pass === 0) === outgoing) continue;
        const a = outgoing ? from : seedPointForGlobal(e.from, geo);
        const b = outgoing ? seedPointForGlobal(e.to, geo) : from;
        const ra = outgoing ? rFrom : seedRadiusForGlobal(e.from, radii);
        const rb = outgoing ? seedRadiusForGlobal(e.to, radii) : rFrom;
        const g = curveGeometry(a, b, ra, rb);
        if (!g) continue;
        const strength = clamp(e.weight / maxW, 0, 1);
        const color = e.from < H ? HONEST_TRUST_COLOR : SYBIL_TRUST_COLOR;
        ctx.strokeStyle = color;
        ctx.fillStyle = color;
        ctx.globalAlpha = outgoing
          ? 0.68 + 0.3 * strength
          : 0.5 + 0.3 * strength;
        ctx.lineWidth = outgoing
          ? 1.0 + 1.6 * strength
          : 0.8 + 1.2 * strength;
        strokeCurve(g);
        ctx.globalAlpha = outgoing
          ? 0.78 + 0.22 * strength
          : 0.58 + 0.25 * strength;
        fillCurvedArrow(g, outgoing ? 4.8 + 2.4 * strength : 4.2 + 1.9 * strength);
      }
    }
    ctx.restore();
  }

  function drawHoverOverlay(global, geo, radii) {
    const pos = seedPointForGlobal(global, geo);
    const radius = seedRadiusForGlobal(global, radii);
    ctx.beginPath();
    ctx.arc(pos.x, pos.y, Math.max(radius + 4, 6), 0, TAU);
    ctx.strokeStyle = INK;
    ctx.lineWidth = 1.4;
    ctx.stroke();
  }

  // Explorer nodes are opaque discs (so edges never show through them) with
  // opacity and size both tracking the current EigenTrust score view.
  function drawExplorerNodes(geo, weights, radii) {
    const settings = state.settings;
    const graph = state.graph;
    let maxWeight = 0;
    for (let j = 0; j < graph.N; j++) {
      if (weights[j] > maxWeight) maxWeight = weights[j];
    }
    if (!(maxWeight > 0)) maxWeight = 1;
    const sides = [
      {
        count: settings.honest,
        offset: 0,
        color: "#2d5f8b",
        radius: radii.honest,
      },
      {
        count: settings.sybilCount,
        offset: settings.honest,
        color: "#b42323",
        radius: radii.sybil,
      },
    ];
    for (const side of sides) {
      for (let i = 0; i < side.count; i++) {
        const global = side.offset + i;
        const p = seedPointForGlobal(global, geo);
        const r = side.radius[i];
        const share = clamp(weights[global] / maxWeight, 0, 1);
        const alpha = 0.18 + 0.82 * Math.sqrt(share);
        ctx.beginPath();
        ctx.arc(p.x, p.y, r, 0, TAU);
        ctx.fillStyle = NODE_SURFACE;
        ctx.fill();
        ctx.globalAlpha = alpha;
        ctx.fillStyle = side.color;
        ctx.fill();
        ctx.globalAlpha = 1;
      }
    }
  }

  function drawExplorerLabel(text, x, y, global, emphasis) {
    const H = state.settings.honest;
    ctx.lineWidth = 3.5;
    ctx.lineJoin = "round";
    ctx.strokeStyle = "rgba(251, 250, 247, 0.94)";
    ctx.strokeText(text, x, y);
    ctx.fillStyle =
      emphasis > 0 ? INK : global < H ? "#2d5f8b" : "#b42323";
    ctx.fillText(text, x, y);
  }

  function drawExplorerLabels(geo, weights, radii, selectedGlobal, hoverGlobal) {
    const graph = state.graph;
    const N = graph.N;
    const order = Array.from({ length: N }, (_, i) => i);
    order.sort((a, b) => weights[b] - weights[a] || a - b);
    const limit = geo.w < 560 ? 6 : 11;
    const candidates = [];
    const byGlobal = new Map();
    const push = (global, emphasis) => {
      if (global == null) return;
      const current = byGlobal.get(global);
      if (current) {
        current.emphasis = Math.max(current.emphasis, emphasis);
        return;
      }
      const item = { global, emphasis };
      byGlobal.set(global, item);
      candidates.push(item);
    };
    const selectedSeeds =
      selectedGlobal != null
        ? (state.nodeSeeds[selectedGlobal] || []).slice(0, 40)
        : [];
    if (selectedGlobal != null) push(selectedGlobal, 2);
    // Selected node and its seed labels stay highest priority.
    for (const seed of selectedSeeds) push(seed, 0);
    if (hoverGlobal != null) push(hoverGlobal, 1);
    if (N <= 40) {
      for (const g of order) push(g, 0);
    } else if (selectedGlobal == null) {
      for (let i = 0; i < Math.min(order.length, limit); i++) {
        push(order[i], 0);
      }
    }

    const placed = [];
    const overlaps = (rect) => {
      for (const other of placed) {
        if (
          rect.x < other.x + other.w &&
          rect.x + rect.w > other.x &&
          rect.y < other.y + other.h &&
          rect.y + rect.h > other.y
        ) {
          return true;
        }
      }
      return false;
    };
    ctx.save();
    ctx.textAlign = "left";
    ctx.textBaseline = "top";
    for (const item of candidates) {
      const global = item.global;
      const emphasis = item.emphasis;
      const p = seedPointForGlobal(global, geo);
      const r = seedRadiusForGlobal(global, radii);
      const label = nodeLabel(global);
      ctx.font =
        emphasis === 2
          ? '700 11px ui-monospace, "SFMono-Regular", Menlo, monospace'
          : '600 10.5px ui-monospace, "SFMono-Regular", Menlo, monospace';
      const tw = ctx.measureText(label).width;
      const lh = emphasis === 2 ? 12 : 11;
      const spots = [
        { x: p.x - tw / 2, y: p.y + r + 3 },
        { x: p.x - tw / 2, y: p.y - r - 3 - lh },
      ];
      let spot = null;
      for (const s of spots) {
        if (s.x < 2 || s.y < 2 || s.x + tw > geo.w - 2 || s.y + lh > geo.h - 2) {
          continue;
        }
        const rect = { x: s.x - 2, y: s.y - 1, w: tw + 4, h: lh + 2 };
        if (!overlaps(rect)) {
          spot = { x: s.x, y: s.y, rect };
          break;
        }
      }
      if (!spot) {
        // Always keep the selected / hovered label; skip crowded rank labels.
        if (emphasis === 0) continue;
        const s = spots[0];
        spot = {
          x: s.x,
          y: s.y,
          rect: { x: s.x - 2, y: s.y - 1, w: tw + 4, h: lh + 2 },
        };
      }
      placed.push(spot.rect);
      drawExplorerLabel(label, spot.x, spot.y, global, emphasis);
    }
    ctx.restore();
  }

  // Explorer links are explicit-trust edges (or the selected mode's local-trust
  // edges). They never use the seed lab's observation weights or seed view.
  function renderExplorerCanvas(info, weights, radii) {
    const settings = state.settings;
    const geo = info.geo;
    const width = info.width;
    const height = info.height;
    const selected = state.selected;
    const selectedGlobal = selected
      ? globalIndex(selected.side, selected.index)
      : null;
    const hoverGlobal = state.hoverGlobal;

    const edgeInfo = seedRenderInfo();
    const graph = state.graph;
    const maxW = Math.max(0.001, graph.maxWeight);
    const fade = selected ? 0.34 : 1;
    const groups = [
      { items: edgeInfo.honest, color: HONEST_TRUST_COLOR, base: 0.24 },
      { items: edgeInfo.sybil, color: SYBIL_TRUST_COLOR, base: 0.2 },
    ];
    ctx.save();
    ctx.lineCap = "round";
    for (const group of groups) {
      ctx.strokeStyle = group.color;
      ctx.fillStyle = group.color;
      for (const edge of group.items) {
        if (
          selectedGlobal != null &&
          (edge.u === selectedGlobal || edge.v === selectedGlobal)
        ) {
          continue;
        }
        const from = seedPointForGlobal(edge.u, geo);
        const to = seedPointForGlobal(edge.v, geo);
        const rFrom = seedRadiusForGlobal(edge.u, radii);
        const rTo = seedRadiusForGlobal(edge.v, radii);
        const g = curveGeometry(from, to, rFrom, rTo);
        if (!g) continue;
        const strength = clamp(edge.weight / maxW, 0, 1);
        ctx.globalAlpha = fade * group.base * (0.35 + 0.65 * strength);
        ctx.lineWidth = 0.45 + 0.85 * strength;
        strokeCurve(g);
        ctx.globalAlpha = fade * group.base * (0.5 + 0.5 * strength);
        fillCurvedArrow(g, 3.6 + 2.2 * strength);
      }
    }
    ctx.restore();

    if (selectedGlobal != null) {
      drawExplorerIncidentEdges(selectedGlobal, geo, radii, maxW);
    }
    drawExplorerNodes(geo, weights, radii);
    if (selected) {
      const seeds = state.nodeSeeds[selectedGlobal] || [];
      drawSeedRingsVariable(seeds, geo, radii);
    }
    if (
      hoverGlobal != null &&
      (!selected || selectedGlobal !== hoverGlobal)
    ) {
      drawHoverOverlay(hoverGlobal, geo, radii);
    }
    if (selected) {
      drawSeedSelectionOverlay(selected, geo, radii);
    }
    drawExplorerLabels(geo, weights, radii, selectedGlobal, hoverGlobal);
  }

  function renderSeedsCanvas(info, weights, radii) {
    const settings = state.settings;
    const geo = info.geo;
    const width = info.width;
    const height = info.height;
    const selected = state.selected;
    const selectedGlobal = selected
      ? globalIndex(selected.side, selected.index)
      : null;
    const seedsView = state.view === "seeds";

    if (settings.sybilCount === 0) {
      const centerX = width / 2;
      const centerY = height / 2;
      ctx.save();
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillStyle = "rgba(95, 93, 85, 0.72)";
      ctx.font = '600 12px ui-monospace, "SFMono-Regular", Menlo, monospace';
      if (seedsView) {
        ctx.fillText("No Sybil identities in this run", centerX, centerY);
      } else {
        ctx.fillText("Sybil cluster is empty", centerX, centerY - 8);
        ctx.font = '11px ui-monospace, "SFMono-Regular", Menlo, monospace';
        ctx.fillText("Raise the Sybil multiplier to add nodes", centerX, centerY + 11);
      }
      ctx.restore();
    }

    if (seedsView && state.seedEdgeView === "seed") {
      const seedInfo = seedPreTrustInfo();
      const fade = selected ? 0.34 : 1;
      ctx.save();
      ctx.lineCap = "round";
      ctx.strokeStyle = SEED_COLOR;
      ctx.fillStyle = SEED_COLOR;
      for (const edge of seedInfo.edges) {
        const from = seedPointForGlobal(edge.u, geo);
        const to = seedPointForGlobal(edge.v, geo);
        const rFrom = seedRadiusForGlobal(edge.u, radii);
        const rTo = seedRadiusForGlobal(edge.v, radii);
        const g = curveGeometry(from, to, rFrom, rTo);
        if (!g) continue;
        const strength = edge.strength;
        const alpha = fade * 0.62 * (0.32 + 0.68 * strength);
        ctx.globalAlpha = alpha;
        ctx.lineWidth = 0.65 + 0.95 * strength;
        strokeCurve(g);
        ctx.globalAlpha = alpha * 1.08;
        fillCurvedArrow(g, 3.4 + 1.6 * strength);
      }
      ctx.restore();
      if (selected) {
        drawSeedSelectedEdges(selectedGlobal, geo, radii, seedInfo, "seed");
      }
    } else {
      const edgeInfo = seedRenderInfo();
      const fade = selected ? 0.2 : 1;
      const groups = [
        { items: edgeInfo.honest, color: HONEST_TRUST_COLOR, base: 0.42 },
        { items: edgeInfo.sybil, color: SYBIL_TRUST_COLOR, base: 0.36 },
      ];
      ctx.save();
      ctx.lineCap = "round";
      for (const group of groups) {
        ctx.strokeStyle = group.color;
        for (const edge of group.items) {
          const from = seedPointForGlobal(edge.u, geo);
          const to = seedPointForGlobal(edge.v, geo);
          const rFrom = seedRadiusForGlobal(edge.u, radii);
          const rTo = seedRadiusForGlobal(edge.v, radii);
          const g = curveGeometry(from, to, rFrom, rTo);
          if (!g) continue;
          const strength = edge.strength;
          ctx.globalAlpha = fade * group.base * (0.25 + 0.75 * strength);
          ctx.lineWidth = 0.5 + 0.8 * strength;
          strokeCurve(g);
        }
      }
      ctx.restore();
      if (selected) {
        drawSeedSelectedEdges(
          selectedGlobal,
          geo,
          radii,
          edgeInfo,
          "observed",
        );
      }
    }

    drawSeedNodes(geo, weights, radii);

    if (
      state.hoverGlobal != null &&
      (!selected || selectedGlobal !== state.hoverGlobal)
    ) {
      drawSeedLabels([state.hoverGlobal], geo, radii);
      drawHoverOverlay(state.hoverGlobal, geo, radii);
    }

    if (selected) {
      const seeds = state.nodeSeeds[selectedGlobal] || [];
      drawSeedRingsVariable(seeds, geo, radii);
      drawSeedLabels([selectedGlobal, ...seeds.slice(0, 40)], geo, radii);
      drawSeedSelectionOverlay(selected, geo, radii);
    }
  }

  function drawSeeds() {
    if (!state.settings) return;
    const info = prepareSeedsCanvas();
    if (!info) return;
    const weights = seedScoreWeights();
    const { radii } = syncRadiiForCanvas(info.geo, weights, false);
    state.seedSim.radii = radii;
    renderSeedsCanvas(info, weights, radii);
  }

  function drawExplorerCanvas() {
    if (!state.settings) return;
    const info = prepareSeedsCanvas();
    if (!info) return;
    const weights = seedScoreWeights();
    const { radii } = syncRadiiForCanvas(info.geo, weights, false);
    state.seedSim.radii = radii;
    renderExplorerCanvas(info, weights, radii);
  }

  function tickSeeds() {
    const sim = state.seedSim;
    sim.frame = 0;
    if (!state.settings) return;
    const info = prepareSeedsCanvas();
    if (!info) return;
    const weights = seedScoreWeights();
    const { radii, settled } = syncRadiiForCanvas(info.geo, weights, true);
    sim.radii = radii;
    if (sim.heat > 0.02) {
      if (state.view === "explorer") {
        stepExplorerForce(info.geo, radii, weights);
      } else {
        stepSeedForce(info.geo, radii);
      }
    }
    if (state.view === "seeds") {
      renderSeedsCanvas(info, weights, radii);
    } else {
      renderExplorerCanvas(info, weights, radii);
    }
    if (sim.heat > 0.02 || !settled) {
      sim.frame = requestAnimationFrame(tickSeeds);
    }
  }

  function draw() {
    if (!state.settings) return;
    if (state.view === "seeds") drawSeeds();
    else drawExplorerCanvas();
  }

  // ---------- panels ----------

  function resultForSelected() {
    if (!state.selected) return null;
    const global = globalIndex(state.selected.side, state.selected.index);
    return { global, result: weightsForNode(global) };
  }

  function policySummaryText() {
    const H = state.settings.honest;
    const counts = [0, 0, 0, 0];
    for (let i = 0; i < H; i++) {
      const policy = state.nodePolicies[i];
      const idx = POLICY_ORDER.indexOf(policy);
      if (idx >= 0) counts[idx]++;
    }
    return `Honest nodes: ${counts[0]} protocol-only · ${counts[1]} protocol+extra · ${counts[2]} disjoint · ${counts[3]} no seeds.`;
  }

  function topologyLabel(settings) {
    const hubPart =
      settings.hubPct === 0
        ? "flat peer web"
        : settings.hubPct === 100
          ? "hub-only lazy web"
          : `${settings.hubPct}% hub-and-spoke`;
    return `${hubPart}, ${settings.reciprocityPct}% two-way, ${settings.infiltrationPct}% Sybil infiltration`;
  }

  function combineLabel(method, trustWeightPct) {
    return method === "max"
      ? "max(trust, open)"
      : method === "min"
        ? "min(trust, open)"
        : method === "product"
          ? "trust × open product"
          : `${trustWeightPct}% trust + ${100 - trustWeightPct}% open weighted blend`;
  }

  function seedListText(global) {
    const seeds = state.nodeSeeds[global] || [];
    if (seeds.length === 0) return "no seeds";
    return seeds.map((seed) => nodeLabel(seed)).join(", ");
  }

  function seedPolicyProfileText(global) {
    const policy = state.nodePolicies[global];
    const seeds = state.nodeSeeds[global] || [];
    const sybilSeeds = seeds.filter((seed) => seed >= state.graph.H);
    const base = POLICY_LABELS[policy] || policy || "unknown policy";
    if (sybilSeeds.length === 0) return base;
    return `${base} · ${sybilSeeds.length} Sybil seed${sybilSeeds.length === 1 ? "" : "s"}`;
  }

  function attackChipHtml(index, title, attackName = "") {
    const label = nodeLabel(index);
    const attackAttr =
      attackName === "fill" || attackName === "eclipse"
        ? ` data-attack="${attackName}"`
        : "";
    return `<button type="button" class="target-chip attack-chip" data-side="honest" data-index="${index}"${attackAttr} title="${title}">${label}</button>`;
  }

  function observerChipHtml(index, title, className = "weighted") {
    const label = nodeLabel(index);
    return `<button type="button" class="target-chip ${className}" data-side="honest" data-index="${index}" title="${title}">${label}</button>`;
  }

  function renderSeedsQualityPanel() {
    const settings = state.settings;
    const graph = state.graph;
    const agg = getSeedAggregateStats();
    const H = settings.honest;
    const S = graph.S;
    const avgFormat = (v) =>
      v === 0 ? "0" : v < 1 ? v.toFixed(2) : v.toFixed(1);
    const reachTone = (ratio) =>
      ratio >= 0.66 ? "good" : ratio >= 0.33 ? "warn" : "bad";
    const sybilReachTone = (ratio) =>
      S === 0 || ratio <= 0.05 ? "good" : ratio <= 0.25 ? "warn" : "bad";
    const shareTone = (share) => {
      if (S === 0) return "good";
      const pop = H + S > 0 ? S / (H + S) : 0;
      if (!(pop > 0)) return share > 0.01 ? "bad" : "good";
      const ratio = share / pop;
      return ratio <= 1.25 ? "good" : ratio <= 2.5 ? "warn" : "bad";
    };
    const worstTone = (share) => {
      if (S === 0) return "good";
      return share <= 0.35 ? "good" : share <= 0.6 ? "warn" : "bad";
    };
    const topTone =
      S === 0
        ? "good"
        : agg.avgTop10HonestShare >= 0.6
          ? "good"
          : agg.avgTop10HonestShare >= 0.33
            ? "warn"
            : "bad";
    const perNodeTone =
      S === 0
        ? "good"
        : agg.honestPerNodeRatio == null
          ? null
          : agg.honestPerNodeRatio >= 1
            ? "good"
            : agg.honestPerNodeRatio >= 0.7
              ? "warn"
              : "bad";
    const reachPct = H > 0 ? agg.avgReachedHonest / H : 0;
    const popPct = formatMassPercent(agg.populationShare);
    const sharePct = formatMassPercent(agg.avgSybilShare);
    const overFactor =
      agg.populationShare > 0
        ? `${agg.sybilOverrepFactor.toFixed(2)}×`
        : "—";
    const worst = agg.worstObserver;
    const worstLabel = nodeLabel(worst.index);
    const worstPct = formatMassPercent(worst.share);
    const worstSeeds = (state.nodeSeeds[worst.index] || []).length;
    const conv = agg.convergence;
    let convergenceTone = "good";
    if (
      conv.maxIterations >= FLOW_MAX_ITERATIONS ||
      conv.residualMax > 1e-6
    ) {
      convergenceTone = "bad";
    } else if (conv.avgIterations > 200 || conv.residualMax > 1e-8) {
      convergenceTone = "warn";
    }
    const noSeedPct = H > 0 ? agg.noSeedHonest / H : 0;
    const cutoffNote =
      settings.minSupportPct > 0
        ? `above ${settings.minSupportPct}% support cutoff`
        : "positive-weight nodes";
    const cards = [
      {
        label: "Sybil trust share",
        value: sharePct,
        note:
          S === 0
            ? "no Sybils in this run"
            : `avg across ${formatCount(H)} honest observers · fair share ${popPct} · ${overFactor} fair share`,
        tone: shareTone(agg.avgSybilShare),
      },
      {
        label: "Worst observer Sybil share",
        value: worstPct,
        note: `${worstLabel} · ${formatCount(worstSeeds)} seeds · click chip to inspect`,
        tone: worstTone(worst.share),
        extra: `<div class="metric-chips">${observerChipHtml(worst.index, `${worstLabel} has the highest Sybil trust share (${worstPct}) among honest observers`, "weighted sybil")}</div>`,
      },
      {
        label: "Avg reached honest",
        value: `${avgFormat(agg.avgReachedHonest)} / ${formatCount(H)}`,
        note: `${formatMassPercent(reachPct)} visible · ${cutoffNote} · mean across honest observers · includes self`,
        tone: reachTone(reachPct),
      },
      {
        label: "Avg reached Sybils",
        value:
          S === 0
            ? "—"
            : `${avgFormat(agg.avgReachedSybils)} / ${formatCount(S)}`,
        note: S === 0 ? "no Sybils in this run" : cutoffNote,
        tone: sybilReachTone(S > 0 ? agg.avgReachedSybils / S : 0),
      },
      {
        label: `Top-${agg.topK || 10} peer honesty`,
        value: S === 0 ? "100%" : formatMassPercent(agg.avgTop10HonestShare),
        note: `mean across ${formatCount(H)} observers · random-mix baseline ${formatMassPercent(agg.peerHonestBaseline)} · excludes self`,
        tone: topTone,
      },
      {
        label: "Honest trust per node",
        value:
          agg.honestPerNodeRatio == null
            ? "—"
            : `${agg.honestPerNodeRatio.toFixed(2)}× Sybil`,
        note:
          agg.honestPerNodeRatio == null
            ? "no Sybils in this run"
            : "avg raw trust per honest identity vs per Sybil identity · 1× = equal per-node score",
        tone: perNodeTone,
      },
      {
        label: "View agreement",
        value: agg.avgViewAgreement.toFixed(2),
        note: `pairwise cosine across honest observers · ${formatCount(agg.uniqueViews)} unique seed sets`,
        tone: reachTone(agg.avgViewAgreement),
      },
      {
        label: "Seed sets / node",
        value: agg.avgSeedSize.toFixed(1),
        note: `avg ${graph.seedStats.avgGlobalRetained.toFixed(1)} global · ${graph.seedStats.avgFriends.toFixed(1)} friends · ${formatMassPercent(noSeedPct)} no seeds → uniform over all ${formatCount(graph.N)}`,
        tone: null,
      },
      {
        label: "Honest→Sybil seeds",
        value: `${formatCount(graph.seedStats.sybilSeedNodes)} / ${formatCount(H)}`,
        note: `honest nodes each adding 1 random Sybil to pre-trust · ${formatCount(graph.seedStats.requestedSybilSeedNodes)} requested · ${formatCount(S)} Sybils`,
        tone:
          graph.seedStats.sybilSeedNodes === 0
            ? "good"
            : graph.seedStats.sybilSeedNodes / H > 0.1
              ? "warn"
              : null,
      },
      {
        label: "Convergence",
        value: `${conv.avgIterations.toFixed(0)} iters avg`,
        note: `${formatCount(conv.maxIterations)} max · residual ≤${conv.residualMax.toExponential(1)}`,
        tone: convergenceTone,
      },
    ];
    ui.qualityGrid.innerHTML = cards
      .map(
        (card) => `
          <div class="metric${card.tone ? ` metric-${card.tone}` : ""}">
            <span>${card.label}</span>
            <strong>${card.value}</strong>
            <small>${card.note}</small>
            ${card.extra || ""}
          </div>`,
      )
      .join("");
    for (const btn of ui.dominanceBtns) {
      const value = Number(btn.dataset.mult);
      btn.classList.toggle(
        "is-active",
        Number.isFinite(value) && Math.abs(settings.mult - value) < 1e-9,
      );
    }
    const stats = graph.seedStats;
    const qualityModelText =
      stats.sybilQualityGapPct === 0 && stats.sybilFailurePct === 0
        ? "target service quality is identical for honest and Sybil identities"
        : `target service quality is normal for honest identities${
            stats.sybilQualityGapPct > 0
              ? `, Sybil mean quality is ${stats.sybilQualityGapPct} points lower`
              : ", Sybil mean quality is equal"
          }${
            stats.sybilFailurePct > 0
              ? `, and ${stats.sybilFailurePct}% of Sybil-target observations fail to near-zero`
              : ""
          }`;
    const qualitySentence =
      qualityModelText[0].toUpperCase() + qualityModelText.slice(1);
    ui.qualityNote.textContent =
      `Seed lab model: seeds define only each observer's pre-trust p_i — ${formatCount(stats.globalSeedCount)} global honest seed identities (${settings.globalDropPct}% independent drop per node; avg ${stats.avgGlobalRetained.toFixed(1)} retained), Poisson local friends mean ${settings.friendMean} (avg ${stats.avgFriends.toFixed(1)} directed after ${settings.reciprocityPct}% reciprocity), plus ${formatCount(stats.sybilSeedNodes)} honest ${stats.sybilSeedNodes === 1 ? "node" : "nodes"} each adding one random Sybil pre-trust seed. Local trust C_ij comes from service observations of routing-table/ping peers, independent of seeds: each honest observer remembers ~${settings.pingMean} observation slots over ${stats.memoryRounds} memory ${stats.memoryRounds === 1 ? "round" : "rounds"}; Sybil history is ${stats.sybilHistory} ${stats.sybilHistory === 1 ? "round" : "rounds"}, so Sybils appear in ${formatMassPercent(stats.honestMemorySybilExposure)} of honest memory; honest peer bias is ${stats.honestObsBiasPct}%. Each remembered observation adds target service quality + noise; ${qualitySentence}. Sybil nodes observe across all identities, seed no one, and rate observed Sybil peers at max 1.00 (${formatCount(stats.sybilMaxEdgeCount)} max-trust links). Every honest observer runs personalized EigenTrust x = αp_i + (1−α)Cᵀx with α=${settings.alphaPct}%; empty seed sets use uniform pre-trust over all ${formatCount(graph.N)} identities (PageRank baseline). ${cutoffNote[0].toUpperCase() + cutoffNote.slice(1)} for reached counts; trust shares use full raw score mass.`;
  }

  function renderQualityPanel() {
    if (!state.settings) return;
    if (state.view === "seeds") {
      renderSeedsQualityPanel();
      return;
    }
    const settings = state.settings;
    const mode = settings.mode;
    const agg = getAggregateStats();
    const selectedPair = resultForSelected();
    const H = settings.honest;
    const S = settings.sybilCount;
    const selected = state.selected;
    const selHonest = selectedPair ? selectedPair.result.honestReached : null;
    const selSybil = selectedPair ? selectedPair.result.sybilReached : null;
    const selLabel = selectedPair ? nodeLabel(selectedPair.global) : "";
    const selMeta = selectedPair ? selectedPair.result : null;
    const avgFormat = (v) =>
      v === 0 ? "0" : v < 1 ? v.toFixed(2) : v.toFixed(1);
    const reachTone = (ratio) =>
      ratio >= 0.66 ? "good" : ratio >= 0.33 ? "warn" : "bad";
    const sybilTone = (ratio) =>
      S === 0 || ratio <= 0.05 ? "good" : ratio <= 0.25 ? "warn" : "bad";
    let convergenceValue;
    let convergenceNote;
    let convergenceTone = "good";
    {
      const conv = agg.convergence;
      if (
        conv.maxIterations >= FLOW_MAX_ITERATIONS ||
        conv.residualMax > 1e-6
      ) {
        convergenceTone = "bad";
      } else if (conv.avgIterations > 200 || conv.residualMax > 1e-8) {
        convergenceTone = "warn";
      }
      convergenceValue = `${conv.avgIterations.toFixed(0)} iters avg`;
      convergenceNote =
        `${formatCount(conv.maxIterations)} max` +
        (selMeta ? ` · selected ${formatCount(selMeta.iterations)}` : "") +
        ` · residual ≤${conv.residualMax.toExponential(1)}`;
    }
    const selectedNote = selected
      ? `${selLabel} · ${mode === "open" ? "observation-based EigenTrust" : mode === "combined" ? "combined EigenTrust" : "trust EigenTrust"} view · includes self if positive`
      : "Select any node to inspect its view";
    const atk = agg.attackAnalysis;
    const breakdownParts = [];
    for (const [key, label] of [
      ["protocol-only", "protocol-only"],
      ["protocol-extra", "protocol+extra"],
      ["disjoint", "disjoint"],
      ["none", "no seeds"],
    ]) {
      if (atk.policyTotals[key] > 0) {
        breakdownParts.push(
          `${label} ${atk.policyAffected[key]}/${atk.policyTotals[key]}`,
        );
      }
    }
    if (atk.sybilSeedTotal > 0) {
      breakdownParts.push(
        `Sybil-seeded ${atk.sybilSeedAffected}/${atk.sybilSeedTotal}`,
      );
    }
    const verdictBreakdown = breakdownParts.join(" · ");
    const affectedChips = atk.affectedNodes
      .map((entry) => {
        const profile = seedPolicyProfileText(entry.index);
        const seedsText = seedListText(entry.index);
        const chipAttack = entry.types.includes("fill")
          ? "fill"
          : entry.types[0] || "";
        const title = `${nodeLabel(entry.index)} · ${profile} · seeds: ${seedsText} · affected by ${entry.types.join(" + ")}`;
        return attackChipHtml(entry.index, title, chipAttack);
      })
      .join("");
    const worst = atk.worst;
    const worstProfile = seedPolicyProfileText(worst.index);
    const worstSeeds = seedListText(worst.index);
    const worstTitle = `${nodeLabel(worst.index)} · ${worstProfile} · seeds: ${worstSeeds} · worst ${worst.attack} takeover ${Math.round(worst.share * 100)}%`;
    const currentRouting = agg.currentRouting;
    const currentPct = Math.round(currentRouting.sybilShare * 100);
    const worstCurrent = agg.worstCurrentTable;
    const worstCurrentPct = worstCurrent
      ? Math.round(worstCurrent.sybilShare * 100)
      : 0;
    const worstCurrentNote = worstCurrent
      ? `${nodeLabel(worst.index)} current table: ${formatCount(worstCurrent.sybilSlots)} / ${formatCount(worstCurrent.filled)} Sybil slots (${worstCurrentPct}%) · ${formatCount(worstCurrent.capturedBuckets)} captured buckets`
      : "";
    const cards = [
      {
        label: "Sybil attack verdict",
        value:
          atk.unionAffected > 0
            ? `Succeeds · ${formatCount(atk.unionAffected)} / ${formatCount(H)}`
            : `Fails · 0 / ${formatCount(H)}`,
        note: `hypothetical ID-grind model · >50% of modeled filled slots · eclipse ${formatCount(atk.eclipseAffected)} · fill ${formatCount(atk.fillAffected)}`,
        tone: atk.unionAffected > 0 ? "bad" : "good",
        extra:
          `<div class="metric-breakdown">Current tables: avg ${currentPct}% Sybil slots · ${formatCount(currentRouting.capturedBuckets)} captured buckets · ${formatCount(currentRouting.capturedObservers)}/${formatCount(H)} nodes with one</div>` +
          `<div class="metric-breakdown">${verdictBreakdown || "No honest nodes to classify"}</div>` +
          (affectedChips
            ? `<div class="metric-chips">${affectedChips}</div>`
            : ""),
      },
      {
        label: "Worst attack takeover",
        value: `${Math.round(worst.share * 100)}%`,
        note: `ID-grind ${worst.attack} model · ${formatCount(worst.sybilSlots)} / ${formatCount(worst.filled)} modeled Sybil slots · ${worstProfile}`,
        tone:
          worst.share > 0.5
            ? "bad"
            : worst.share > 0.25
              ? "warn"
              : "good",
        extra:
          `<div class="metric-chips">${attackChipHtml(worst.index, worstTitle, worst.attack)}<span class="metric-chip-note">seeds: ${worstSeeds}</span></div>` +
          `<div class="metric-breakdown">${worstCurrentNote}</div>`,
      },
      {
        label: "Avg reached honest",
        value: `${avgFormat(agg.avgHonestReached)} / ${formatCount(H)}`,
        note: `mean across ${formatCount(H)} honest observers · includes self`,
        tone: reachTone(H > 0 ? agg.avgHonestReached / H : 0),
      },
      {
        label: "Avg reached Sybils",
        value: `${avgFormat(agg.avgSybilReached)} / ${formatCount(S)}`,
        note:
          settings.minSupportPct > 0
            ? `above ${settings.minSupportPct}% support cutoff`
            : "positive-weight nodes admitted",
        tone: sybilTone(S > 0 ? agg.avgSybilReached / S : 0),
      },
      {
        label: "Selected reached honest",
        value: selected ? `${formatCount(selHonest)} / ${formatCount(H)}` : "—",
        note: selected ? selectedNote : "Select any node to inspect its view",
        tone: selected && H > 0 ? reachTone(selHonest / H) : null,
      },
      {
        label: "Selected reached Sybils",
        value: selected ? `${formatCount(selSybil)} / ${formatCount(S)}` : "—",
        note: selected ? selectedNote : "Select any node",
        tone: selected && S > 0 ? sybilTone(selSybil / S) : null,
      },
      {
        label: "Convergence",
        value: convergenceValue,
        note: convergenceNote,
        tone: convergenceTone,
      },
      {
        label: "View agreement",
        value: agg.avgViewAgreement.toFixed(2),
        note: `pairwise cosine across honest nodes · ${agg.uniqueViews} unique seed sets`,
        tone: reachTone(agg.avgViewAgreement),
      },
    ];
    ui.qualityGrid.innerHTML = cards
      .map(
        (card) => `
          <div class="metric${card.tone ? ` metric-${card.tone}` : ""}">
            <span>${card.label}</span>
            <strong>${card.value}</strong>
            <small>${card.note}</small>
            ${card.extra || ""}
          </div>`,
      )
      .join("");
    const topologyText = topologyLabel(settings);
    let modeNote;
    if (mode === "open") {
      modeNote =
        `Open mode defines local trust weights from past service observations: each edge weight is observed target quality × observation history maturity. Sybils are ${settings.sybilArrivalPct}% late (${formatWeightPercent((100 - settings.sybilArrivalPct) / 100)} early maturity); late Sybils get low local trust, early Sybils look like honest nodes. Every node then runs personalized EigenTrust (seed weight α=${settings.alphaPct}%) over this observation-weighted trust graph, seeded by its own seed set. ${policySummaryText()}`;
    } else if (mode === "combined") {
      modeNote =
        `Combined mode sets each local trust edge weight to ${combineLabel(settings.combineMethod, settings.trustWeightPct)} of explicit trust chosen by users (${topologyText}; hubs are biased toward the protocol bootstrap seed identities—every protocol seed is included as a hub, with other well-known honest peers filling out the hub set—while EigenTrust seed assignment is controlled separately by the seed policy) and observation weight (target service quality × history maturity; Sybils ${settings.sybilArrivalPct}% late). Every node then runs personalized EigenTrust (seed weight α=${settings.alphaPct}%) seeded by its own seed set. ${policySummaryText()}`;
    } else {
      modeNote =
        `Trust mode: local trust weights come only from explicit single-directional trust chosen by users (${topologyText}; hubs are biased toward the protocol bootstrap seed identities—every protocol seed is included as a hub, with other well-known honest peers filling out the hub set—while EigenTrust seed assignment is controlled separately by the seed policy). Every node then runs personalized EigenTrust (seed weight α=${settings.alphaPct}%) seeded by its own seed set. ${policySummaryText()}`;
    }
    ui.qualityNote.textContent =
      `${modeNote} Convergence is power-iteration rounds until score change ≤≈1e-9. View agreement is average pairwise cosine similarity of honest observers' score vectors. Attack check uses hypothetical attacker-chosen IDs with pure eclipse (occupied buckets) and fill (empty buckets) strategies; a node counts as affected when either strategy can take >50% of modeled filled routing slots. Modeled tables are not the current routing tables; use the Node inspector Routing view to switch between Current IDs and the Fill/Eclipse models.`;
  }

  function chipHtml(global, kind, symbol, title, extraClass = "") {
    const { side, index } = nodeSideIndex(global);
    const label = nodeLabel(global);
    return `<button type="button" class="target-chip ${kind}${extraClass}" data-side="${side}" data-index="${index}" title="${title}">${label} <span aria-hidden="true">${symbol}</span></button>`;
  }

  function localTrustChipHtml(global, weight) {
    const { side, index } = nodeSideIndex(global);
    const label = nodeLabel(global);
    const cls = side === "sybil" ? "local-trust sybil" : "local-trust";
    return `<button type="button" class="target-chip ${cls}" data-side="${side}" data-index="${index}" title="${label} is trusted directly with local weight ${weight.toFixed(2)}">${label} <span class="chip-weight">${weight.toFixed(2)}</span></button>`;
  }

  function weightedChipHtml(global, weight) {
    const { side, index } = nodeSideIndex(global);
    const label = nodeLabel(global);
    const cls = side === "honest" ? "weighted" : "weighted sybil";
    return `<button type="button" class="target-chip ${cls}" data-side="${side}" data-index="${index}" title="${label} score ${formatWeightPercent(weight)} relative to strongest">${label} <span class="chip-weight">${formatWeightPercent(weight)}</span></button>`;
  }

  function seedServiceModelText(settings) {
    const gap = settings.sybilQualityGapPct;
    const fail = settings.sybilFailurePct;
    if (gap === 0 && fail === 0) {
      return "honest and Sybil service-quality distributions are identical";
    }
    const parts = [];
    if (gap > 0) {
      parts.push(`Sybil mean service quality is ${gap} points lower than honest`);
    } else {
      parts.push("honest and Sybil service-quality means are equal");
    }
    if (fail > 0) {
      parts.push(`${fail}% of Sybil-target observations fail to near-zero quality`);
    }
    return parts.join(" and ");
  }

  function seedHistoryText(settings) {
    const stats = state.graph.seedStats;
    const exposure = formatMassPercent(stats.honestMemorySybilExposure);
    const sybilMemory = Math.min(settings.memoryRounds, settings.sybilHistory);
    const sybilPart =
      settings.sybilCount > 0
        ? ` Sybil identities have ${sybilMemory} ${sybilMemory === 1 ? "round" : "rounds"} of observation history.`
        : "";
    return `Honest memory is ${settings.memoryRounds} ${settings.memoryRounds === 1 ? "round" : "rounds"}, Sybil history is ${settings.sybilHistory} ${settings.sybilHistory === 1 ? "round" : "rounds"} (Sybils appear in ${exposure} of honest memory), and honest peer bias is ${settings.honestObsBiasPct}%.${sybilPart}`;
  }

  function renderSeedsSelection() {
    const selected = state.selected;
    ui.clearSelection.hidden = !selected;
    if (!selected) {
      ui.selectionBody.innerHTML = `
        <p class="selection-empty">
          Click any node to inspect its seed set, remembered observation
          links, and personalized EigenTrust scores. Seeds define only
          pre-trust (global seeds + random local friends + a few honest→Sybil
          seeds); links and local-trust weights come from service observations
          of routing-table / ping peers. Defaults use identical honest/Sybil
          service quality; the history controls can make Sybils late,
          inconsistent, or lower quality, and bias honest observation slots
          toward established honest peers. Sybils seed no one and rate
          observed Sybil peers at max 1.00. Node size and opacity show
          personalized score for the selected node, otherwise the average
          across honest observers. Select a node to see its seeds as dotted
          rings; use the Links switch above to show observed trust or seed
          pre-trust pointers without moving nodes.
        </p>`;
      return;
    }
    const settings = state.settings;
    const graph = state.graph;
    const global = globalIndex(selected.side, selected.index);
    const result = weightsForNode(global);
    const raw = result.raw;
    const seeds = state.nodeSeeds[global] || [];
    const globalSet = new Set(graph.globalSeeds || []);
    const localEdges = graph.outList[global];
    const topLocal = localEdges.slice(0, 14);
    const localRest = localEdges.length - topLocal.length;
    const localChips = topLocal
      .map((e) => localTrustChipHtml(e.to, e.weight))
      .join("");
    const isSybilNode = selected.side === "sybil";
    const localBlock = `
      <span class="chip-label">Service-observation weights (${formatCount(localEdges.length)} ${localEdges.length === 1 ? "edge" : "edges"})</span>
      <div class="target-chips">${
        localEdges.length > 0
          ? `${localChips}${
              localRest > 0
                ? `<span class="more-note">+${formatCount(localRest)} more edges</span>`
                : ""
            }`
          : `<span class="more-note">No observation links</span>`
      }</div>`;
    let globalSeedCount = 0;
    let friendSeedCount = 0;
    let sybilSeedCount = 0;
    for (const s of seeds) {
      if (globalSet.has(s)) globalSeedCount++;
      else if (s >= graph.H) sybilSeedCount++;
      else friendSeedCount++;
    }
    const seedParts = [];
    if (globalSeedCount > 0)
      seedParts.push(`${formatCount(globalSeedCount)} global`);
    if (friendSeedCount > 0)
      seedParts.push(
        `${formatCount(friendSeedCount)} local friend${friendSeedCount === 1 ? "" : "s"}`,
      );
    if (sybilSeedCount > 0)
      seedParts.push(`${formatCount(sybilSeedCount)} Sybil`);
    const SEED_CHIP_LIMIT = 24;
    const shownSeeds = seeds.slice(0, SEED_CHIP_LIMIT);
    const seedChips = shownSeeds
      .map((s) => {
        if (globalSet.has(s)) {
          return chipHtml(
            s,
            "seed-chip global-seed",
            "★G",
            `${nodeLabel(s)} is a global bootstrap seed for ${nodeLabel(global)}`,
          );
        }
        if (s >= graph.H) {
          return chipHtml(
            s,
            "seed-chip sybil",
            "★S",
            `${nodeLabel(s)} is a Sybil seed in ${nodeLabel(global)}'s pre-trust set`,
          );
        }
        return chipHtml(
          s,
          "seed-chip",
          "★",
          `${nodeLabel(s)} is a local friend seed for ${nodeLabel(global)}`,
        );
      })
      .join("");
    const seedHiddenNote =
      seeds.length > shownSeeds.length
        ? `<span class="more-note">+${formatCount(seeds.length - shownSeeds.length)} more seeds</span>`
        : "";
    const seedBlock =
      seeds.length > 0
        ? `<span class="chip-label">Seeds used (${formatCount(seeds.length)}${seedParts.length ? ` · ${seedParts.join(", ")}` : ""})</span>
           <div class="target-chips">${seedChips}${seedHiddenNote}</div>`
        : `<span class="chip-label">Seeds used (0)</span>
           <div class="target-chips"><span class="more-note">No seeds — uniform pre-trust over all ${formatCount(graph.N)} identities, including Sybils (PageRank baseline)</span></div>`;
    const scored = [];
    for (let j = 0; j < graph.N; j++) {
      if (j === global) continue;
      const w = result.weights[j];
      if (w > 0) scored.push({ global: j, weight: w });
    }
    scored.sort((a, b) => b.weight - a.weight || a.global - b.global);
    const topScored = scored.slice(0, 24);
    const scoredChips = topScored
      .map((item) => weightedChipHtml(item.global, item.weight))
      .join("");
    const scoredBlock =
      scored.length > 0
        ? `<span class="chip-label">Top scored peers (${formatCount(scored.length)} above cutoff)</span>
           <div class="target-chips">${scoredChips}${
             scored.length > topScored.length
               ? `<span class="more-note">+${formatCount(scored.length - topScored.length)} more</span>`
               : ""
           }</div>`
        : "";
    const totalMass = raw.rawHonestMass + raw.rawSybilMass;
    const honestShare = totalMass > 0 ? raw.rawHonestMass / totalMass : 0;
    const sybilShare = totalMass > 0 ? raw.rawSybilMass / totalMass : 0;
    const qualityPct = graph.obsQuality
      ? formatWeightPercent(graph.obsQuality[global])
      : "—";
    const seedText =
      seeds.length === 0
        ? `no seeds, so pre-trust is uniform over all ${formatCount(graph.N)} identities (PageRank baseline)`
        : `pre-trust uniform over ${formatCount(seeds.length)} seed${seeds.length === 1 ? "" : "s"}${seedParts.length ? ` (${seedParts.join(", ")})` : ""}`;
    let summary;
    const maxTrustCount = localEdges.reduce(
      (n, e) => (e.to >= graph.H && e.weight >= 0.999 ? n + 1 : n),
      0,
    );
    const serviceModel = seedServiceModelText(settings);
    const historyText = seedHistoryText(settings);
    if (isSybilNode) {
      summary = `Sybil identity ${nodeLabel(global)} pretending honest. Observed service quality: ${qualityPct}; ${serviceModel}. Its seed set is empty — Sybils seed no one, so its own pre-trust is uniform over all ${formatCount(graph.N)} identities. It remembers ${formatCount(localEdges.length)} routing-table/ping peer${localEdges.length === 1 ? "" : "s"}: ${formatCount(maxTrustCount)} Sybil peer${maxTrustCount === 1 ? "" : "s"} rated at max 1.00 and ${formatCount(localEdges.length - maxTrustCount)} honest peer${localEdges.length - maxTrustCount === 1 ? "" : "s"} by observed service quality. ${historyText} With α=${settings.alphaPct}% its personalized EigenTrust view gives ${formatMassPercent(sybilShare)} of score mass to Sybils (honest hold ${formatMassPercent(honestShare)}) and reaches ${formatCount(result.honestReached)} / ${formatCount(graph.H)} honest and ${formatCount(result.sybilReached)} / ${formatCount(graph.S)} Sybils above cutoff (converged in ${formatCount(result.iterations)} iterations).`;
    } else {
      summary = `Honest observer ${nodeLabel(global)}. Observed service quality: ${qualityPct}; ${serviceModel}. ${historyText} It has ${seedText}. Local trust comes from ${formatCount(localEdges.length)} remembered observation link${localEdges.length === 1 ? "" : "s"} and gives ${formatMassPercent(sybilShare)} of raw local-trust mass to Sybils. With α=${settings.alphaPct}% its personalized EigenTrust view gives ${formatMassPercent(sybilShare)} of score mass to Sybils (honest hold ${formatMassPercent(honestShare)}) and reaches ${formatCount(result.honestReached)} / ${formatCount(graph.H)} honest and ${formatCount(result.sybilReached)} / ${formatCount(graph.S)} Sybils above cutoff (converged in ${formatCount(result.iterations)} iterations).`;
    }
    const seedNote =
      seeds.length === 0
        ? `No seeds: pre-trust p_i is uniform over all ${formatCount(graph.N)} identities — the PageRank baseline.`
        : `Seeds define only pre-trust p_i (uniform over the seed set); links and local trust weights C_ij come from service observations of routing-table/ping peers, not from seeds.`;
    const obsNote =
      graph.S > 1
        ? `${serviceModel[0].toUpperCase() + serviceModel.slice(1)}; Sybils rate observed Sybil peers at max 1.00. ${historyText}`
        : `${serviceModel[0].toUpperCase() + serviceModel.slice(1)}. ${historyText}`;
    ui.selectionBody.innerHTML = `
      <div class="selection-head">
        <span class="node-badge ${selected.side}">${nodeLabel(global)}</span>
        <strong>${selected.side === "honest" ? "Honest" : "Sybil"} node #${selected.index + 1}</strong>
        <span class="tag policy">seed lab</span>
        ${isSybilNode ? '<span class="tag sybil">Sybil</span>' : ""}
        ${seeds.length === 0 ? '<span class="tag no-seed">no seeds → uniform</span>' : `<span class="tag seed">${formatCount(seeds.length)} seed${seeds.length === 1 ? "" : "s"}</span>`}
        <span class="tag">service ${qualityPct}</span>
      </div>
      <p class="selection-summary">${summary}</p>
      ${seedBlock}
      ${localBlock}
      ${scoredBlock}
      <p class="selection-note">${obsNote} ${seedNote} Click a chip to inspect that node.</p>`;
  }

  function renderSelection() {
    if (state.view === "seeds") {
      renderSeedsSelection();
      return;
    }
    const selected = state.selected;
    ui.clearSelection.hidden = !selected;
    if (!selected) {
      ui.selectionBody.innerHTML = `
        <p class="selection-empty">
          Click any node to inspect its seed policy, seed set, local weighted
          trust edges, and its personalized EigenTrust view. Canvas node opacity
          shows EigenTrust score: with a node selected it uses that node's
          personalized view, otherwise it shows the average across honest
          observers. Every mode uses EigenTrust with per-node seeds; Mode only
          changes how local trust weights are defined (explicit trust, service
          observations, or a combination).
        </p>`;
      return;
    }
    const settings = state.settings;
    const mode = settings.mode;
    const graph = state.graph;
    const global = globalIndex(selected.side, selected.index);
    const result = weightsForNode(global);
    const raw = result.raw;
    const isCreator = selected.side === "sybil" && selected.index === 0;
    const seeds = state.nodeSeeds[global] || [];
    const policy = state.nodePolicies[global];
    const localEdges = graph.outList[global];
    const topLocal = localEdges.slice(0, 14);
    const localRest = localEdges.length - topLocal.length;
    const localChips = topLocal
      .map((e) => localTrustChipHtml(e.to, e.weight))
      .join("");
    const localLabel =
      mode === "open"
        ? "Observation-based local trust given"
        : mode === "combined"
          ? "Combined local trust given"
          : "Single-directional explicit trust given";
    const localBlock = `
      <span class="chip-label">${localLabel} (${formatCount(localEdges.length)} ${localEdges.length === 1 ? "edge" : "edges"})</span>
      <div class="target-chips">${localChips}${
        localRest > 0
          ? `<span class="more-note">+${formatCount(localRest)} more edges</span>`
          : ""
      }</div>`;
    const protocolSet = new Set(state.protocolSeeds);
    const seedChips = seeds
      .map((s) =>
        chipHtml(
          s,
          protocolSet.has(s) ? "seed-chip protocol-seed" : "seed-chip",
          protocolSet.has(s) ? "★P" : "★",
          `${nodeLabel(s)} is a ${protocolSet.has(s) ? "protocol" : "node-chosen"} pre-trusted seed for ${nodeLabel(global)}`,
        ),
      )
      .join("");
    const seedBlock =
      seeds.length > 0
        ? `<span class="chip-label">Seeds used (${formatCount(seeds.length)})</span>
           <div class="target-chips">${seedChips}</div>`
        : `<span class="chip-label">Seeds used (0)</span>
           <div class="target-chips"><span class="more-note">No seeds — uniform pre-trust over all ${formatCount(graph.N)} peers, including Sybils</span></div>`;
    const scored = [];
    for (let j = 0; j < graph.N; j++) {
      if (j === global) continue;
      const w = result.weights[j];
      if (w > 0) scored.push({ global: j, weight: w });
    }
    scored.sort((a, b) => b.weight - a.weight || a.global - b.global);
    const topScored = scored.slice(0, 24);
    const scoredChips = topScored
      .map((item) => weightedChipHtml(item.global, item.weight))
      .join("");
    const scoredBlock =
      scored.length > 0
        ? `<span class="chip-label">Top scored peers (${formatCount(scored.length)} above cutoff)</span>
           <div class="target-chips">${scoredChips}${
             scored.length > topScored.length
               ? `<span class="more-note">+${formatCount(scored.length - topScored.length)} more</span>`
               : ""
           }</div>`
        : "";
    const policyText =
      policy === "protocol-only"
        ? "uses only the protocol's hardcoded seed list"
        : policy === "protocol-extra"
          ? "uses the protocol's hardcoded seeds plus extra seeds chosen from its own top local-trust targets"
          : policy === "disjoint"
            ? "uses a disjoint seed set chosen from its own top local-trust targets (no protocol seeds)"
            : "uses no seeds (uniform pre-trust over all peers, including Sybils)";
    const seedNote =
      seeds.length === 0
        ? `No seeds: p is uniform over all ${formatCount(graph.N)} peers, so Sybil identities get prior mass in proportion to their population.`
        : `Seeds are pre-trusted peers for this node's own EigenTrust run; the node itself is not privileged unless it is seeded or reached by cycles.`;
    const massText = `honest nodes hold ${formatMassPercent(raw.rawHonestMass)} of this view's score and the Sybil cluster holds ${formatMassPercent(raw.rawSybilMass)}`;
    const qualityPct =
      graph.obsQuality != null
        ? formatWeightPercent(graph.obsQuality[global])
        : "—";
    const maturityPct =
      graph.obsMaturity != null
        ? formatWeightPercent(graph.obsMaturity[global])
        : "—";
    let summary;
    if (mode === "open") {
      summary =
        `${nodeLabel(global)} ${policyText}. Open local trust weights come from observed service: this node has observed quality ${qualityPct} × history maturity ${maturityPct}, and Sybils are ${settings.sybilArrivalPct}% late. With seed weight α=${settings.alphaPct}% EigenTrust reaches ${formatCount(result.honestReached)} of ${formatCount(graph.H)} honest nodes and ${formatCount(result.sybilReached)} of ${formatCount(graph.S)} Sybils; ${massText}. Converged in ${formatCount(result.iterations)} iterations (residual ${result.residual.toExponential(1)}).`;
    } else if (mode === "combined") {
      summary =
        `${nodeLabel(global)} ${policyText}. Combined local trust edge weights = ${combineLabel(settings.combineMethod, settings.trustWeightPct)} of explicit trust chosen by users (${topologyLabel(settings)}) and observed service (this node: quality ${qualityPct} × maturity ${maturityPct}; Sybils ${settings.sybilArrivalPct}% late). With seed weight α=${settings.alphaPct}% EigenTrust reaches ${formatCount(result.honestReached)} of ${formatCount(graph.H)} honest nodes and ${formatCount(result.sybilReached)} of ${formatCount(graph.S)} Sybils; ${massText}. Converged in ${formatCount(result.iterations)} iterations (residual ${result.residual.toExponential(1)}).`;
    } else {
      summary =
        `${nodeLabel(global)} ${policyText}. Local trust weights come only from explicit trust chosen by users (${topologyLabel(settings)}). With seed weight α=${settings.alphaPct}% EigenTrust reaches ${formatCount(result.honestReached)} of ${formatCount(graph.H)} honest nodes and ${formatCount(result.sybilReached)} of ${formatCount(graph.S)} Sybils; ${massText}. Converged in ${formatCount(result.iterations)} iterations (residual ${result.residual.toExponential(1)}).`;
    }
    const modeNote =
      mode === "open"
        ? "Open mode defines local trust edge weights from past service observations (quality × history maturity); EigenTrust then propagates trust from this node's seed set."
        : mode === "combined"
          ? `Combined mode defines local trust edge weights as ${combineLabel(settings.combineMethod, settings.trustWeightPct)} of explicit trust and observations; EigenTrust then propagates trust from this node's seed set.`
          : "Trust mode uses only explicit single-directional trust chosen by users as local edge weights; EigenTrust then propagates trust from this node's seed set. Protocol seed identities are always included as hubs, with other well-known honest peers filling out the hub set; EigenTrust seed assignment is controlled separately.";
    ui.selectionBody.innerHTML = `
      <div class="selection-head">
        <span class="node-badge ${selected.side}">${nodeLabel(global)}</span>
        <strong>${selected.side === "honest" ? "Honest" : "Sybil"} node #${selected.index + 1}</strong>
        ${isCreator ? '<span class="tag creator">creator S001</span>' : ""}
        <span class="tag ${selected.side === "honest" ? "" : "sybil"}">${selected.side}</span>
        <span class="tag policy">${POLICY_LABELS[policy] || policy}</span>
        ${mode === "open" ? '<span class="tag policy">open observations</span>' : ""}
        ${mode === "combined" ? '<span class="tag policy">combined</span>' : ""}
        ${mode !== "open" ? `<span class="tag">${settings.hubPct}% hub · ${settings.reciprocityPct}% two-way · ${settings.infiltrationPct}% Sybil</span>` : ""}
        ${seeds.includes(global) ? '<span class="tag seed">self-seeded</span>' : ""}
      </div>
      <p class="selection-summary">${summary}</p>
      ${seedBlock}
      ${localBlock}
      ${scoredBlock}
      <p class="selection-note">${modeNote} ${seedNote} Click a chip to inspect that node.</p>`;
  }

  function renderRankingPanel() {
    if (!state.settings) return;
    const graph = state.graph;
    const H = graph.H;
    const N = graph.N;
    const selected = state.selected;
    const selectedGlobal = selected
      ? globalIndex(selected.side, selected.index)
      : null;
    let weights;
    let raw = null;
    if (selected) {
      const result = weightsForNode(selectedGlobal);
      weights = result.weights;
      raw = result.raw;
    } else {
      weights = averageHonestWeights();
    }
    const entries = [];
    for (let j = 0; j < N; j++) {
      if (weights[j] > 0) entries.push({ global: j, weight: weights[j] });
    }
    entries.sort((a, b) => b.weight - a.weight || a.global - b.global);
    const positive = entries.length;
    const topLimit = 20;
    let shown = entries.slice(0, topLimit);
    if (selected && selectedGlobal != null) {
      const idx = entries.findIndex((item) => item.global === selectedGlobal);
      if (idx >= topLimit) {
        shown = shown.concat([{ ...entries[idx], pinnedRank: idx + 1 }]);
      }
    }
    const observerResults = [];
    if (!raw) {
      for (let observer = 0; observer < H; observer++) {
        observerResults.push(weightsForNode(observer));
      }
    }
    const shareCache = new Map();
    const shareFor = (global) => {
      if (raw) return raw.x[global] || 0;
      let sum = 0;
      for (let observer = 0; observer < H; observer++) {
        sum += observerResults[observer].raw.x[global] || 0;
      }
      return H > 0 ? sum / H : 0;
    };
    const getShare = (global) => {
      let value = shareCache.get(global);
      if (value === undefined) {
        value = shareFor(global);
        shareCache.set(global, value);
      }
      return value;
    };
    const maxWeight = shown.length
      ? Math.max(...shown.map((item) => item.weight))
      : 1;
    let sybilShare = 0;
    if (selected) {
      sybilShare =
        raw.rawSybilMass /
        Math.max(1e-12, raw.rawHonestMass + raw.rawSybilMass);
    } else {
      let shareSum = 0;
      for (let observer = 0; observer < H; observer++) {
        const observerRaw = observerResults[observer].raw;
        const total =
          observerRaw.rawHonestMass + observerRaw.rawSybilMass;
        if (total > 0) shareSum += observerRaw.rawSybilMass / total;
      }
      sybilShare = H > 0 ? shareSum / H : 0;
    }
    let linkCount = graph.edgeCount;
    if (state.view === "seeds" && state.seedEdgeView === "seed") {
      linkCount = 0;
      for (let i = 0; i < N; i++) {
        linkCount += (state.nodeSeeds[i] || []).length;
      }
    }
    ui.rankingStats.textContent =
      `peers ${formatCount(N)} · links ${formatCount(linkCount)} · Sybils hold ${formatMassPercent(sybilShare)}`;
    if (shown.length === 0) {
      ui.rankingBody.innerHTML =
        '<p class="routing-empty">No positive-weight peers above the support cutoff.</p>';
      ui.rankingNote.textContent =
        "Lower Min support or adjust the seed weight to include more peers.";
      return;
    }
    ui.rankingBody.innerHTML = shown
      .map((item, i) => {
        const global = item.global;
        const { side, index } = nodeSideIndex(global);
        const rank = item.pinnedRank != null ? item.pinnedRank : i + 1;
        const isSel = selected && selectedGlobal === global;
        const share = getShare(global);
        const barPct = clamp((item.weight / maxWeight) * 100, 2, 100);
        let whiskerHtml = "";
        let rangeText = "selected observer view";
        if (!selected && H > 1) {
          let sum = 0;
          let sumSq = 0;
          for (let observer = 0; observer < H; observer++) {
            const value = observerResults[observer].weights[global] || 0;
            sum += value;
            sumSq += value * value;
          }
          const meanWeight = sum / H;
          if (meanWeight > 0) {
            const variance = Math.max(0, sumSq / H - meanWeight * meanWeight);
            const se = Math.sqrt(variance) / Math.sqrt(H);
            const scale =
              (item.weight / Math.max(1e-9, maxWeight) / meanWeight) * 100;
            const meanPct = (item.weight / maxWeight) * 100;
            const half = 1.96 * se * scale;
            const lo = clamp(meanPct - half, 0, 99.8);
            const hi = clamp(meanPct + half, 0, 99.8);
            whiskerHtml = `<span class="ranking-whisker" style="left:${lo.toFixed(1)}%;width:${Math.max(0, hi - lo).toFixed(1)}%"><b></b><b></b></span>`;
            rangeText = `95% CI ${formatWeightPercent(lo / 100)}–${formatWeightPercent(hi / 100)} relative`;
          }
        }
        const title = `${nodeLabel(global)} · rank ${rank} · relative score ${formatWeightPercent(item.weight / maxWeight)} · ${rangeText} · ${formatMassPercent(share)} of raw trust mass`;
        return `<button type="button" class="ranking-row${isSel ? " is-selected" : ""}" data-side="${side}" data-index="${index}" title="${title}">
          <span class="ranking-rank">${rank}</span>
          <span class="ranking-label ${side}">${nodeLabel(global)}</span>
          <span class="ranking-bar"><i style="width:${barPct.toFixed(1)}%"></i>${whiskerHtml}</span>
          <span class="ranking-score">${formatMassPercent(share)}</span>
        </button>`;
      })
      .join("");
    const observerWord =
      state.view === "seeds" ? "honest observers" : "honest nodes";
    const viewLabel = selected
      ? `${nodeLabel(selectedGlobal)} personalized view`
      : `Average across ${formatCount(H)} ${observerWord}`;
    const pinned = selected && shown.some((item) => item.pinnedRank != null);
    const spreadNote = selected
      ? "Single observer view — no cross-observer whisker."
      : H > 1
        ? `Bar = mean relative score; whisker = ±95% CI across ${formatCount(H)} ${observerWord}.`
        : "";
    ui.rankingNote.textContent =
      `${viewLabel} · top ${Math.min(topLimit, positive)} of ${formatCount(positive)} positive-weight peers${pinned ? ` · selected peer pinned below top ${topLimit}` : ""} · share is of raw trust mass. ${spreadNote} Click a row to inspect.`;
  }

  function renderRoutingPanel() {
    const selected = state.selected;
    const settings = state.settings;
    const K = settings.bucketSize;
    const viewVal = ui.routingAttackView.value;
    const attackView =
      viewVal === "fill" || viewVal === "eclipse" ? viewVal : "current";
    if (!selected) {
      ui.routingContext.textContent =
        attackView === "current" ? "" : `Attack model · ${attackView}`;
      const modelContext =
        state.view === "seeds"
          ? "current seed + observation lab scores"
          : `current Mode (${settings.mode})`;
      ui.routingBody.innerHTML =
        `<p class="routing-empty">Select any node to build its routing table under the ${modelContext}. Each of the ${BUCKET_COUNT} ring buckets holds up to K=${K} positive-weight nodes, ranked by that node's scores with ties broken by node ID; nodes below the support cutoff are ignored. Use Routing view to switch between the current IDs table and the hypothetical attack-model tables.</p>`;
      return;
    }
    const global = globalIndex(selected.side, selected.index);
    const result = weightsForNode(global);
    let table;
    let currentTable;
    if (attackView === "current") {
      table = buildRoutingTable(global, result.weights, true);
      currentTable = table;
    } else {
      const attacks = analyzeNodeAttacks(global, result.weights, true);
      table = attacks[attackView];
      currentTable = buildRoutingTable(global, result.weights, false);
    }
    const label = nodeLabel(global);
    const mode = settings.mode;
    const policyLabel =
      POLICY_LABELS[state.nodePolicies[global]] || "trust";
    const viewShort =
      attackView === "current" ? "current IDs" : `${attackView} model`;
    const context =
      state.view === "seeds"
        ? `local ${label} · seed lab · ${viewShort} · K=${K}`
        : mode === "open"
          ? `local ${label} · Open · ${viewShort} · K=${K}`
          : mode === "combined"
            ? `local ${label} · Combined ${settings.combineMethod} · ${viewShort} · K=${K}`
            : `local ${label} · ${policyLabel} · ${viewShort} · K=${K}`;
    ui.routingContext.textContent = context;
    const populated = BUCKET_COUNT - table.emptyBuckets;
    const tableShare =
      table.sybilShare != null ? table.sybilShare : table.share;
    const sybilPct =
      table.filled > 0 ? Math.round(tableShare * 100) : 0;
    const cellsHtml = table.cells
      .map((cell) => {
        let cls = "bucket-cell";
        let style = "";
        if (cell.size === 0) {
          cls += " empty";
        } else if (cell.honest === 0) {
          cls += cell.sybil === K ? " sybil-only captured" : " sybil-only";
        } else if (cell.sybil === 0) {
          cls += " honest";
        } else {
          cls += " mixed";
          const share = Math.round((cell.honest / cell.size) * 100);
          style = ` style="--honest-share:${share}%"`;
        }
        const title =
          cell.size === 0
            ? `Bucket ${cell.bucket}: empty`
            : `Bucket ${cell.bucket}: ${cell.honest} honest · ${cell.sybil} Sybil · ${cell.size}/${K} slots`;
        return `<span class="${cls}" title="${title}"${style}></span>`;
      })
      .join("");
    const honestSummary =
      populated === 0
        ? "No positive-weight nodes to place in buckets"
        : table.honestBuckets === populated
          ? `All ${populated} populated buckets include honest nodes`
          : `${table.honestBuckets} of ${populated} populated buckets include honest nodes`;
    const cutoffNote =
      settings.minSupportPct > 0
        ? ` Nodes below ${settings.minSupportPct}% of the strongest weight are excluded.`
        : "";
    const seeds = state.nodeSeeds[global] || [];
    const seedLabel =
      seeds.length === 0
        ? "uniform pre-trust over all peers"
        : `${formatCount(seeds.length)} seed ${seeds.length === 1 ? "peer" : "peers"}`;
    let scoreNote;
    if (state.view === "seeds") {
      scoreNote = `Seed lab ranks by personalized EigenTrust over service-observation links between routing-table/ping peers (α=${settings.alphaPct}%; seed set: ${seedLabel}; Sybils seed no one and rate observed Sybil peers at max 1.00).`;
    } else if (mode === "open") {
      scoreNote = `Open mode ranks by personalized EigenTrust over observation-based local trust weights (service quality × history maturity; Sybils ${settings.sybilArrivalPct}% late). Seed set: ${seedLabel} · seed weight α=${settings.alphaPct}%.`;
    } else if (mode === "combined") {
      scoreNote = `Combined mode ranks by personalized EigenTrust over local trust weights = ${combineLabel(settings.combineMethod, settings.trustWeightPct)} of explicit trust chosen by users (${topologyLabel(settings)}) and observed service weights (Sybils ${settings.sybilArrivalPct}% late). Seed set: ${seedLabel} · seed weight α=${settings.alphaPct}%.`;
    } else {
      scoreNote = `Trust mode ranks by personalized EigenTrust over explicit trust chosen by users (${topologyLabel(settings)}). Seed set: ${seedLabel} · seed weight α=${settings.alphaPct}%.`;
    }
    const currentPct = Math.round(currentTable.sybilShare * 100);
    let viewNote;
    if (attackView === "current") {
      viewNote = "Shows current IDs. Switch Routing view to Fill or Eclipse to see the hypothetical attacker-chosen ID layout used by the attack verdict.";
    } else if (attackView === "fill") {
      viewNote = `Fill model assumes the attacker places every positive-weight Sybil into ${label}'s empty ring buckets by choosing IDs; occupied buckets keep only honest entries. This is a hypothetical attacked table, not the current ID placement. Current table: ${formatCount(currentTable.sybilSlots)} / ${formatCount(currentTable.filled)} Sybil slots (${currentPct}%) · ${formatCount(currentTable.capturedBuckets)} captured buckets.`;
    } else {
      viewNote = `Eclipse model assumes the attacker spreads the highest-weight positive Sybils across ${label}'s occupied buckets by choosing IDs and ranks them against honest nodes by score. This is a hypothetical attacked table, not the current ID placement. Current table: ${formatCount(currentTable.sybilSlots)} / ${formatCount(currentTable.filled)} Sybil slots (${currentPct}%) · ${formatCount(currentTable.capturedBuckets)} captured buckets.`;
    }
    const baseNote =
      attackView === "current"
        ? `Only positive-weight nodes above the cutoff are inserted. Assumes ${label} hears from every such node and ranks each bucket by its current score, ties by node ID.`
        : "Model uses only positive-weight nodes above the cutoff.";
    const sybilSlotsLabel =
      attackView === "current" ? "Sybil slots" : "Modeled Sybil slots";
    ui.routingBody.innerHTML = `
      <div class="routing-main">
        <span>Sybil-only buckets (no honest)</span>
        <strong>${table.sybilOnlyBuckets} / ${populated}</strong>
        <span class="routing-main-label">${honestSummary}</span>
        <small>${formatCount(table.capturedBuckets)} captured (all ${K} Sybil) · ${formatCount(table.emptyBuckets)} empty buckets not counted</small>
      </div>
      <div class="routing-stats">
        <div class="routing-stat"><span>${sybilSlotsLabel}</span><strong>${formatCount(table.sybilSlots)} / ${formatCount(table.filled)} (${sybilPct}%)</strong></div>
        <div class="routing-stat"><span>Populated buckets</span><strong>${formatCount(populated)} / ${BUCKET_COUNT}</strong></div>
        <div class="routing-stat"><span>Populated with honest</span><strong>${formatCount(table.honestBuckets)} / ${formatCount(populated)}</strong></div>
        <div class="routing-stat"><span>Captured buckets</span><strong>${formatCount(table.capturedBuckets)}</strong></div>
      </div>
      <div class="bucket-grid-wrap">
        <div class="bucket-grid" role="img" aria-label="${table.sybilOnlyBuckets} of ${populated} populated buckets contain only Sybils; ${table.emptyBuckets} buckets are empty.">${cellsHtml}</div>
        <div class="bucket-grid-legend">
          <span><i class="bucket-swatch empty"></i>empty</span>
          <span><i class="bucket-swatch honest"></i>honest</span>
          <span><i class="bucket-swatch mixed"></i>mixed</span>
          <span><i class="bucket-swatch sybil-only"></i>Sybil-only</span>
          <span><i class="bucket-swatch captured"></i>captured</span>
        </div>
      </div>
      <p class="routing-note">${viewNote} ${baseNote} ${scoreNote}${cutoffNote}</p>`;
  }

  // ---------- rebuild and events ----------

  function renderProtocolSeedList() {
    const seeds = state.protocolSeeds || [];
    ui.protocolSeedList.innerHTML =
      seeds.length > 0
        ? seeds
            .map((seed) =>
              chipHtml(
                seed,
                "seed-chip",
                "★",
                `${nodeLabel(seed)} is a protocol bootstrap seed`,
              ),
            )
            .join("")
        : '<span class="more-note">No protocol seeds</span>';
  }

  function renderSeedGlobalList(seeds) {
    ui.seedGlobalList.innerHTML =
      seeds.length > 0
        ? seeds
            .map((seed) =>
              chipHtml(
                seed,
                "seed-chip global-seed",
                "★G",
                `${nodeLabel(seed)} is a global bootstrap seed identity`,
              ),
            )
            .join("")
        : '<span class="more-note">No global seeds</span>';
  }

  function seedSummaryText(graph) {
    const H = graph.H;
    const stats = graph.seedStats;
    const unique = new Set();
    for (let i = 0; i < H; i++) {
      unique.add(seedKey(state.nodeSeeds[i] || []));
    }
    const advantageBits = [];
    if (stats.memoryRounds > 1 || stats.sybilHistory < stats.memoryRounds) {
      advantageBits.push(
        `memory ${stats.memoryRounds}r · Sybil history ${stats.sybilHistory}r`,
      );
    }
    if (stats.sybilQualityGapPct > 0) {
      advantageBits.push(`Sybil quality −${stats.sybilQualityGapPct} pts`);
    }
    if (stats.sybilFailurePct > 0) {
      advantageBits.push(`Sybil failures ${stats.sybilFailurePct}%`);
    }
    if (stats.honestObsBiasPct > 0) {
      advantageBits.push(`honest peer bias ${stats.honestObsBiasPct}%`);
    }
    return [
      `${formatCount(H)} honest observers`,
      `avg ${stats.avgSeedSize.toFixed(1)} seeds/node`,
      `${formatCount(stats.noSeedHonest)} no-seed (${formatMassPercent(H > 0 ? stats.noSeedHonest / H : 0)}) → uniform over all ${formatCount(graph.N)}`,
      `avg ${stats.avgFriends.toFixed(1)} local friends`,
      `${formatCount(stats.sybilSeedNodes)} honest→Sybil seed${stats.sybilSeedNodes === 1 ? "" : "s"}`,
      `avg ${stats.avgHonestObs.toFixed(1)} observation links/node`,
      ...advantageBits,
      `${formatCount(unique.size)} unique seed sets`,
    ].join(" · ");
  }

  function rebuildSeeds() {
    cancelScheduledUpdate();
    resetCanvasInteraction();
    const settings = readSeedSettings();
    const graph = generateSeedGraph(settings);
    ensureIds(settings);
    state.settings = settings;
    state.graph = graph;
    state.protocolSeeds = graph.globalSeeds || [];
    state.nodeSeeds = graph.nodeSeeds;
    state.nodePolicies = new Array(graph.N).fill("seed-lab");
    state.policyCounts = [0, 0, 0, 0];
    renderSeedGlobalList(graph.globalSeeds || []);
    const sim = state.seedSim;
    let layoutReset = false;
    if (
      !state.honestPositions ||
      state.honestPositions.length !== settings.honest
    ) {
      state.honestPositions = makeLayout(settings.honest, "honest");
      layoutReset = true;
    }
    if (
      !state.sybilPositions ||
      state.sybilPositions.length !== settings.sybilCount
    ) {
      state.sybilPositions = makeLayout(settings.sybilCount, "sybil");
      layoutReset = true;
    }
    if (layoutReset && sim.buffer) {
      sim.buffer.vx.fill(0);
      sim.buffer.vy.fill(0);
    }
    state.graphVersion++;
    state.seedRenderCache = null;
    state.seedPreTrustCache = null;
    clearSolveCaches();
    if (state.selected) {
      if (
        (state.selected.side === "honest" &&
          state.selected.index >= settings.honest) ||
        (state.selected.side === "sybil" &&
          state.selected.index >= settings.sybilCount)
      ) {
        state.selected = null;
      }
    }
    syncSeedControlOutputs(settings);
    ui.seedSummary.textContent = seedSummaryText(graph);
    const stats = graph.seedStats;
    const historyBit =
      stats.memoryRounds > 1 || stats.sybilHistory < stats.memoryRounds
        ? ` · memory ${stats.memoryRounds}r / Sybil history ${stats.sybilHistory}r`
        : "";
    ui.honestPaneSub.textContent = `${formatCount(settings.honest)} nodes · avg ${stats.avgSeedSize.toFixed(1)} seeds/node · avg ${stats.avgHonestObs.toFixed(1)} observation links/node${historyBit} · ${formatCount(stats.noSeedHonest)} no-seed`;
    const disadvantageBits = [];
    if (stats.sybilQualityGapPct > 0) {
      disadvantageBits.push(`quality −${stats.sybilQualityGapPct} pts`);
    }
    if (stats.sybilFailurePct > 0) {
      disadvantageBits.push(`${stats.sybilFailurePct}% failures`);
    }
    if (stats.honestObsBiasPct > 0) {
      disadvantageBits.push(`honest bias ${stats.honestObsBiasPct}%`);
    }
    ui.sybilPaneSub.textContent =
      settings.sybilCount === 0
        ? "0 Sybil identities"
        : `${formatCount(settings.sybilCount)} Sybil ${settings.sybilCount === 1 ? "identity" : "identities"} · one entity · no seeds · observed Sybil peers at max 1.00${disadvantageBits.length ? ` · ${disadvantageBits.join(" · ")}` : ""}`;
    ui.canvas.setAttribute(
      "aria-label",
      `Seed and observation lab: ${formatCount(settings.honest)} honest observer nodes and ${formatCount(settings.sybilCount)} Sybil identities in one force-directed graph. Node size and opacity encode personalized EigenTrust score; select a node to inspect its seeds and service observations.`,
    );
    renderQualityPanel();
    renderSelection();
    renderRoutingPanel();
    renderRankingPanel();
    draw();
    sim.heat = Math.max(sim.heat, 0.9);
    if (!sim.reducedMotion && seedForceAnyEligible()) {
      wakeSeedAnimation();
    }
  }

  let scheduledUpdate = null;

  function cancelScheduledUpdate() {
    if (scheduledUpdate !== null) {
      clearTimeout(scheduledUpdate);
      scheduledUpdate = null;
    }
  }

  function scheduleUpdate(fn, delay) {
    cancelScheduledUpdate();
    scheduledUpdate = setTimeout(() => {
      scheduledUpdate = null;
      fn();
    }, delay);
  }

  function previewControlOutputs() {
    if (state.view === "seeds") {
      syncSeedControlOutputs(readSeedSettings());
      return;
    }
    syncControlOutputs(readSettings());
  }

  function bindLiveRange(input, update) {
    input.addEventListener("input", () => {
      previewControlOutputs();
      scheduleUpdate(update, 140);
    });
    input.addEventListener("change", () => {
      previewControlOutputs();
      scheduleUpdate(update, 0);
    });
  }

  function rebuild() {
    cancelScheduledUpdate();
    resetCanvasInteraction();
    if (state.view === "seeds") {
      rebuildSeeds();
      return;
    }
    const settings = readSettings();
    const protocolSeeds = chooseProtocolSeeds(
      settings.honest,
      settings.protocolSeedCount,
    );
    const graph = generateGraph(settings, protocolSeeds);
    ensureIds(settings);
    const seedInfo = allocateSeeds(settings, graph, protocolSeeds);
    state.settings = settings;
    state.graph = graph;
    state.protocolSeeds = seedInfo.protocolSeeds;
    state.nodeSeeds = seedInfo.nodeSeeds;
    state.nodePolicies = seedInfo.nodePolicies;
    state.policyCounts = seedInfo.policyCounts;
    renderProtocolSeedList();
    const sim = state.seedSim;
    let layoutReset = false;
    if (
      !state.honestPositions ||
      state.honestPositions.length !== settings.honest
    ) {
      state.honestPositions = makeLayout(settings.honest, "honest");
      layoutReset = true;
    }
    if (
      !state.sybilPositions ||
      state.sybilPositions.length !== settings.sybilCount
    ) {
      state.sybilPositions = makeLayout(settings.sybilCount, "sybil");
      layoutReset = true;
    }
    if (layoutReset && sim.buffer) {
      sim.buffer.vx.fill(0);
      sim.buffer.vy.fill(0);
    }
    state.graphVersion++;
    state.seedRenderCache = null;
    state.seedPreTrustCache = null;
    clearSolveCaches();
    if (state.selected) {
      if (
        (state.selected.side === "honest" &&
          state.selected.index >= settings.honest) ||
        (state.selected.side === "sybil" &&
          state.selected.index >= settings.sybilCount)
      ) {
        state.selected = null;
      }
    }
    syncControlOutputs(settings);
    if (settings.mode === "open") {
      ui.honestPaneSub.textContent = `${formatCount(settings.honest)} nodes · open observation trust · degree ~${graph.meanDegree.toFixed(1)}`;
      ui.sybilPaneSub.textContent =
        settings.sybilCount === 0
          ? "0 Sybil identities"
          : `${formatCount(settings.sybilCount)} Sybil ${settings.sybilCount === 1 ? "identity" : "identities"} · ${settings.sybilArrivalPct}% late arrivals`;
    } else {
      const avgDegree = graph.edgeCount / Math.max(1, graph.N);
      ui.honestPaneSub.textContent = `${formatCount(settings.honest)} nodes · explicit trust · hub ${settings.hubPct}% · ${settings.reciprocityPct}% two-way · ${settings.infiltrationPct}% Sybil · degree ~${avgDegree.toFixed(1)}`;
      ui.sybilPaneSub.textContent =
        settings.sybilCount === 0
          ? "0 Sybil identities"
          : `${formatCount(settings.sybilCount)} Sybil ${settings.sybilCount === 1 ? "identity" : "identities"} · one entity pretending honest`;
    }
    ui.canvas.setAttribute(
      "aria-label",
      `${settings.mode} trust network: ${formatCount(settings.honest)} honest nodes on top and ${formatCount(settings.sybilCount)} Sybil nodes below. Node opacity encodes EigenTrust score; select a node to see its personalized view.`,
    );
    renderQualityPanel();
    renderSelection();
    renderRoutingPanel();
    renderRankingPanel();
    draw();
    sim.heat = Math.max(sim.heat, 0.9);
    if (!sim.reducedMotion && seedForceAnyEligible()) {
      wakeSeedAnimation();
    }
  }

  function updateAlpha() {
    cancelScheduledUpdate();
    if (!state.settings) return rebuild();
    const alphaPct = clampInt(ui.alpha.value, 1, 100, ALPHA_DEFAULT);
    if (state.settings.alphaPct === alphaPct) return;
    state.settings = { ...state.settings, alphaPct };
    clearSolveCaches();
    syncControlOutputs(state.settings);
    renderQualityPanel();
    renderSelection();
    renderRoutingPanel();
    renderRankingPanel();
    draw();
    wakeSeedAnimation();
  }

  function updateSeedAlpha() {
    cancelScheduledUpdate();
    if (!state.settings || state.view !== "seeds") return rebuild();
    const alphaPct = clampInt(ui.seedAlpha.value, 1, 100, ALPHA_DEFAULT);
    if (state.settings.alphaPct === alphaPct) {
      syncSeedControlOutputs(state.settings);
      return;
    }
    state.settings = { ...state.settings, alphaPct };
    clearSolveCaches();
    syncSeedControlOutputs(state.settings);
    renderQualityPanel();
    renderSelection();
    renderRoutingPanel();
    renderRankingPanel();
    draw();
    wakeSeedAnimation();
  }

  function updateMinSupport() {
    cancelScheduledUpdate();
    if (!state.settings) return rebuild();
    const minSupportPct = clampInt(ui.minSupport.value, 0, 50, 1);
    if (state.settings.minSupportPct === minSupportPct) return;
    state.settings = { ...state.settings, minSupportPct };
    state.resultCache = new Map();
    state.aggregateCache = { key: "", value: null };
    state.seedAggregateCache = { key: "", value: null };
    state.averageWeightsCache = { key: "", weights: null };
    if (state.view === "seeds") syncSeedControlOutputs(state.settings);
    else syncControlOutputs(state.settings);
    renderQualityPanel();
    renderSelection();
    renderRoutingPanel();
    renderRankingPanel();
    draw();
    wakeSeedAnimation();
  }

  function selectNode(side, index) {
    if (!state.settings) return;
    if (side === "honest" && (index < 0 || index >= state.settings.honest)) return;
    if (side === "sybil" && (index < 0 || index >= state.settings.sybilCount)) return;
    state.selected = { side, index };
    renderQualityPanel();
    renderSelection();
    renderRoutingPanel();
    renderRankingPanel();
    draw();
    wakeSeedAnimation();
  }

  function clearSelection() {
    if (!state.selected) return;
    state.selected = null;
    renderQualityPanel();
    renderSelection();
    renderRoutingPanel();
    renderRankingPanel();
    draw();
    wakeSeedAnimation();
  }

  function findSeedGlobalAt(clientX, clientY) {
    if (!state.settings || !state.graph) return null;
    const rect = ui.canvas.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;
    const x = clientX - rect.left;
    const y = clientY - rect.top;
    if (x < 0 || y < 0 || x > rect.width || y > rect.height) return null;
    const geo = seedGeometryFor(rect.width, rect.height);
    const radii = state.seedSim.radii;
    const N = state.graph.N;
    let best = null;
    let bestDistSq = Infinity;
    for (let g = 0; g < N; g++) {
      const p = seedPointForGlobal(g, geo);
      let radius = 4;
      if (radii && radii.honest && radii.sybil) {
        const r = seedRadiusForGlobal(g, radii);
        if (Number.isFinite(r)) radius = r;
      }
      const threshold = Math.max(radius, 12) + 4;
      const dx = p.x - x;
      const dy = p.y - y;
      const distSq = dx * dx + dy * dy;
      if (distSq <= threshold * threshold && distSq < bestDistSq) {
        bestDistSq = distSq;
        best = g;
      }
    }
    return best;
  }

  function resetCanvasInteraction() {
    if (seedDrag && typeof ui.canvas.releasePointerCapture === "function") {
      try {
        ui.canvas.releasePointerCapture(seedDrag.pointerId);
      } catch {}
    }
    seedDrag = null;
    state.hoverGlobal = null;
    ui.canvas.style.cursor = "default";
  }

  function requestCanvasRedraw() {
    const sim = state.seedSim;
    if (sim.frame) return;
    if (!sim.reducedMotion && sim.heat > 0.02 && seedForceAnyEligible()) {
      wakeSeedAnimation();
      return;
    }
    draw();
  }

  function moveDraggedNode(clientX, clientY) {
    if (!seedDrag || !state.settings || !state.graph) return;
    const rect = ui.canvas.getBoundingClientRect();
    const geo = seedGeometryFor(rect.width, rect.height);
    const plot = geo.plotRect;
    const radii = state.seedSim.radii;
    let radius = 4;
    if (radii && radii.honest && radii.sybil) {
      const r = seedRadiusForGlobal(seedDrag.global, radii);
      if (Number.isFinite(r)) radius = r;
    }
    const margin = radius + 3;
    const minX = plot.x + margin;
    const maxX = Math.max(minX, plot.x + plot.w - margin);
    const minY = plot.y + margin;
    const maxY = Math.max(minY, plot.y + plot.h - margin);
    const x = clamp(clientX - rect.left + seedDrag.offsetX, minX, maxX);
    const y = clamp(clientY - rect.top + seedDrag.offsetY, minY, maxY);
    const H = state.settings.honest;
    const pos =
      seedDrag.global < H
        ? state.honestPositions[seedDrag.global]
        : state.sybilPositions[seedDrag.global - H];
    pos.x = clamp((x - plot.x) / plot.w, 0, 1);
    pos.y = clamp((y - plot.y) / plot.h, 0, 1);
  }

  function endSeedDrag(event) {
    if (
      !seedDrag ||
      (event &&
        event.pointerId !== undefined &&
        event.pointerId !== seedDrag.pointerId)
    ) {
      return;
    }
    const drag = seedDrag;
    seedDrag = null;
    if (drag.moved) {
      suppressCanvasClickUntil = performance.now() + 350;
    }
    if (typeof ui.canvas.releasePointerCapture === "function") {
      try {
        ui.canvas.releasePointerCapture(drag.pointerId);
      } catch {}
    }
    if (!state.settings) {
      ui.canvas.style.cursor = "default";
      return;
    }
    if (event && event.pointerType === "touch") {
      state.hoverGlobal = null;
      ui.canvas.style.cursor = "default";
      draw();
      return;
    }
    const hit = event ? findSeedGlobalAt(event.clientX, event.clientY) : null;
    if (state.hoverGlobal !== hit) {
      state.hoverGlobal = hit;
      requestCanvasRedraw();
    }
    ui.canvas.style.cursor = hit == null ? "default" : "grab";
    if (drag.moved && !state.seedSim.reducedMotion) wakeSeedAnimation();
  }

  function tidySeedLayout() {
    if (!state.settings || !state.graph) return;
    resetCanvasInteraction();
    const scatter = (positions) => {
      for (const pos of positions) {
        pos.x = clamp(0.5 + (Math.random() - 0.5) * 0.62, 0.04, 0.96);
        pos.y = clamp(0.5 + (Math.random() - 0.5) * 0.62, 0.04, 0.96);
      }
    };
    scatter(state.honestPositions);
    scatter(state.sybilPositions);
    const sim = state.seedSim;
    if (sim.buffer) {
      sim.buffer.vx.fill(0);
      sim.buffer.vy.fill(0);
    }
    sim.heat = 1;
    draw();
    if (!sim.reducedMotion) wakeSeedAnimation();
  }

  function syncSeedEdgeViewChrome() {
    const seedsView = state.view === "seeds";
    for (const input of ui.edgeViewInputs) {
      input.checked = input.value === state.seedEdgeView;
    }
    if (ui.edgeViewField) ui.edgeViewField.hidden = !seedsView;
    const seedMode = seedsView && state.seedEdgeView === "seed";
    const obsMode = !seedMode;
    if (ui.legendObsHonest) ui.legendObsHonest.hidden = !obsMode;
    if (ui.legendObsSybil) ui.legendObsSybil.hidden = !obsMode;
    if (ui.legendSeedEdge) ui.legendSeedEdge.hidden = !seedMode;
  }

  function setView(view) {
    const next = view === "seeds" ? "seeds" : "explorer";
    if (state.view === next && state.settings) return;
    cancelScheduledUpdate();
    stopSeedAnimation();
    resetCanvasInteraction();
    state.view = next;
    if (ui.stagePanel) {
      ui.stagePanel.classList.toggle("seeds-view", next === "seeds");
    }
    syncSeedEdgeViewChrome();
    for (const tab of ui.viewTabs) {
      const active = tab.dataset.view === next;
      tab.classList.toggle("is-active", active);
      tab.setAttribute("aria-selected", active ? "true" : "false");
      tab.tabIndex = active ? 0 : -1;
    }
    if (ui.explorerForm) ui.explorerForm.hidden = next !== "explorer";
    if (ui.seedForm) ui.seedForm.hidden = next !== "seeds";
    if (ui.rankingPanel) ui.rankingPanel.hidden = false;
    if (ui.dominancePresets) ui.dominancePresets.hidden = next !== "seeds";
    if (ui.qualityHeading) {
      ui.qualityHeading.textContent =
        next === "seeds"
          ? "Seed + observation outcome"
          : "Solution quality at a glance";
    }
    if (ui.legendHonestEdge) {
      ui.legendHonestEdge.textContent =
        next === "seeds" ? "honest observation" : "honest local trust";
    }
    if (ui.legendSybilEdge) {
      ui.legendSybilEdge.textContent =
        next === "seeds" ? "Sybil observation / max" : "Sybil local trust";
    }
    if (ui.legendScoreKey) {
      ui.legendScoreKey.textContent = "size & opacity = EigenTrust score";
    }
    if (ui.legendObsHonest) {
      ui.legendObsHonest.title =
        next === "seeds"
          ? "Curved lines are service-observation local trust links between routing-table/ping peers; width and opacity scale with normalized local trust share. Select a node to highlight its outgoing links and show seed rings."
          : "Curved arrows are explicit-trust links chosen by users (hub/spoke and peer trust). Width and opacity scale with trust weight. Select a node to highlight incoming and outgoing trust.";
    }
    if (ui.legendObsSybil) {
      ui.legendObsSybil.title =
        next === "seeds"
          ? "Curved lines are service-observation local trust links; Sybil nodes rate observed Sybil peers at max 1.00. Select a node to highlight its outgoing links."
          : "Curved arrows are explicit-trust links from Sybil identities; Sybils spend trust only inside their own cluster. Select a node to highlight incoming and outgoing trust.";
    }
    if (ui.brandSubtitle) {
      ui.brandSubtitle.textContent =
        next === "seeds"
          ? "EigenTrust · subjective seeds · service observations · Sybil collusion"
          : "EigenTrust · explicit trust · service observations · Sybil exposure";
    }
    state.selected = null;
    rebuild();
  }

  function bindMaturityDeactivation(input, view) {
    const deactivate = () => markMaturityCustom(view);
    input.addEventListener("input", deactivate);
    input.addEventListener("change", deactivate);
  }

  function bindMaturityHonest(input, view) {
    const update = (delay) => {
      if (state.maturityActive[view]) {
        applyMaturityProfile(view, input.value);
      }
      previewControlOutputs();
      scheduleUpdate(rebuild, delay);
    };
    input.addEventListener("input", () => update(140));
    input.addEventListener("change", () => update(0));
  }

  function bindMaturityInputs(inputs, view) {
    for (const input of inputs) {
      input.addEventListener("change", () => {
        if (!input.checked) return;
        if (input.value === "maturity") {
          state.maturityActive[view] = true;
          const honestInput = view === "explorer" ? ui.honest : ui.seedHonest;
          applyMaturityProfile(view, honestInput.value);
          rebuild();
        } else {
          state.maturityActive[view] = false;
          const settings =
            view === "explorer" ? readSettings() : readSeedSettings();
          syncMaturityChrome(view, settings);
        }
      });
    }
  }

  for (const input of [
    ui.mult,
    ui.protocolSeeds,
    ui.extraSeeds,
    ui.po,
    ui.pe,
    ui.d,
    ui.n,
    ui.bucketK,
  ]) {
    bindLiveRange(input, rebuild);
  }
  bindMaturityHonest(ui.honest, "explorer");
  for (const input of [
    ui.protocolSeeds,
    ui.extraSeeds,
    ui.po,
    ui.pe,
    ui.d,
    ui.n,
  ]) {
    bindMaturityDeactivation(input, "explorer");
  }
  bindMaturityInputs(ui.explorerMaturityInputs, "explorer");
  bindLiveRange(ui.alpha, updateAlpha);
  bindLiveRange(ui.minSupport, updateMinSupport);
  for (const input of [
    ui.seedMult,
    ui.seedGlobalCount,
    ui.seedGlobalDrop,
    ui.seedFriends,
    ui.seedReciprocity,
    ui.seedSybilSeeds,
    ui.seedPings,
    ui.seedMemory,
    ui.seedHistory,
    ui.seedSybilQuality,
    ui.seedSybilFailure,
    ui.seedHonestBias,
  ]) {
    bindLiveRange(input, rebuild);
  }
  bindMaturityHonest(ui.seedHonest, "seeds");
  for (const input of [
    ui.seedGlobalCount,
    ui.seedGlobalDrop,
    ui.seedFriends,
    ui.seedReciprocity,
  ]) {
    bindMaturityDeactivation(input, "seeds");
  }
  bindMaturityInputs(ui.seedMaturityInputs, "seeds");
  bindLiveRange(ui.seedAlpha, updateSeedAlpha);
  for (const btn of ui.dominanceBtns) {
    btn.addEventListener("click", () => {
      if (state.view !== "seeds") return;
      const value = Number(btn.dataset.mult);
      if (!Number.isFinite(value)) return;
      ui.seedMult.value = String(indexForMultiplier(value));
      rebuild();
    });
  }
  for (const btn of ui.seedPresetBtns) {
    btn.addEventListener("click", () => {
      if (state.view !== "seeds") return;
      const preset = SEED_DISADVANTAGE_PRESETS[btn.dataset.preset];
      if (!preset) return;
      ui.seedMemory.value = String(preset.memory);
      ui.seedHistory.value = String(preset.history);
      ui.seedSybilQuality.value = String(preset.gap);
      ui.seedSybilFailure.value = String(preset.failure);
      ui.seedHonestBias.value = String(preset.bias);
      rebuild();
    });
  }
  for (const input of ui.edgeViewInputs) {
    input.addEventListener("change", () => {
      if (!input.checked) return;
      state.seedEdgeView = input.value === "seed" ? "seed" : "observed";
      stopSeedAnimation();
      state.seedSim.heat = 0;
      syncSeedEdgeViewChrome();
      if (state.view === "seeds" && state.settings) {
        renderRankingPanel();
        drawSeeds();
      }
    });
  }
  for (const tab of ui.viewTabs) {
    tab.addEventListener("click", () => setView(tab.dataset.view));
    tab.addEventListener("keydown", (event) => {
      if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
      event.preventDefault();
      const idx = ui.viewTabs.indexOf(tab);
      const delta = event.key === "ArrowRight" ? 1 : -1;
      const next =
        ui.viewTabs[(idx + delta + ui.viewTabs.length) % ui.viewTabs.length];
      next.focus();
      setView(next.dataset.view);
    });
  }
  ui.scoreMode.addEventListener("change", rebuild);
  for (const input of ui.topologyPresetInputs) {
    input.addEventListener("change", () => {
      if (!input.checked) return;
      markMaturityCustom("explorer");
      const preset = TOPOLOGY_PRESETS[input.value];
      if (!preset) {
        rebuild();
        return;
      }
      ui.hub.value = String(preset.hubPct);
      ui.reciprocity.value = String(preset.reciprocityPct);
      ui.infiltration.value = String(preset.infiltrationPct);
      rebuild();
    });
  }
  bindMaturityDeactivation(ui.hub, "explorer");
  bindMaturityDeactivation(ui.reciprocity, "explorer");
  bindLiveRange(ui.hub, rebuild);
  bindLiveRange(ui.infiltration, rebuild);
  bindLiveRange(ui.reciprocity, rebuild);
  ui.arrivalPreset.addEventListener("change", () => {
    if (ui.arrivalPreset.value === "early") ui.sybilArrival.value = "0";
    else if (ui.arrivalPreset.value === "mixed") ui.sybilArrival.value = "50";
    else if (ui.arrivalPreset.value === "late") ui.sybilArrival.value = "100";
    rebuild();
  });
  bindLiveRange(ui.sybilArrival, rebuild);
  ui.combineMethod.addEventListener("change", rebuild);
  bindLiveRange(ui.trustWeight, rebuild);

  for (const input of ui.presetInputs) {
    input.addEventListener("change", () => {
      if (!input.checked) return;
      markMaturityCustom("explorer");
      const preset = PRESETS[input.value];
      if (!preset) {
        rebuild();
        return;
      }
      ui.po.value = String(preset.po);
      ui.pe.value = String(preset.pe);
      ui.d.value = String(preset.d);
      ui.n.value = String(preset.n);
      ui.protocolSeeds.value = String(preset.protocolSeeds);
      ui.extraSeeds.value = String(preset.extraSeeds);
      ui.alpha.value = String(preset.alpha);
      rebuild();
    });
  }

  ui.routingAttackView.addEventListener("change", () => {
    if (state.settings) renderRoutingPanel();
  });

  ui.clearSelection.addEventListener("click", clearSelection);
  if (ui.tidyLayout) {
    ui.tidyLayout.addEventListener("click", tidySeedLayout);
  }

  function handleNodeChipClick(event) {
    const chip = event.target.closest(".target-chip");
    if (!chip) return;
    const side = chip.dataset.side;
    const index = Number.parseInt(chip.dataset.index, 10);
    if (!Number.isFinite(index)) return;
    if (chip.dataset.attack === "fill" || chip.dataset.attack === "eclipse") {
      ui.routingAttackView.value = chip.dataset.attack;
    } else {
      ui.routingAttackView.value = "current";
    }
    selectNode(side, index);
  }
  ui.selectionBody.addEventListener("click", handleNodeChipClick);
  ui.qualityGrid.addEventListener("click", handleNodeChipClick);
  if (ui.rankingBody) {
    ui.rankingBody.addEventListener("click", (event) => {
      const row = event.target.closest(".ranking-row");
      if (!row) return;
      const side = row.dataset.side;
      const index = Number.parseInt(row.dataset.index, 10);
      if (!Number.isFinite(index)) return;
      ui.routingAttackView.value = "current";
      selectNode(side, index);
    });
  }
  ui.protocolSeedList.addEventListener("click", handleNodeChipClick);
  if (ui.seedGlobalList) {
    ui.seedGlobalList.addEventListener("click", handleNodeChipClick);
  }

  ui.canvas.addEventListener("pointerdown", (event) => {
    if (!state.settings || event.button !== 0) return;
    const global = findSeedGlobalAt(event.clientX, event.clientY);
    if (global == null) return;
    const rect = ui.canvas.getBoundingClientRect();
    const geo = seedGeometryFor(rect.width, rect.height);
    const p = seedPointForGlobal(global, geo);
    seedDrag = {
      global,
      pointerId: event.pointerId,
      startClientX: event.clientX,
      startClientY: event.clientY,
      offsetX: p.x - (event.clientX - rect.left),
      offsetY: p.y - (event.clientY - rect.top),
      moved: false,
    };
    if (typeof ui.canvas.setPointerCapture === "function") {
      try {
        ui.canvas.setPointerCapture(event.pointerId);
      } catch {}
    }
  });

  ui.canvas.addEventListener("pointermove", (event) => {
    if (seedDrag && event.pointerId === seedDrag.pointerId) {
      if (!seedDrag.moved) {
        const dx = event.clientX - seedDrag.startClientX;
        const dy = event.clientY - seedDrag.startClientY;
        if (Math.hypot(dx, dy) > 5) seedDrag.moved = true;
      }
      if (seedDrag.moved) {
        moveDraggedNode(event.clientX, event.clientY);
        state.hoverGlobal = seedDrag.global;
        ui.canvas.style.cursor = "grabbing";
        state.seedSim.heat = Math.max(state.seedSim.heat, 0.3);
        if (!state.seedSim.reducedMotion) wakeSeedAnimation();
        draw();
      }
      return;
    }
    if (event.pointerType === "touch") return;
    const global = findSeedGlobalAt(event.clientX, event.clientY);
    ui.canvas.style.cursor = global == null ? "default" : "grab";
    if (global !== state.hoverGlobal) {
      state.hoverGlobal = global;
      requestCanvasRedraw();
    }
  });

  ui.canvas.addEventListener("pointerup", endSeedDrag);
  ui.canvas.addEventListener("pointercancel", endSeedDrag);

  ui.canvas.addEventListener("pointerleave", () => {
    if (seedDrag) return;
    if (state.hoverGlobal !== null) {
      state.hoverGlobal = null;
      requestCanvasRedraw();
    }
    ui.canvas.style.cursor = "default";
  });

  ui.canvas.addEventListener("click", (event) => {
    if (performance.now() < suppressCanvasClickUntil) return;
    const global = findSeedGlobalAt(event.clientX, event.clientY);
    if (global == null) {
      clearSelection();
      return;
    }
    const hit = nodeSideIndex(global);
    if (
      state.selected &&
      state.selected.side === hit.side &&
      state.selected.index === hit.index
    ) {
      clearSelection();
      return;
    }
    ui.routingAttackView.value = "current";
    selectNode(hit.side, hit.index);
  });

  window.addEventListener("keydown", (event) => {
    if (event.key === "Escape") clearSelection();
  });

  if ("ResizeObserver" in window) {
    const observer = new ResizeObserver(() => {
      if (!state.settings) return;
      draw();
      if (!state.seedSim.reducedMotion) wakeSeedAnimation();
    });
    observer.observe(ui.canvas);
  } else {
    window.addEventListener("resize", () => {
      if (!state.settings) return;
      draw();
      if (!state.seedSim.reducedMotion) wakeSeedAnimation();
    });
  }

  setView("explorer");
})();

const $ = (id) => document.getElementById(id);

const ui = {
  controls: $("controls"),
  nodes: $("nodes"),
  sybils: $("sybils"),
  buckets: $("buckets"),
  k: $("k"),
  alpha: $("alpha"),
  seeds: $("seeds"),
  jitter: $("jitter"),
  replyDelay: $("reply-delay"),
  loss: $("loss"),
  duplicate: $("duplicate"),
  sweepRuns: $("sweep-runs"),
  scheduleSeed: $("schedule-seed"),
  latency: $("latency"),
  maintenanceMinutes: $("maintenance-minutes"),
  run: $("run"),
  status: $("status"),
  statTime: $("stat-time"),
  statNodes: $("stat-nodes"),
  statFull: $("stat-full"),
  statAverage: $("stat-average"),
  statEvents: $("stat-events"),
  attackBrief: $("attack-brief"),
  graph: $("graph"),
  targetReadout: $("target-readout"),
  clearTarget: $("clear-target"),
  inspector: $("inspector"),
  queryPanel: $("query-panel"),
  play: $("play"),
  back: $("back"),
  forward: $("forward"),
  scrubber: $("scrubber"),
  frameCounter: $("frame-counter"),
  speed: $("speed"),
  eventDetail: $("event-detail"),
  eventList: $("event-list"),
};

function selectedScenario() {
  return document.querySelector('input[name="scenario"]:checked')?.value ?? "bootstrap";
}

const state = {
  sim: null,
  frame: -1,
  nodeStates: new Map(),
  onlineActors: new Set(),
  nodeSnapshots: new Map(),
  snapshotInterval: 256,
  selectedActor: null,
  playing: false,
  timer: null,
  idToLabel: new Map(),
  labelToActor: new Map(),
  actorsById: new Map(),
  queryTarget: null,
  queryTargetFraction: null,
  queryPreview: null,
  queryFocusActor: null,
  queryFocusRound: null,
  queryFocusInitial: false,
  previewSeq: 0,
  previewTimer: null,
  previewAbort: null,
  previewError: null,
  frameDetails: new Map(),
  detailWanted: null,
  detailTimer: null,
  detailLoading: false,
  hoveredActor: null,
  hoveredBucket: null,
};

const SVG_WIDTH = 760;
const SVG_HEIGHT = 560;
const GRAPH_CENTER_X = SVG_WIDTH / 2;
const GRAPH_CENTER_Y = SVG_HEIGHT / 2 - 4;

function escapeHtml(value) {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#039;");
}

function shortHex(value, length = 12) {
  const text = String(value);
  return text.length > length ? `${text.slice(0, length)}…` : text;
}

function formatTime(value) {
  if (typeof value === "number") return `${value} ms`;
  if (value && typeof value === "object" && "secs" in value && "nanos" in value) {
    const secs = Number(value.secs) || 0;
    const nanos = Number(value.nanos) || 0;
    const totalMs = secs * 1000 + nanos / 1e6;
    if (totalMs === 0) return "0 ms";
    if (totalMs >= 1000) return `${Number((totalMs / 1000).toFixed(3))} s`;
    if (totalMs >= 1) return `${Number(totalMs.toFixed(3))} ms`;
    return `${Number((totalMs * 1000).toFixed(3))} µs`;
  }
  return String(value ?? "–");
}

function actorLabel(actor) {
  return state.actorsById.get(actor)?.label ?? `A${actor}`;
}

function nodeRefHtmlForLabel(label) {
  const escaped = escapeHtml(label);
  if (!state.labelToActor.has(label)) return escaped;
  return `<span class="node-ref" data-node-ref="${escaped}">${escaped}</span>`;
}

function nodeRefHtml(actor) {
  return nodeRefHtmlForLabel(actorLabel(actor));
}

function decorateNodeLabels(text) {
  return escapeHtml(text).replace(/\b(?:N|S|V)\d+\b/g, (label) => {
    if (!state.labelToActor.has(label)) return label;
    return `<span class="node-ref" data-node-ref="${label}">${label}</span>`;
  });
}

function setHoveredActor(actor) {
  if (state.hoveredActor === actor) return;
  state.hoveredActor = actor;
  ui.graph.querySelectorAll(".node.hover-ref").forEach((element) => {
    element.classList.remove("hover-ref");
  });
  if (actor != null) {
    ui.graph.querySelector(`.node[data-actor="${actor}"]`)?.classList.add("hover-ref");
  }
}

function applyBucketFocusClasses() {
  const bucket = state.hoveredBucket;
  const svg = ui.graph.querySelector("svg");
  if (svg) svg.classList.toggle("bucket-focus-active", bucket != null);

  const bucketList = ui.inspector.querySelector(".bucket-list");
  if (bucketList) bucketList.classList.toggle("bucket-focus-active", bucket != null);

  ui.inspector.querySelectorAll(".bucket[data-bucket-index]").forEach((element) => {
    const isFocused = bucket != null && Number(element.dataset.bucketIndex) === bucket;
    element.classList.toggle("focus", isFocused);
    element.querySelectorAll(".chip").forEach((chip) => {
      chip.classList.toggle("focus", isFocused);
    });
  });

  const bucketActors = new Set();
  if (bucket != null) {
    const node = state.nodeStates.get(state.selectedActor);
    for (const entry of routesOf(node)) {
      if (entry.bucket !== bucket) continue;
      const actor = state.labelToActor.get(entry.label);
      if (actor != null) bucketActors.add(actor);
    }
  }

  ui.graph.querySelectorAll(".connection.bucket-route").forEach((element) => {
    element.classList.toggle(
      "focus",
      bucket != null && Number(element.dataset.bucket) === bucket,
    );
  });

  ui.graph.querySelectorAll(".node[data-actor]").forEach((element) => {
    const actor = Number(element.dataset.actor);
    element.classList.toggle("bucket-focus", bucket != null && bucketActors.has(actor));
  });
}

function setHoveredBucket(bucket) {
  if (state.hoveredBucket === bucket) return;
  state.hoveredBucket = bucket;
  applyBucketFocusClasses();
}

function applyQueryFocusClasses() {
  const preview = state.queryPreview;
  const focusActor = state.queryFocusActor;
  const focusRound = state.queryFocusRound;
  const focusStep =
    focusActor == null ? null : preview?.path.find((step) => step.actor === focusActor);
  const roundSteps =
    focusRound == null ? [] : (preview?.path ?? []).filter((step) => step.round === focusRound);
  const initialMode = state.queryFocusInitial && preview != null;
  const nodeMode = focusStep != null;
  const roundMode = !nodeMode && !initialMode && roundSteps.length > 0;
  const active = nodeMode || roundMode || initialMode;
  const children = new Set(nodeMode ? focusStep.discovered : []);
  const parent = nodeMode ? focusStep.discoveredBy : null;
  const initialEntries =
    preview?.initial ??
    (preview?.seen ?? []).filter(
      (entry) => entry.actor !== state.selectedActor && entry.discoveredBy == null,
    );
  const initialActors = new Set(initialEntries.map((entry) => entry.actor));
  const roundActors = new Set(roundSteps.map((step) => step.actor));
  const roundNewActors = new Set(roundSteps.flatMap((step) => step.discovered));
  const roundUsesOrigin =
    roundMode && roundSteps.some((step) => step.discoveredBy == null);
  const roundDiscoveryEdges = new Set();
  if (roundMode) {
    for (const step of roundSteps) {
      for (const child of step.discovered) {
        roundDiscoveryEdges.add(`${step.actor}->${child}`);
      }
    }
  }

  const svg = ui.graph.querySelector("svg");
  if (svg) svg.classList.toggle("query-focus-active", active);

  ui.graph.querySelectorAll(".node[data-actor]").forEach((element) => {
    const actor = Number(element.dataset.actor);
    element.classList.toggle("query-focus-root", nodeMode && actor === focusActor);
    element.classList.toggle(
      "query-focus-child",
      (nodeMode && children.has(actor)) || (roundMode && roundNewActors.has(actor)),
    );
    element.classList.toggle(
      "query-focus-parent",
      nodeMode && parent != null && actor === parent && actor !== focusActor && !children.has(actor),
    );
    element.classList.toggle("query-focus-round", roundMode && roundActors.has(actor));
    element.classList.toggle("query-focus-initial", initialMode && initialActors.has(actor));
    element.classList.toggle(
      "query-focus-origin",
      roundUsesOrigin && actor === state.selectedActor,
    );
    element.classList.toggle("query-focus-level2", false);
    element.classList.toggle("query-focus-level3", false);
  });

  ui.graph.querySelectorAll(".connection.discovery").forEach((element) => {
    const from = Number(element.dataset.from);
    const to = Number(element.dataset.to);
    element.classList.toggle(
      "focus",
      nodeMode && from === focusActor && children.has(to),
    );
    element.classList.toggle(
      "focus-parent",
      nodeMode && parent != null && from === parent && to === focusActor,
    );
    element.classList.toggle(
      "focus-round",
      roundMode && roundDiscoveryEdges.has(`${from}->${to}`),
    );
  });

  ui.graph.querySelectorAll(".connection.origin-route").forEach((element) => {
    const to = Number(element.dataset.to);
    element.classList.toggle("focus", false);
    element.classList.toggle("focus-parent", false);
    element.classList.toggle("focus-round", roundMode && roundActors.has(to));
  });

  const secondaryGroup = ui.graph.querySelector(".secondary-routes");
  if (secondaryGroup) secondaryGroup.innerHTML = "";

  const box = ui.queryPanel.querySelector(".query-box");
  if (box) box.classList.toggle("focus-active", active);

  ui.queryPanel.querySelectorAll(".path-step[data-query-step]").forEach((element) => {
    const actor = Number(element.dataset.queryStep);
    element.classList.toggle("focus-root", nodeMode && actor === focusActor);
    element.classList.toggle("focus-child", nodeMode && children.has(actor));
    element.classList.toggle("focus-parent", nodeMode && parent != null && actor === parent);
    element.classList.toggle("focus-round", roundMode && roundActors.has(actor));
  });

  ui.queryPanel.querySelectorAll(".query-stage.query-start").forEach((element) => {
    element.classList.toggle("focus-active", initialMode);
  });
  ui.queryPanel.querySelectorAll("[data-query-round]").forEach((element) => {
    element.classList.toggle(
      "focus-active",
      roundMode && Number(element.dataset.queryRound) === focusRound,
    );
  });
  ui.queryPanel.querySelectorAll(".query-response[data-query-response]").forEach((element) => {
    element.classList.toggle(
      "focus-active",
      nodeMode && Number(element.dataset.queryResponse) === focusActor,
    );
  });

  const detail = ui.queryPanel.querySelector("[data-query-discovery]");
  if (!detail) return;
  if (initialMode) {
    detail.innerHTML = `<strong>Initial secure shortlist</strong> · highlighting ${initialActors.size} selected node${initialActors.size === 1 ? "" : "s"} on the ring`;
    return;
  }
  if (roundMode) {
    const requests = roundSteps
      .map((step) => nodeRefHtmlForLabel(actorLabel(step.actor)))
      .join(" ");
    const newlyDiscovered = roundSteps
      .flatMap((step) => step.discovered)
      .map((actor) => nodeRefHtmlForLabel(actorLabel(actor)))
      .join(" ");
    detail.innerHTML = newlyDiscovered
      ? `<strong>Round ${focusRound}</strong> contacted ${requests} · new nodes: ${newlyDiscovered}`
      : `<strong>Round ${focusRound}</strong> contacted ${requests} · no new nodes`;
    return;
  }
  if (!nodeMode) {
    detail.textContent =
      "Hover the initial shortlist, a round, or a requested node to highlight the relevant nodes on the ring.";
    return;
  }
  const label = actorLabel(focusActor);
  const via =
    parent == null
      ? ` <span class="query-discovery-via">from ${nodeRefHtmlForLabel(actorLabel(state.selectedActor))}’s table</span>`
      : ` <span class="query-discovery-via">discovered via ${nodeRefHtmlForLabel(actorLabel(parent))}</span>`;
  const count = focusStep.discovered.length;
  if (count === 0) {
    detail.innerHTML = `<strong>${escapeHtml(label)}</strong>${via} returned no new contacts.`;
    return;
  }
  const childrenHtml = focusStep.discovered
    .map((actor) => nodeRefHtmlForLabel(actorLabel(actor)))
    .join(" ");
  detail.innerHTML = `<strong>${escapeHtml(label)}</strong>${via} newly discovered ${count} contact${count === 1 ? "" : "s"}: ${childrenHtml}`;
}

function clearQueryFocus() {
  if (
    state.queryFocusActor == null &&
    state.queryFocusRound == null &&
    !state.queryFocusInitial
  ) {
    return;
  }
  state.queryFocusActor = null;
  state.queryFocusRound = null;
  state.queryFocusInitial = false;
  applyQueryFocusClasses();
}

function setQueryFocus(actor) {
  if (actor == null) {
    clearQueryFocus();
    return;
  }
  if (
    state.queryFocusActor === actor &&
    state.queryFocusRound == null &&
    !state.queryFocusInitial
  ) {
    return;
  }
  state.queryFocusActor = actor;
  state.queryFocusRound = null;
  state.queryFocusInitial = false;
  applyQueryFocusClasses();
}

function setQueryRound(round) {
  if (round == null) {
    clearQueryFocus();
    return;
  }
  if (
    state.queryFocusRound === round &&
    state.queryFocusActor == null &&
    !state.queryFocusInitial
  ) {
    return;
  }
  state.queryFocusActor = null;
  state.queryFocusRound = round;
  state.queryFocusInitial = false;
  applyQueryFocusClasses();
}

function setQueryInitialFocus() {
  if (state.queryFocusInitial) return;
  state.queryFocusActor = null;
  state.queryFocusRound = null;
  state.queryFocusInitial = true;
  applyQueryFocusClasses();
}

function routesOf(node) {
  if (!node) return [];
  return node.buckets.flatMap((bucket) =>
    bucket.entries.map((entry) => ({
      label: entry[0],
      last_seen: entry[1],
      bucket: bucket.index,
    })),
  );
}

function routeCount(node) {
  return node ? node.buckets.reduce((total, bucket) => total + bucket.entries.length, 0) : 0;
}

const TARGET_SCALE = 1n << 53n;
const U256_LIMIT = 1n << 256n;

function targetHex(target) {
  return target.toString(16).padStart(64, "0");
}

function targetFromFraction(fraction) {
  const prefix = BigInt(Math.floor(fraction * Number(TARGET_SCALE)));
  return (prefix << 203n) & (U256_LIMIT - 1n);
}

function fractionFromHex(hex) {
  // 13 hex digits = 52 bits, exactly representable as a JS safe integer.
  return parseInt(String(hex).slice(0, 13), 16) / 0x10000000000000;
}

function targetFractionFromHex(hex) {
  // Match the 52-bit prefix used for node positions on the ring.
  return fractionFromHex(hex);
}

function formatEstimate(value) {
  if (value == null) return "–";
  return Number(value).toLocaleString("en-US");
}

function formatEstimateConfidence(estimator) {
  if (!estimator || estimator.dht_size_std_dev_bps == null) return "";
  const margin = (Number(estimator.dht_size_std_dev_bps) * 2) / 100;
  return ` ± ${margin.toFixed(1)}%`;
}

function estimatorRangeFraction(estimator) {
  const radiusFraction = Math.max(0, Math.min(0.5, fractionFromHex(estimator.radius)));
  return Math.min(1, radiusFraction * 2);
}

function formatRingShare(fraction) {
  const percent = fraction * 100;
  if (!(percent > 0)) return "0%";
  if (percent >= 10) return `${percent.toFixed(1)}%`;
  if (percent >= 1) return `${percent.toFixed(2)}%`;
  return `${percent.toPrecision(2)}%`;
}

function cancelPendingPreview() {
  if (state.previewTimer != null) {
    clearTimeout(state.previewTimer);
    state.previewTimer = null;
  }
  if (state.previewAbort != null) {
    state.previewAbort.abort();
    state.previewAbort = null;
  }
}

function invalidatePreviewState() {
  cancelPendingPreview();
  state.previewSeq += 1;
  state.queryPreview = null;
  state.queryFocusActor = null;
  state.queryFocusRound = null;
  state.queryFocusInitial = false;
  state.previewError = null;
}

async function refreshPreview() {
  if (!state.sim || state.queryTarget == null || state.selectedActor == null || state.playing) {
    return;
  }
  const seq = ++state.previewSeq;
  cancelPendingPreview();
  state.queryPreview = null;
  state.queryFocusActor = null;
  state.queryFocusRound = null;
  state.queryFocusInitial = false;
  state.previewError = null;

  const params = new URLSearchParams({
    run: String(state.sim.run_id),
    frame: String(Math.min(state.frame, state.sim.frames.length - 1)),
    source: String(state.selectedActor),
    target: `0x${targetHex(state.queryTarget)}`,
  });

  renderGraph();
  renderInspector();

  state.previewTimer = setTimeout(async () => {
    state.previewTimer = null;
    if (seq !== state.previewSeq) return;
    const controller = new AbortController();
    state.previewAbort = controller;
    try {
      const response = await fetch(`api/preview?${params.toString()}`, {
        signal: controller.signal,
      });
      const payload = await response.json();
      if (seq !== state.previewSeq) return;
      if (!response.ok) throw new Error(payload.error ?? `preview failed with ${response.status}`);
      state.queryPreview = payload;
    } catch (error) {
      if (error.name === "AbortError" || seq !== state.previewSeq) return;
      state.queryPreview = null;
      state.previewError = error.message;
    } finally {
      if (state.previewAbort === controller) state.previewAbort = null;
    }
    if (seq !== state.previewSeq) return;
    renderGraph();
    renderInspector();
  }, 45);
}

const BUCKET_COLORS = [
  "#6b6a61",
  "#7a6a52",
  "#5d7069",
  "#6a6f7d",
  "#7a5f58",
  "#586c76",
  "#6f6a55",
  "#5f6658",
];

function bucketColor(index) {
  return BUCKET_COLORS[Math.abs(Number(index)) % BUCKET_COLORS.length];
}

function isRestFrame() {
  return !!state.sim && state.frame >= state.sim.frames.length;
}

function visualFrame() {
  if (!state.sim || state.frame < 0) return null;
  return state.sim.frames[Math.min(state.frame, state.sim.frames.length - 1)] ?? null;
}

function activeActors() {
  if (!state.sim || state.frame < 0) return [];
  return state.sim.actors.filter((actor) => state.onlineActors.has(actor.actor));
}

function currentFrame() {
  if (!state.sim || state.frame < 0 || state.frame >= state.sim.frames.length) return null;
  return state.sim.frames[state.frame];
}

function setStatus(text, kind = "") {
  ui.status.textContent = text;
  ui.status.className = `status ${kind}`.trim();
}

function stopPlayback() {
  state.playing = false;
  clearTimeout(state.timer);
  state.timer = null;
  ui.play.textContent = "Play";
}

function cloneNode(node) {
  return {
    ...node,
    buckets: node.buckets.map((bucket) => ({
      index: bucket.index,
      entries: bucket.entries.map((entry) => [entry[0], entry[1]]),
    })),
    query: node.query
      ? {
          ...node.query,
          candidates: [...node.query.candidates],
          requested: [...node.query.requested],
          failed: [...node.query.failed],
        }
      : null,
    estimator: node.estimator ? { ...node.estimator } : null,
  };
}

function loadInitialNodeState() {
  state.nodeStates = new Map(
    state.sim.initial_nodes.map((node) => [node.actor, cloneNode(node)]),
  );
  state.onlineActors = new Set(
    state.sim.actors.filter((actor) => actor.online).map((actor) => actor.actor),
  );
}

function resetNodeState() {
  state.snapshotInterval = Math.max(128, Math.ceil(state.sim.frames.length / 32));
  state.nodeSnapshots = new Map();
  loadInitialNodeState();
}

function captureNodeSnapshot(index) {
  if (index % state.snapshotInterval !== 0) return;
  if (state.nodeSnapshots.has(index) || state.nodeSnapshots.size >= 48) return;
  const nodes = new Map();
  for (const [actor, node] of state.nodeStates) {
    nodes.set(actor, cloneNode(node));
  }
  state.nodeSnapshots.set(index, { nodes, online: new Set(state.onlineActors) });
}

function applyNodeDelta(node, delta) {
  if (!node || !delta) return;
  if (delta.buckets) {
    for (const bucket of delta.buckets) {
      const existing = node.buckets.findIndex((entry) => entry.index === bucket.index);
      if (bucket.entries.length === 0) {
        if (existing >= 0) node.buckets.splice(existing, 1);
      } else if (existing >= 0) {
        node.buckets[existing] = {
          index: bucket.index,
          entries: bucket.entries.map((entry) => [entry[0], entry[1]]),
        };
      } else {
        node.buckets.push({
          index: bucket.index,
          entries: bucket.entries.map((entry) => [entry[0], entry[1]]),
        });
        node.buckets.sort((left, right) => left.index - right.index);
      }
    }
  }
  if ("query" in delta) {
    node.query = delta.query
      ? {
          ...delta.query,
          candidates: [...delta.query.candidates],
          requested: [...delta.query.requested],
          failed: [...delta.query.failed],
        }
      : null;
  }
  if (delta.sessions != null) node.sessions = delta.sessions;
  if (delta.dials != null) node.dials = delta.dials;
  if ("estimator" in delta) {
    node.estimator = delta.estimator ? { ...delta.estimator } : null;
  }
}

function applyFrame(index) {
  const frame = state.sim.frames[index];
  if (!frame) return;
  for (const actor of frame.online_added ?? []) state.onlineActors.add(actor);
  for (const actor of frame.online_removed ?? []) state.onlineActors.delete(actor);
  if (frame.node) {
    const node = state.nodeStates.get(frame.record.actor);
    if (node) {
      applyNodeDelta(node, frame.node);
      node.revision = frame.record.revision;
    }
  }
  captureNodeSnapshot(index);
}

function rebuildState(target) {
  const lastEvent = Math.min(target, state.sim.frames.length - 1);
  let snapshotKey = -1;
  let snapshot = null;
  for (const [index, candidate] of state.nodeSnapshots) {
    if (index <= lastEvent && index > snapshotKey) {
      snapshotKey = index;
      snapshot = candidate;
    }
  }
  if (snapshot) {
    state.nodeStates = new Map();
    for (const [actor, node] of snapshot.nodes) {
      state.nodeStates.set(actor, cloneNode(node));
    }
    state.onlineActors = new Set(snapshot.online);
  } else {
    loadInitialNodeState();
  }
  for (let index = snapshotKey + 1; index <= lastEvent; index += 1) {
    applyFrame(index);
  }
}

function seek(target) {
  if (!state.sim || state.sim.frames.length === 0) return;
  // One extra position after the last event is the calm "rest" state.
  const last = state.sim.frames.length;
  const next = Math.max(0, Math.min(last, Number(target)));
  if (next <= state.frame) {
    rebuildState(next);
  } else {
    for (let index = state.frame + 1; index <= next; index += 1) {
      if (index < state.sim.frames.length) {
        applyFrame(index);
      }
    }
  }
  state.frame = next;

  const active = activeActors();
  if (state.selectedActor == null || !active.some((actor) => actor.actor === state.selectedActor)) {
    state.selectedActor = active[0]?.actor ?? null;
  }
  if (!state.playing) invalidatePreviewState();
  renderAll();
  if (!state.playing && state.queryTarget != null) refreshPreview();
}

function renderAll() {
  if (!state.sim) return;
  renderStats();
  renderAttackBrief();
  renderGraph();
  renderInspector();
  renderEventDetail();
  renderEventList();
  ui.scrubber.max = state.sim.frames.length;
  ui.scrubber.value = state.frame;
  ui.frameCounter.textContent = isRestFrame()
    ? `Rest · ${state.sim.frames.length} events`
    : `${state.frame + 1} / ${state.sim.frames.length}`;
}

function renderStats() {
  const frame = visualFrame();
  if (!frame) return;
  const active = activeActors();
  const bucketSize = state.sim.config.k;
  let fullBuckets = 0;
  let totalRoutes = 0;

  for (const actor of active) {
    const node = state.nodeStates.get(actor.actor);
    totalRoutes += routeCount(node);
    if (node) {
      for (const bucket of node.buckets) {
        if (bucket.entries.length >= bucketSize) fullBuckets += 1;
      }
    }
  }

  ui.statTime.textContent = formatTime(frame.record.at);
  ui.statNodes.textContent = `${active.length} / ${state.sim.config.nodes}`;
  ui.statFull.textContent = fullBuckets;
  ui.statAverage.textContent = active.length
    ? (totalRoutes / active.length).toFixed(1)
    : "0.0";
  ui.statEvents.textContent = state.sim.frames.length;
}

function clearStats() {
  ui.statTime.textContent = "–";
  ui.statNodes.textContent = "–";
  ui.statFull.textContent = "–";
  ui.statAverage.textContent = "–";
  ui.statEvents.textContent = "–";
}

function clearAttackBrief() {
  ui.attackBrief.hidden = true;
  ui.attackBrief.classList.remove("mitigated");
  ui.attackBrief.innerHTML = "";
  document.querySelectorAll(".attack-legend").forEach((element) => {
    element.hidden = true;
  });
}

function attackMetric(label, value, critical = false) {
  return `<div class="attack-metric${critical ? " critical" : ""}"><span>${escapeHtml(label)}</span><strong>${escapeHtml(value)}</strong></div>`;
}

function attackPercent(part, total) {
  return total > 0 ? `${((part / total) * 100).toFixed(1)}%` : "–";
}

function renderAttackBrief() {
  const attack = state.sim?.attack;
  if (!attack) {
    clearAttackBrief();
    return;
  }
  document.querySelectorAll(".attack-legend").forEach((element) => {
    element.hidden = !state.sim.actors.some((actor) => actor.role === element.dataset.role);
  });
  ui.attackBrief.hidden = false;

  if ("attacked_lookups" in attack) {
    const attackedSlots = attack.attacked_lookups.reduce(
      (total, lookup) => total + lookup.attacker_selected,
      0,
    );
    const returnedSlots = attack.attacked_lookups.reduce(
      (total, lookup) => total + lookup.returned.length,
      0,
    );
    const mitigated = attack.attacked_all_attacker_lookups === 0;
    ui.attackBrief.classList.toggle("mitigated", mitigated);
    const metrics = [
      attackMetric(
        "Attacked lookups · all Sybil",
        `${attack.attacked_all_attacker_lookups} / ${attack.attacked_lookups.length}`,
        !mitigated,
      ),
      attackMetric(
        "Baseline lookups · all honest",
        `${attack.baseline_all_honest_lookups} / ${attack.baseline_lookups.length}`,
      ),
      attackMetric(
        mitigated ? "Result slots · Sybil" : "Result slots captured",
        `${attackedSlots} / ${returnedSlots} (${attackPercent(attackedSlots, returnedSlots)})`,
        !mitigated,
      ),
    ];
    ui.attackBrief.innerHTML = `
      <div class="attack-head">
        <div class="attack-heading">
          <span class="attack-kicker">${mitigated ? "Secure selection active" : "Baseline vulnerability"}</span>
          <h2>${mitigated ? `Honest nodes remain in results despite ${attack.sybils} Sybils` : `Target lookup captured by ${attack.sybils} Sybils`}</h2>
        </div>
        <span class="attack-tag">no trust plane · no IP limits</span>
      </div>
      <div class="attack-metrics">${metrics.join("")}</div>
      <p class="attack-note">All Sybils share ${escapeHtml(attack.sybil_address)} and omit honest contacts from FindNode replies; no messages are forged. Honest lookups run before and after they join.</p>`;
    return;
  }

  ui.attackBrief.classList.remove("mitigated");
  const filled = attack.victim_target_buckets.filter(
    (bucket) => bucket.entries >= attack.k,
  ).length;
  const victimTotal = attack.victim_routing_sybil_entries + attack.victim_routing_honest_entries;
  const bootstrapSybils = attack.bootstrap_lookups.reduce(
    (total, lookup) => total + lookup.attacker_selected,
    0,
  );
  const bootstrapReturned = attack.bootstrap_lookups.reduce(
    (total, lookup) => total + lookup.returned.length,
    0,
  );
  const metrics = [
    attackMetric(
      "Newcomers rejected · bucket full",
      `${attack.newcomers_rejected_bucket_full} / ${attack.newcomers}`,
      true,
    ),
    attackMetric("Victim buckets filled", `${filled} / ${attack.bucket_count}`, true),
    attackMetric(
      "Victim table entries · Sybil",
      `${attack.victim_routing_sybil_entries} / ${victimTotal} (${attackPercent(attack.victim_routing_sybil_entries, victimTotal)})`,
      true,
    ),
    attackMetric(
      "Bootstrap contacts · Sybil",
      `${bootstrapSybils} / ${bootstrapReturned} (${attackPercent(bootstrapSybils, bootstrapReturned)})`,
    ),
  ];
  ui.attackBrief.innerHTML = `
    <div class="attack-head">
      <div class="attack-heading">
        <span class="attack-kicker">Baseline vulnerability</span>
        <h2>One address fills the victim’s routing buckets</h2>
      </div>
      <span class="attack-tag">no trust plane · no IP limits</span>
    </div>
    <div class="attack-metrics">${metrics.join("")}</div>
    <p class="attack-note">${attack.placements.length} Sybils share ${escapeHtml(attack.sybil_address)}; once the buckets of the <span class="node-ref" data-node-ref="V1">victim V1</span> fill, honest newcomers bootstrap through it and inherit Sybil contacts. No messages are forged.</p>`;
}

const RING_RADIUS = 208;
const TARGET_RING_RADIUS = RING_RADIUS + 38;

function ringFraction(identity) {
  // 13 hex digits = 52 bits, exactly representable as a JS safe integer.
  return parseInt(identity.slice(0, 13), 16) / 0x10000000000000;
}

function nodePositions(active) {
  const positions = new Map();
  for (const actor of active) {
    const angle = -Math.PI / 2 + ringFraction(actor.identity) * Math.PI * 2;
    positions.set(actor.actor, {
      x: GRAPH_CENTER_X + Math.cos(angle) * RING_RADIUS,
      y: GRAPH_CENTER_Y + Math.sin(angle) * RING_RADIUS,
      angle,
    });
  }
  return positions;
}

// Quadratic chord bowed toward the ring center. Endpoints are trimmed back
// from the node centers so arrowheads sit cleanly outside the node circles.
function inwardPath(from, to, { startRadius = 0, endRadius = 0, bend = 0.24 } = {}) {
  const midX = (from.x + to.x) / 2;
  const midY = (from.y + to.y) / 2;
  const controlX = midX + (GRAPH_CENTER_X - midX) * bend;
  const controlY = midY + (GRAPH_CENTER_Y - midY) * bend;
  const pointAt = (t) => {
    const u = 1 - t;
    return {
      x: u * u * from.x + 2 * u * t * controlX + t * t * to.x,
      y: u * u * from.y + 2 * u * t * controlY + t * t * to.y,
    };
  };
  const distance = (point, node) => Math.hypot(point.x - node.x, point.y - node.y);

  let startT = 0;
  if (startRadius > 0) {
    let low = 0;
    let high = 1;
    for (let index = 0; index < 18; index += 1) {
      const mid = (low + high) / 2;
      if (distance(pointAt(mid), from) >= startRadius) high = mid;
      else low = mid;
    }
    startT = high;
  }

  let endT = 1;
  if (endRadius > 0) {
    let low = 0;
    let high = 1;
    for (let index = 0; index < 18; index += 1) {
      const mid = (low + high) / 2;
      if (distance(pointAt(mid), to) >= endRadius) low = mid;
      else high = mid;
    }
    endT = low;
  }

  if (endT <= startT) {
    startT = 0;
    endT = 1;
  }
  const start = pointAt(startT);
  const end = pointAt(endT);
  return `M ${start.x.toFixed(1)} ${start.y.toFixed(1)} Q ${controlX.toFixed(1)} ${controlY.toFixed(1)} ${end.x.toFixed(1)} ${end.y.toFixed(1)}`;
}

function renderRingGuide(centerX, centerY) {
  const marks = ["0", "2²⁵⁴", "2²⁵⁵", "3·2²⁵⁴"];
  const ticks = marks
    .map((label, index) => {
      const angle = -Math.PI / 2 + (index * Math.PI) / 2;
      const cos = Math.cos(angle);
      const sin = Math.sin(angle);
      const inner = RING_RADIUS - 5;
      const outer = RING_RADIUS + 5;
      const labelRadius = RING_RADIUS - 64;
      return `
        <line class="keyspace-tick" x1="${(centerX + cos * inner).toFixed(1)}" y1="${(centerY + sin * inner).toFixed(1)}" x2="${(centerX + cos * outer).toFixed(1)}" y2="${(centerY + sin * outer).toFixed(1)}"></line>
        <text class="keyspace-label" x="${(centerX + cos * labelRadius).toFixed(1)}" y="${(centerY + sin * labelRadius).toFixed(1)}">${label}</text>`;
    })
    .join("");

  return `
    <g class="keyspace-guide">
      <title>256-bit node ID ring: 0 to 2²⁵⁶−1, increasing clockwise</title>
      <circle class="target-track" cx="${centerX}" cy="${centerY}" r="${TARGET_RING_RADIUS}"></circle>
      <circle class="keyspace-ring" cx="${centerX}" cy="${centerY}" r="${RING_RADIUS}"></circle>
      ${ticks}
      <text class="keyspace-title" x="${centerX}" y="${centerY - 4}">256-bit ID ring</text>
      <text class="keyspace-subtitle" x="${centerX}" y="${centerY + 13}">0 → 2²⁵⁶−1 · clockwise</text>
    </g>`;
}

function targetGeometry(centerX, centerY) {
  if (state.queryTargetFraction == null) return null;
  const angle = -Math.PI / 2 + state.queryTargetFraction * Math.PI * 2;
  return {
    angle,
    x: centerX + Math.cos(angle) * TARGET_RING_RADIUS,
    y: centerY + Math.sin(angle) * TARGET_RING_RADIUS,
  };
}

function renderTargetRay(centerX, centerY) {
  const point = targetGeometry(centerX, centerY);
  if (!point) return "";
  const keyspaceX = centerX + Math.cos(point.angle) * RING_RADIUS;
  const keyspaceY = centerY + Math.sin(point.angle) * RING_RADIUS;
  return `<line class="query-target-stem" x1="${keyspaceX.toFixed(1)}" y1="${keyspaceY.toFixed(1)}" x2="${point.x.toFixed(1)}" y2="${point.y.toFixed(1)}"></line>`;
}

function renderTargetMarker(centerX, centerY) {
  const point = targetGeometry(centerX, centerY);
  if (!point || state.queryTarget == null) return "";
  const hex = targetHex(state.queryTarget);
  return `
    <g class="query-target-marker" transform="translate(${point.x.toFixed(1)} ${point.y.toFixed(1)})">
      <circle class="target-marker-hit" r="12"></circle>
      <rect class="query-target-diamond" x="-4.5" y="-4.5" width="9" height="9" transform="rotate(45)"></rect>
      <title>Query target 0x${hex} · click to clear</title>
    </g>`;
}

function ringArcPath(centerX, centerY, radius, startAngle, endAngle) {
  const x1 = centerX + Math.cos(startAngle) * radius;
  const y1 = centerY + Math.sin(startAngle) * radius;
  const x2 = centerX + Math.cos(endAngle) * radius;
  const y2 = centerY + Math.sin(endAngle) * radius;
  const largeArc = endAngle - startAngle > Math.PI ? 1 : 0;
  return `M ${x1.toFixed(1)} ${y1.toFixed(1)} A ${radius} ${radius} 0 ${largeArc} 1 ${x2.toFixed(1)} ${y2.toFixed(1)}`;
}

function renderSecureRange(centerX, centerY, selectedNode) {
  const estimator = selectedNode?.estimator;
  if (!estimator || state.queryTargetFraction == null) return "";
  const fraction = Math.max(0, Math.min(0.5, fractionFromHex(estimator.radius)));
  if (!(fraction > 0)) return "";
  const rangeShare = formatRingShare(estimatorRangeFraction(estimator));
  const selectionShare = formatRingShare(Math.min(1, fraction * 4));
  const targetAngle = -Math.PI / 2 + state.queryTargetFraction * Math.PI * 2;
  const halfAngle = fraction * Math.PI * 2;
  const radius = TARGET_RING_RADIUS;
  const fullCircle = halfAngle >= Math.PI - 1e-6;
  const arcs = fullCircle
    ? `<circle class="secure-range-bg" cx="${centerX}" cy="${centerY}" r="${radius}"></circle>
       <circle class="secure-range-arc" cx="${centerX}" cy="${centerY}" r="${radius}"></circle>`
    : (() => {
        const path = ringArcPath(
          centerX,
          centerY,
          radius,
          targetAngle - halfAngle,
          targetAngle + halfAngle,
        );
        return `<path class="secure-range-bg" d="${path}"></path>
                <path class="secure-range-arc" d="${path}"></path>`;
      })();
  const labelRadius = radius + 15;
  const labelX = centerX + Math.cos(targetAngle) * labelRadius;
  const labelY = centerY + Math.sin(targetAngle) * labelRadius;
  const cos = Math.cos(targetAngle);
  const anchor = cos > 0.25 ? "start" : cos < -0.25 ? "end" : "middle";
  return `
    <g class="secure-range">
      <title>Expected K-node range: ${rangeShare} of the ring (radius E[Dₖ] = 0x${escapeHtml(estimator.radius)}) · secure selection expands to 2 × radius (${selectionShare} of the ring)</title>
      ${arcs}
      <text class="secure-range-label" x="${labelX.toFixed(1)}" y="${labelY.toFixed(1)}" text-anchor="${anchor}" dominant-baseline="middle">K-node range · ${rangeShare} of ring</text>
    </g>`;
}

function renderVictimPointer(centerX, centerY, active) {
  const victim = active.find((actor) => actor.role === "victim");
  if (!victim) return "";
  const angle = -Math.PI / 2 + ringFraction(victim.identity) * Math.PI * 2;
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const innerX = centerX + cos * (RING_RADIUS + 6);
  const innerY = centerY + sin * (RING_RADIUS + 6);
  const outerX = centerX + cos * TARGET_RING_RADIUS;
  const outerY = centerY + sin * TARGET_RING_RADIUS;
  const labelX = centerX + cos * (TARGET_RING_RADIUS + 20);
  const labelY = centerY + sin * (TARGET_RING_RADIUS + 20);
  const anchor = cos > 0.25 ? "start" : cos < -0.25 ? "end" : "middle";
  return `<g class="victim-pointer" pointer-events="none">
    <line class="victim-pointer-stem" x1="${innerX.toFixed(1)}" y1="${innerY.toFixed(1)}" x2="${outerX.toFixed(1)}" y2="${outerY.toFixed(1)}"></line>
    <circle class="victim-pointer-dot" cx="${outerX.toFixed(1)}" cy="${outerY.toFixed(1)}" r="4.5"></circle>
    <text class="victim-pointer-label" x="${labelX.toFixed(1)}" y="${labelY.toFixed(1)}" text-anchor="${anchor}" dominant-baseline="middle">victim ${escapeHtml(victim.label)}</text>
  </g>`;
}

function updateTargetToolbar() {
  const active = state.queryTarget != null;
  if (ui.clearTarget) ui.clearTarget.hidden = !active;
  if (ui.targetReadout) {
    ui.targetReadout.textContent = active
      ? `Target 0x${shortHex(targetHex(state.queryTarget), 12)}`
      : "Click the outer ring to place a target";
  }
}

function clearQueryTarget() {
  if (state.queryTarget == null && state.queryTargetFraction == null) return;
  state.queryTarget = null;
  state.queryTargetFraction = null;
  invalidatePreviewState();
  renderGraph();
  renderInspector();
}

function actorIdFromEndpoint(endpoint) {
  if (endpoint == null) return null;
  const label = typeof endpoint === "string" ? endpoint : endpoint.id;
  if (label == null) return null;
  if (state.labelToActor.has(label)) return state.labelToActor.get(label);
  const actor = Number(label);
  return Number.isInteger(actor) && state.actorsById.has(actor) ? actor : null;
}

function messageForRecord(record) {
  const observation = record?.input?.Observation;
  if (!observation) return null;
  let from = null;
  let kind = null;
  let description = "";
  if (observation.RequestReceived) {
    const message = observation.RequestReceived;
    from = actorIdFromEndpoint(message.from);
    kind = "request";
    description = `request #${message.request}`;
  } else if (observation.ResponseReceived) {
    const message = observation.ResponseReceived;
    from = actorIdFromEndpoint(message.from);
    kind = "response";
    description = `response #${message.request}`;
  } else if (observation.InboundSessionConfirmed) {
    const message = observation.InboundSessionConfirmed;
    from = actorIdFromEndpoint(message.peer);
    kind = "dial";
    description = "dial handshake";
  } else {
    return null;
  }
  if (from == null || kind == null || from === record.actor) return null;
  return { from, to: record.actor, kind, description };
}

function renderGraph() {
  const active = activeActors();
  const frame = visualFrame();
  if (!frame || active.length === 0) {
    ui.graph.innerHTML = `<div class="empty">No simulation frames.</div>`;
    return;
  }
  const record = isRestFrame() ? null : frame.record;
  const dense = active.length > 24;
  const averageArc = (Math.PI * 2 * RING_RADIUS) / active.length;
  const compactRadius = Math.max(2.2, Math.min(12, averageArc * 0.32));
  const positions = nodePositions(active);
  const selected = state.selectedActor;
  const selectedNode = state.nodeStates.get(selected);
  const preview = state.queryPreview;
  const pathActors = new Set((preview?.path ?? []).map((step) => step.actor));
  const finalActors = new Set((preview?.final ?? []).map((entry) => entry.actor));
  const initialActors = new Set(
    (preview?.initial ??
      (preview?.seen ?? []).filter(
        (entry) => entry.actor !== selected && entry.discoveredBy == null,
      )
    ).map((entry) => entry.actor),
  );
  const discoveredActors = new Set(
    (preview?.path ?? []).flatMap((step) => step.discovered),
  );

  const routed = routesOf(selectedNode);
  const routedActors = new Set(
    routed
      .map((entry) => state.labelToActor.get(entry.label))
      .filter((actor) => actor != null),
  );
  const lines = [];

  for (const entry of routed) {
    const targetActor = state.labelToActor.get(entry.label);
    if (targetActor == null || targetActor === selected) continue;
    const from = positions.get(selected);
    const to = positions.get(targetActor);
    if (!from || !to) continue;
    lines.push(
      `<path class="connection bucket-route" data-bucket="${entry.bucket}" d="${inwardPath(from, to, { bend: 0.18 })}" stroke="${bucketColor(entry.bucket)}"><title>Bucket ${entry.bucket} · last seen at ${formatTime(entry.last_seen)}</title></path>`,
    );
  }

  const candidates = selectedNode?.query?.candidates ?? [];
  for (const label of new Set(candidates)) {
    const candidateActor = state.labelToActor.get(label);
    if (
      candidateActor == null ||
      candidateActor === selected ||
      routedActors.has(candidateActor) ||
      !positions.has(candidateActor)
    ) {
      continue;
    }
    const from = positions.get(selected);
    const to = positions.get(candidateActor);
    lines.push(
      `<path class="connection candidate" d="${inwardPath(from, to, { bend: 0.22 })}"><title>Query candidate ${escapeHtml(label)}</title></path>`,
    );
  }

  const startRadiusFor = (actor) => (dense ? compactRadius : actor === selected ? 28 : 24);
  const endRadius = (dense ? compactRadius : 24) + 2;
  const discoveryLines = [];
  if (preview) {
    for (const step of preview.path) {
      const from = positions.get(step.actor);
      if (!from) continue;
      step.discovered.forEach((child, childIndex) => {
        const to = positions.get(child);
        if (!to || child === step.actor) return;
        const length = Math.hypot(to.x - from.x, to.y - from.y);
        if (length <= endRadius) return;
        const bend = 0.24 + (childIndex % 4) * 0.035;
        discoveryLines.push(
          `<path class="connection discovery" data-from="${step.actor}" data-to="${child}" d="${inwardPath(from, to, { startRadius: startRadiusFor(step.actor), endRadius, bend })}" marker-end="url(#query-arrow)"><title>Discovered by ${escapeHtml(actorLabel(step.actor))} · round ${step.round}</title></path>`,
        );
      });
    }
  }

  const originLines = [];
  if (preview) {
    const from = positions.get(selected);
    if (from) {
      for (const step of preview.path) {
        if (step.discoveredBy != null) continue;
        const to = positions.get(step.actor);
        if (!to || step.actor === selected) continue;
        const length = Math.hypot(to.x - from.x, to.y - from.y);
        if (length <= endRadius) continue;
        const bend = 0.24 + (step.actor % 4) * 0.03;
        originLines.push(
          `<path class="connection origin-route" data-from="${selected}" data-to="${step.actor}" d="${inwardPath(from, to, { startRadius: startRadiusFor(selected), endRadius, bend })}" marker-end="url(#query-arrow)"><title>From ${escapeHtml(actorLabel(selected))} to ${escapeHtml(actorLabel(step.actor))}</title></path>`,
        );
      }
    }
  }

  const message = record ? messageForRecord(record) : null;
  const messageLines = [];
  if (message) {
    const from = positions.get(message.from);
    const to = positions.get(message.to);
    if (from && to) {
      const path = inwardPath(from, to, {
        startRadius: startRadiusFor(message.from) + 2,
        endRadius: startRadiusFor(message.to) + 4,
        bend: 0.31,
      });
      const title = `${actorLabel(message.from)} → ${actorLabel(message.to)} · ${message.description}`;
      messageLines.push(
        `<path class="connection message-edge ${message.kind}" d="${path}" marker-end="url(#message-arrow)"><title>${escapeHtml(title)}</title></path>`,
      );
      messageLines.push(
        `<circle class="message-packet ${message.kind}" r="${dense ? 2.6 : 4}"><animateMotion dur="0.8s" repeatCount="indefinite" rotate="auto" path="${path}"/></circle>`,
      );
    }
  }

  const currentActor = record?.actor ?? null;
  const orderedActive = [...active].sort((left, right) => {
    const leftPriority = left.actor === selected ? 2 : left.actor === currentActor ? 1 : 0;
    const rightPriority = right.actor === selected ? 2 : right.actor === currentActor ? 1 : 0;
    if (leftPriority !== rightPriority) return leftPriority - rightPriority;
    return left.actor - right.actor;
  });
  const nodes = orderedActive
    .map((actor) => {
      const position = positions.get(actor.actor);
      const node = state.nodeStates.get(actor.actor);
      const count = routeCount(node);
      const isSelected = actor.actor === selected;
      const isCurrent = actor.actor === currentActor;
      const selectedClass = isSelected ? " selected" : "";
      const currentClass = isCurrent ? " current" : "";
      const pathClass = pathActors.has(actor.actor) ? " query-path" : "";
      const finalClass = finalActors.has(actor.actor) ? " query-final" : "";
      const hoverClass = actor.actor === state.hoveredActor ? " hover-ref" : "";
      const seedClass = actor.seed ? " seed" : "";
      const roleClass =
        actor.role && actor.role !== "member" ? ` role-${actor.role}` : "";
      const radius = dense ? compactRadius + (isSelected ? 2.6 : 0) : isSelected ? 28 : 24;
      let label = "";
      let countLabel = "";

      if (dense) {
        const offset = radius + 15;
        const x = (Math.cos(position.angle) * offset).toFixed(1);
        const y = (Math.sin(position.angle) * offset).toFixed(1);
        if (isSelected || isCurrent || actor.role === "victim") {
          const text = isSelected
            ? `${actor.label} · ${count}`
            : actor.role === "victim"
              ? `${actor.label} · victim`
              : actor.label;
          const victimClass = actor.role === "victim" && !isSelected ? " victim-label" : "";
          label = `<text class="node-label external${victimClass}" x="${x}" y="${y}" dominant-baseline="middle">${escapeHtml(text)}</text>`;
        }
        if (preview && finalActors.has(actor.actor) && !isSelected && !isCurrent && actor.role !== "victim") {
          label += `<text class="node-label external final-label" x="${x}" y="${y}" dominant-baseline="middle">${escapeHtml(actor.label)}</text>`;
        } else if (
          preview &&
          (pathActors.has(actor.actor) ||
            initialActors.has(actor.actor) ||
            discoveredActors.has(actor.actor)) &&
          !isSelected &&
          !isCurrent &&
          actor.role !== "victim"
        ) {
          label += `<text class="node-label external query-label" x="${x}" y="${y}" dominant-baseline="middle">${escapeHtml(actor.label)}</text>`;
        }
      } else {
        label = `<text class="node-label" y="-1">${escapeHtml(actor.label)}</text>`;
        countLabel = `<text class="node-count" y="${radius + 16}">${count}</text>`;
      }

      const hitRadius = dense ? Math.max(radius + 4, 10) : radius + 5;
      return `
        <g class="node${selectedClass}${currentClass}${pathClass}${finalClass}${hoverClass}${seedClass}${roleClass}" data-actor="${actor.actor}" data-node-ref="${escapeHtml(actor.label)}" transform="translate(${position.x.toFixed(1)} ${position.y.toFixed(1)})">
          <circle class="node-hit" r="${hitRadius}"></circle>
          <circle class="node-halo" r="${radius + (dense ? 4 : 8)}"></circle>
          <circle class="node-circle" r="${radius}"></circle>
          ${label}
          ${countLabel}
          <title>${escapeHtml(actor.label)} · ${escapeHtml(actor.identity)}${actor.seed ? " · seed node" : ""}${actor.role && actor.role !== "member" ? ` · ${escapeHtml(actor.role)}` : ""}\nrouted peers: ${count}</title>
        </g>`;
    })
    .join("");

  const centerX = GRAPH_CENTER_X;
  const centerY = GRAPH_CENTER_Y;
  const markers = [
    preview
      ? `<marker id="query-arrow" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="4.8" markerHeight="4.8" orient="auto"><path d="M 0 0 L 10 5 L 0 10 z" fill="context-stroke"></path></marker>`
      : "",
    `<marker id="message-arrow" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="5.2" markerHeight="5.2" orient="auto"><path d="M 0 0 L 10 5 L 0 10 z" fill="context-stroke"></path></marker>`,
  ].join("");
  const messageAttrs =
    message && messageLines.length > 0
      ? ` data-message-from="${message.from}" data-message-to="${message.to}" data-message-kind="${message.kind}"`
      : "";
  const focusActive =
    preview &&
    (state.queryFocusActor != null ||
      state.queryFocusRound != null ||
      state.queryFocusInitial);
  ui.graph.innerHTML = `
    <svg class="routing-ring${dense ? " dense" : ""}${preview ? " query-mode" : ""}${focusActive ? " query-focus-active" : ""}${messageLines.length ? " message-active" : ""}" viewBox="0 0 ${SVG_WIDTH} ${SVG_HEIGHT}" role="img" aria-label="Nodes placed around the 256-bit ID ring with routing connections from the selected node">
      <defs>${markers}</defs>
      ${renderRingGuide(centerX, centerY)}
      ${renderSecureRange(centerX, centerY, selectedNode)}
      ${renderTargetRay(centerX, centerY)}
      <g class="connections">${lines.join("")}</g>
      <g class="discovery-paths">${discoveryLines.join("")}</g>
      <g class="origin-paths">${originLines.join("")}</g>
      <g class="message-paths"${messageAttrs}>${messageLines.join("")}</g>
      <g class="secondary-routes"></g>
      <g class="nodes">${nodes}</g>
      <circle class="target-track-hit" cx="${centerX}" cy="${centerY}" r="${TARGET_RING_RADIUS}"></circle>
      ${renderTargetMarker(centerX, centerY)}
      ${renderVictimPointer(centerX, centerY, active)}
    </svg>`;

  ui.graph.querySelectorAll(".node").forEach((element) => {
    element.addEventListener("click", () => {
      stopPlayback();
      state.selectedActor = Number(element.dataset.actor);
      invalidatePreviewState();
      renderGraph();
      renderInspector();
      if (!state.playing && state.queryTarget != null) refreshPreview();
    });
    element.addEventListener("pointerenter", () => {
      if (!state.queryPreview) return;
      const actor = Number(element.dataset.actor);
      if (state.queryPreview.path.some((step) => step.actor === actor)) {
        setQueryFocus(actor);
      }
    });
    element.addEventListener("pointerleave", () => {
      if (state.queryFocusActor != null) setQueryFocus(null);
    });
  });

  const targetHit = ui.graph.querySelector(".target-track-hit");
  if (targetHit) {
    targetHit.addEventListener("click", (event) => {
      const svg = targetHit.ownerSVGElement;
      const matrix = svg?.getScreenCTM();
      if (!svg || !matrix) return;
      const point = svg.createSVGPoint();
      point.x = event.clientX;
      point.y = event.clientY;
      const local = point.matrixTransform(matrix.inverse());
      let fraction =
        (Math.atan2(local.y - centerY, local.x - centerX) + Math.PI / 2) / (Math.PI * 2);
      fraction = ((fraction % 1) + 1) % 1;

      stopPlayback();
      state.queryTargetFraction = fraction;
      state.queryTarget = targetFromFraction(fraction);
      updateTargetToolbar();
      refreshPreview();
    });
  }

  const targetMarker = ui.graph.querySelector(".query-target-marker");
  if (targetMarker) targetMarker.addEventListener("click", clearQueryTarget);

  updateTargetToolbar();
  applyQueryFocusClasses();
}

function queryTargetHead(targetHexValue) {
  const hex = String(targetHexValue);
  return `
    <div class="query-head">
      <span class="query-target-label">target <code title="0x${escapeHtml(hex)}">0x${escapeHtml(shortHex(hex, 12))}</code></span>
      <div class="query-actions">
        <button type="button" class="query-clear" data-copy-target title="Copy full 256-bit target ID">Copy target</button>
        <button type="button" class="query-clear" data-clear-target>Clear target</button>
      </div>
    </div>`;
}

function previewChip(entry, className, viaHtml = "") {
  const label = actorLabel(entry.actor);
  const distance = String(entry.distance);
  const via = viaHtml ? `<em class="chip-via">${viaHtml}</em>` : "";
  return `<span class="chip ${className}" data-node-ref="${escapeHtml(label)}" title="ring distance 0x${distance}">${escapeHtml(label)}<em class="ring-distance">0x${escapeHtml(shortHex(distance, 8))}…</em>${via}</span>`;
}

function queryPreviewHtml(actor, preview) {
  const sourceVia = `${nodeRefHtmlForLabel(actor.label)} table`;
  const entryVia = (entry) => {
    if (entry.actor === actor.actor) return "this node";
    return entry.discoveredBy == null
      ? `from ${sourceVia}`
      : `via ${nodeRefHtml(entry.discoveredBy)}`;
  };
  const seenByActor = new Map((preview.seen ?? []).map((entry) => [entry.actor, entry]));
  const finalChips = preview.final
    .map((entry, index) => {
      const label = actorLabel(entry.actor);
      const distance = String(entry.distance);
      const via = entryVia(entry);
      return `<span class="chip final" data-node-ref="${escapeHtml(label)}" title="ring distance 0x${distance}">${index + 1}. ${escapeHtml(label)}<em class="ring-distance">0x${escapeHtml(shortHex(distance, 8))}…</em><em class="chip-via">${via}</em></span>`;
    })
    .join("");
  const seenChips = (preview.seen ?? [])
    .slice(preview.final.length)
    .map((entry, offset) => {
      const rank = preview.final.length + offset + 1;
      const label = actorLabel(entry.actor);
      const distance = String(entry.distance);
      const via = entryVia(entry);
      return `<span class="chip seen" data-node-ref="${escapeHtml(label)}" title="Rank ${rank} by ring distance · 0x${distance}">#${rank} ${escapeHtml(label)}<em class="ring-distance">0x${escapeHtml(shortHex(distance, 8))}…</em><em class="chip-via">${via}</em></span>`;
    })
    .join("");
  const seenCount = (preview.seen?.length ?? preview.final.length) - preview.final.length;

  const initial =
    preview.initial ??
    (preview.seen ?? []).filter(
      (entry) => entry.actor !== actor.actor && entry.discoveredBy == null,
    );
  const initialKnown = preview.initialKnown ?? initial.length;
  const initialChips = initial
    .map((entry) =>
      previewChip(
        entry,
        "initial-contact",
        entry.actor === actor.actor ? "this node" : "",
      ),
    )
    .join("");

  const roundMap = new Map();
  for (const step of preview.path) {
    if (!roundMap.has(step.round)) roundMap.set(step.round, []);
    roundMap.get(step.round).push(step);
  }
  const roundParts = [...roundMap.entries()]
    .sort((left, right) => left[0] - right[0])
    .map(([round, steps]) => {
      const requests = steps
        .map((step) => {
          const label = actorLabel(step.actor);
          const distance = String(step.distance);
          const via =
            step.discoveredBy == null
              ? `from ${nodeRefHtmlForLabel(actor.label)} table`
              : `via ${nodeRefHtml(step.discoveredBy)}`;
          return `<span class="path-step" data-query-step="${step.actor}" data-node-ref="${escapeHtml(label)}" title="ring distance 0x${distance}"><span>${escapeHtml(label)}</span><em>${via}</em><em class="ring-distance">0x${escapeHtml(shortHex(distance, 8))}…</em></span>`;
        })
        .join("");
      const responses = steps
        .map((step) => {
          const contacts = preview.neighbors?.[step.actor] ?? [];
          const newContacts = new Set(step.discovered);
          const contactChip = (contact, isNew) => {
            const entry =
              seenByActor.get(contact) ?? { actor: contact, distance: "" };
            const label = actorLabel(contact);
            const distance = String(entry.distance ?? "");
            const distanceHtml = distance
              ? `<em class="ring-distance">0x${escapeHtml(shortHex(distance, 8))}…</em>`
              : "";
            const title = `${isNew ? "Newly discovered" : "Already known"} contact${distance ? ` · ring distance 0x${distance}` : ""}`;
            return `<span class="chip response-contact${isNew ? " response-new" : ""}" data-node-ref="${escapeHtml(label)}" title="${escapeHtml(title)}">${isNew ? '<i class="new-mark" aria-hidden="true"></i>' : ""}${escapeHtml(label)}${distanceHtml}</span>`;
          };
          const newList = contacts.filter((contact) => newContacts.has(contact));
          const knownList = contacts.filter((contact) => !newContacts.has(contact));
          const newChips = newList
            .map((contact) => contactChip(contact, true))
            .join("");
          const knownChips = knownList
            .map((contact) => contactChip(contact, false))
            .join("");
          const newCount = newList.length;
          const knownDetails = knownChips
            ? `<details class="query-response-known"><summary>${knownList.length} already known</summary><div class="chips">${knownChips}</div></details>`
            : "";
          return `
            <div class="query-response" data-query-response="${step.actor}">
              <div class="query-response-head">
                <span class="query-response-responder">${nodeRefHtml(step.actor)}</span>
                <span>returned ${contacts.length} contact${contacts.length === 1 ? "" : "s"}${newCount > 0 ? ` · ${newCount} new` : " · no new contacts"}</span>
                ${knownDetails}
              </div>
              ${newChips ? `<div class="chips query-response-contacts">${newChips}</div>` : ""}
            </div>`;
        })
        .join("");
      const title = `Round ${round} · contacted ${steps.length} node${steps.length === 1 ? "" : "s"} <span class="query-round-alpha">α = ${preview.alpha}</span>`;
      const body = `
        <div class="query-round-body">
          <div class="query-round-requests">
            <div class="query-subhead">Requests sent</div>
            <div class="query-path-list">${requests}</div>
          </div>
          <div class="query-round-responses">
            <div class="query-subhead">Responses received</div>
            <div class="query-responses">${responses}</div>
          </div>
        </div>`;
      return {
        round,
        steps,
        title,
        body,
        newCount: steps.reduce((total, step) => total + step.discovered.length, 0),
      };
    });

  const roundBlocks = [];
  for (let index = 0; index < roundParts.length; ) {
    const part = roundParts[index];
    if (part.newCount > 0) {
      roundBlocks.push(`
        <div class="query-round" data-query-round="${part.round}">
          <div class="query-round-head">
            <span class="query-round-index">${part.round}</span>
            <div class="query-round-title">${part.title}</div>
          </div>
          ${part.body}
        </div>`);
      index += 1;
      continue;
    }
    let end = index;
    while (end + 1 < roundParts.length && roundParts[end + 1].newCount === 0) {
      end += 1;
    }
    const group = roundParts.slice(index, end + 1);
    const first = group[0].round;
    const last = group[group.length - 1].round;
    const range = first === last ? `${first}` : `${first}–${last}`;
    const label = first === last ? `Round ${first}` : `Rounds ${first}–${last}`;
    const contacted = group.reduce((total, entry) => total + entry.steps.length, 0);
    const queriedNodes = [...new Set(group.flatMap((entry) => entry.steps.map((step) => step.actor)))]
      .map((actor) => nodeRefHtmlForLabel(actorLabel(actor)))
      .join(", ");
    const children = group
      .map(
        (entry) => `
          <div class="query-round-child" data-query-round="${entry.round}">
            <div class="query-round-head">
              <span class="query-round-index">${entry.round}</span>
              <div class="query-round-title">${entry.title}</div>
            </div>
            ${entry.body}
          </div>`,
      )
      .join("");
    roundBlocks.push(`
      <details class="query-round query-round-group">
        <summary class="query-round-head query-round-summary">
          <span class="query-round-index">${range}</span>
          <span class="query-round-summary-main">
            <span class="query-round-title">${label} · contacted ${contacted} node${contacted === 1 ? "" : "s"} <span class="query-round-alpha">α = ${preview.alpha}</span></span>
            <span class="query-round-queried">queried ${queriedNodes}</span>
          </span>
          <span class="query-round-fold">no new nodes</span>
        </summary>
        <div class="query-round-group-body">${children}</div>
      </details>`);
    index = end + 1;
  }
  const pathRounds = roundBlocks.join("");

  const estimator = state.nodeStates.get(actor.actor)?.estimator;
  const estimatorRangeShare = estimator ? formatRingShare(estimatorRangeFraction(estimator)) : "";
  const estimatorMeta = estimator
    ? `<span title="Expected K-node range and robust DHT size estimate at this node; ± is the 95% confidence interval">N ≈ ${escapeHtml(formatEstimate(estimator.dht_size))}${escapeHtml(formatEstimateConfidence(estimator))} · K-node range ${escapeHtml(estimatorRangeShare)} of ring</span>`
    : "";
  const finalRoles = preview.final.map(
    (entry) => state.actorsById.get(entry.actor)?.role ?? "member",
  );
  const finalSybils = finalRoles.filter((role) => role === "sybil").length;
  const finalHonest = finalRoles.length - finalSybils;
  const finalSummary = finalSybils
    ? `<span>${finalHonest} honest · ${finalSybils} Sybil</span>`
    : "";
  const initialStage = initial.length
    ? `<div class="chips query-chip-scroll">${initialChips}</div>`
    : `<div class="empty">No peers known in ${nodeRefHtmlForLabel(actor.label)}’s routing table at this frame.</div>`;

  return `
    <div class="query-box">
      <div class="query-meta">
        <span>${preview.final.length} selected</span>
        ${finalSummary}
        <span>K = ${preview.bucketSize}</span>
        <span>α = ${preview.alpha}</span>
        <span>${preview.rounds} round${preview.rounds === 1 ? "" : "s"}</span>
        <span>${preview.path.length} requested</span>
        ${estimatorMeta}
      </div>
      <div class="query-flow">
        <div class="query-stage query-start">
          <div class="query-stage-head">
            <span class="query-stage-tag">Start</span>
            <div>
              <strong>Initial secure shortlist from ${nodeRefHtmlForLabel(actor.label)}</strong>
              <span class="query-stage-note">take until secure · ${initial.length} of ${initialKnown} known peer${initialKnown === 1 ? "" : "s"} selected</span>
            </div>
          </div>
          ${initialStage}
        </div>
        ${pathRounds || '<div class="empty query-no-rounds">No nodes were requested.</div>'}
        <div class="query-stage query-final">
          <div class="query-stage-head">
            <span class="query-stage-tag">Result</span>
            <div>
              <strong>Final secure selection</strong>
              <span class="query-stage-note">${preview.final.length} selected${finalSybils ? ` · ${finalHonest} honest · ${finalSybils} Sybil` : ""}</span>
            </div>
          </div>
          ${finalChips ? `<div class="chips query-chip-scroll">${finalChips}</div>` : '<div class="empty">No final contacts selected.</div>'}
          ${seenChips ? `<details class="query-seen"><summary>Seen outside secure selection · ${seenCount}</summary><div class="chips">${seenChips}</div></details>` : ""}
        </div>
      </div>
      <div class="query-discovery" data-query-discovery>Hover a round or requested node to highlight it on the ring and trace where its response contacts came from.</div>
    </div>`;
}

function renderQueryPanel() {
  const open = state.queryTarget != null;
  ui.queryPanel.hidden = !open;
  if (!open) {
    ui.queryPanel.innerHTML = "";
    return;
  }

  const actor = state.actorsById.get(state.selectedActor);
  const preview = state.queryPreview;
  const targetHexValue =
    preview?.targetHex ?? (state.queryTarget != null ? targetHex(state.queryTarget) : "");
  let body = "";
  if (!actor) {
    body = `
      <div class="query-box">
        <div class="empty">Select a node to run a query preview from.</div>
      </div>`;
  } else if (!preview) {
    const message = state.previewError
      ? `Rust preview failed: ${escapeHtml(state.previewError)}`
      : state.playing
        ? "Preview paused during playback."
        : `<span class="spinner" aria-hidden="true"></span>Running query on the harness nodes…`;
    body = `
      <div class="query-box">
        <div class="empty">${message}</div>
      </div>`;
  } else {
    body = queryPreviewHtml(actor, preview);
  }
  const badge = actor
    ? `<span class="node-badge" data-node-ref="${escapeHtml(actor.label)}">from ${escapeHtml(actor.label)}</span>`
    : "";
  ui.queryPanel.innerHTML = `
    <div class="inspector-head query-panel-head">
      <div class="query-panel-title">
        <h2>Query preview</h2>
        ${badge}
      </div>
      ${queryTargetHead(targetHexValue)}
    </div>
    ${body}`;

  ui.queryPanel.querySelectorAll(".query-stage.query-start").forEach((element) => {
    element.addEventListener("pointerenter", () => setQueryInitialFocus());
  });

  const queryBox = ui.queryPanel.querySelector(".query-box");
  if (queryBox) {
    queryBox.addEventListener("pointerover", (event) => {
      if (!(event.target instanceof Element)) return;
      if (event.target.closest(".query-stage.query-start")) {
        setQueryInitialFocus();
        return;
      }
      const step = event.target.closest(".path-step[data-query-step], .query-response[data-query-response]");
      if (step) {
        setQueryFocus(
          Number(step.dataset.queryStep ?? step.dataset.queryResponse),
        );
        return;
      }
      const round = event.target.closest("[data-query-round]");
      if (round) {
        setQueryRound(Number(round.dataset.queryRound));
        return;
      }
      clearQueryFocus();
    });
    queryBox.addEventListener("pointerleave", clearQueryFocus);
  }

  const copyTarget = ui.queryPanel.querySelector("[data-copy-target]");
  if (copyTarget) {
    copyTarget.addEventListener("click", async () => {
      const hex =
        state.queryPreview?.targetHex ??
        (state.queryTarget != null ? targetHex(state.queryTarget) : null);
      if (!hex) return;
      try {
        await navigator.clipboard.writeText(`0x${hex}`);
        copyTarget.textContent = "Copied";
        setTimeout(() => {
          if (copyTarget.isConnected) copyTarget.textContent = "Copy target";
        }, 1200);
      } catch {
        copyTarget.textContent = "Copy failed";
      }
    });
  }

  const clearTarget = ui.queryPanel.querySelector("[data-clear-target]");
  if (clearTarget) {
    clearTarget.addEventListener("click", clearQueryTarget);
  }
}

function renderInspector() {
  const actor = state.actorsById.get(state.selectedActor);
  const node = state.nodeStates.get(state.selectedActor);
  if (!actor || !node) {
    ui.inspector.innerHTML = `<div class="empty">Select a node to inspect its routing table.</div>`;
    renderQueryPanel();
    return;
  }

  const routes = routesOf(node);
  const bucketSize = state.sim.config.k;
  const estimator = node.estimator;
  const estimatorSize = estimator
    ? `≈ ${formatEstimate(estimator.dht_size)}${formatEstimateConfidence(estimator)}`
    : "–";
  const estimatorRadius = estimator ? `0x${shortHex(estimator.radius, 8)}` : "–";
  const estimatorFraction = estimator
    ? Math.max(0, Math.min(0.5, fractionFromHex(estimator.radius)))
    : 0;
  const estimatorRangeShare = estimator ? formatRingShare(estimatorRangeFraction(estimator)) : "–";
  const estimatorSelectionShare = estimator
    ? formatRingShare(Math.min(1, estimatorFraction * 4))
    : "–";
  const activeQueryChips = (node.query?.candidates ?? [])
    .map((label) => {
      const isRequested = node.query.requested.includes(label);
      const isFailed = node.query.failed.includes(label);
      const className = isFailed ? " failed" : isRequested ? " requested" : "";
      return `<span class="chip${className}" data-node-ref="${escapeHtml(label)}">${escapeHtml(label)}</span>`;
    })
    .join("");

  const buckets = node.buckets
    .map((bucket) => {
      const color = bucketColor(bucket.index);
      const width = Math.min(100, (bucket.entries.length / bucketSize) * 100);
      const isFull = bucket.entries.length >= bucketSize;
      const entries = bucket.entries
        .map(
          (entry) =>
            `<span class="chip" data-node-ref="${escapeHtml(entry[0])}" title="last seen at ${formatTime(entry[1])}">${escapeHtml(entry[0])}</span>`,
        )
        .join("");
      return `
        <div class="bucket${isFull ? " full" : ""}" data-bucket-index="${bucket.index}">
          <div class="bucket-head">
            <span>bucket ${bucket.index}${isFull ? " · full" : ""}</span>
            <span>${bucket.entries.length} / ${bucketSize}</span>
          </div>
          <div class="bucket-bar"><i style="width:${width}%;background:${color}"></i></div>
          <div class="chips">${entries}</div>
        </div>`;
    })
    .join("");

  const activeQuery = node.query
    ? `
      <div class="section-title">Active query</div>
      <div class="active-query-box">
        <div class="query-meta">
          <span>target <code title="${escapeHtml(node.query.target)}">${escapeHtml(shortHex(node.query.target, 10))}</code></span>
          <span>${node.query.requested.length} requested</span>
          <span>${node.query.in_flight} in flight</span>
          ${node.query.failed.length ? `<span>${node.query.failed.length} failed</span>` : ""}
        </div>
        <div class="chips">${activeQueryChips || '<span class="hint">No candidates yet</span>'}</div>
      </div>`
    : `<div class="section-title">Active query</div><div class="empty">No active query for this node.</div>`;

  state.hoveredBucket = null;
  const roleTag =
    actor.role && actor.role !== "member"
      ? ` <em class="role-tag ${escapeHtml(actor.role)}">${escapeHtml(actor.role)}</em>`
      : "";
  ui.inspector.innerHTML = `
    <div class="inspector-head">
      <h2>Node inspector</h2>
      <span class="node-badge" data-node-ref="${escapeHtml(actor.label)}">${escapeHtml(actor.label)}${actor.seed ? ' <em class="seed-tag">seed</em>' : ""}${roleTag}</span>
    </div>
    <p class="identity" data-node-ref="${escapeHtml(actor.label)}" title="${escapeHtml(actor.identity)}">${escapeHtml(actor.identity)}</p>
    <div class="metrics">
      <div class="metric"><span>Routed peers</span><strong>${routes.length}</strong></div>
      <div class="metric"><span>Buckets used</span><strong>${node.buckets.length}</strong></div>
      <div class="metric"><span>Sessions</span><strong>${node.sessions}</strong></div>
      <div class="metric"><span>Active dials</span><strong>${node.dials}</strong></div>
      <div class="metric" title="Median DHT size estimate from observed lookup distances; ± is the 95% confidence interval estimated from the sample count"><span>DHT size est.</span><strong>${estimatorSize}</strong></div>
      <div class="metric" title="${estimator ? `Expected K-node range around a query target: ${estimatorRangeShare} of the ring (radius E[Dₖ] = ${estimatorRadius}); secure selection expands to 2 × radius (${estimatorSelectionShare} of the ring)` : "Not enough distinct lookup targets observed yet"}"><span>K-node range</span><strong>${estimatorRangeShare} of ring</strong></div>
    </div>
    ${activeQuery}
    <div class="section-title">Routing buckets · width ${bucketSize}</div>
    <div class="bucket-list">
      ${buckets || '<div class="empty">No confirmed peers yet.</div>'}
    </div>`;

  ui.inspector.querySelectorAll(".bucket[data-bucket-index]").forEach((element) => {
    const bucket = Number(element.dataset.bucketIndex);
    element.addEventListener("pointerenter", () => setHoveredBucket(bucket));
    element.addEventListener("pointerleave", () => setHoveredBucket(null));
  });

  renderQueryPanel();
  applyQueryFocusClasses();
  applyBucketFocusClasses();
}

function objectEntry(value) {
  if (!value || typeof value !== "object") return ["value", value];
  const keys = Object.keys(value);
  if (keys.length === 0) return ["empty", null];
  return [keys[0], value[keys[0]]];
}

function describeInput(input) {
  const [kind, payload] = objectEntry(input);
  if (typeof payload === "string") return { kind, name: payload };
  const [name] = objectEntry(payload);
  return { kind, name };
}

function changeName(value) {
  const [name, payload] = objectEntry(value);
  if (name === "Routing") {
    const [nested] = objectEntry(payload);
    return `Routing · ${nested}`;
  }
  return name;
}

function humanize(value) {
  let text = JSON.stringify(value, (_key, child) => {
    if (
      child &&
      typeof child === "object" &&
      Object.keys(child).length === 2 &&
      "secs" in child &&
      "nanos" in child
    ) {
      return formatTime(child);
    }
    return child;
  });
  text = text.replace(/[0-9a-f]{64}/g, (match) => {
    return state.idToLabel.get(match) ?? `${match.slice(0, 10)}…`;
  });
  return text.length > 280 ? `${text.slice(0, 277)}…` : text;
}

function requestFrameDetail(index) {
  if (!state.sim || index == null || index < 0 || index >= state.sim.frames.length) return;
  if (state.frameDetails.has(index)) return;
  state.detailWanted = index;
  if (state.detailTimer != null || state.detailLoading) return;
  state.detailTimer = setTimeout(flushFrameDetail, 20);
}

async function flushFrameDetail() {
  state.detailTimer = null;
  const index = state.detailWanted;
  state.detailWanted = null;
  if (index == null || !state.sim || state.frameDetails.has(index)) return;
  const runId = state.sim.run_id;
  state.detailLoading = true;
  try {
    const response = await fetch(`api/frame?run=${runId}&frame=${index}`);
    const payload = await response.json();
    if (!state.sim || state.sim.run_id !== runId) return;
    if (!response.ok) throw new Error(payload.error ?? `frame detail failed with ${response.status}`);
    state.frameDetails.set(index, payload.record);
    if (state.frameDetails.size > 512) {
      const oldest = state.frameDetails.keys().next().value;
      state.frameDetails.delete(oldest);
    }
    if (state.frame === index) renderEventDetail();
  } catch (_) {
    if (state.sim && state.sim.run_id === runId) {
      const fallback = state.sim.frames[index]?.record;
      if (fallback) state.frameDetails.set(index, fallback);
      if (state.frame === index) renderEventDetail();
    }
  } finally {
    state.detailLoading = false;
    if (state.detailWanted != null) requestFrameDetail(state.detailWanted);
  }
}

function renderEventDetail() {
  if (isRestFrame()) {
    const last = visualFrame();
    ui.eventDetail.innerHTML = `
      <h3>Simulation at rest</h3>
      <div class="event-meta">
        <span class="pill rest">rest</span>
        <span>time ${escapeHtml(formatTime(last?.record?.at))}</span>
        <span>${state.sim.frames.length} events complete</span>
      </div>
      <div class="detail-lines">
        <div><strong>State</strong> No event, message, or active query is in flight. This is the final settled state of the simulation.</div>
      </div>`;
    return;
  }
  const frame = currentFrame();
  if (!frame) {
    ui.eventDetail.innerHTML = `<div class="empty">No event selected.</div>`;
    return;
  }
  const detail = state.frameDetails.get(state.frame);
  const record = detail ?? frame.record;
  const input = describeInput(record.input);
  const message = messageForRecord(record);
  const messagePill = message
    ? `<span class="pill message ${message.kind}">${nodeRefHtml(message.from)} → ${nodeRefHtml(message.to)} · ${escapeHtml(message.description)}</span>`
    : "";
  const kindClass = input.kind === "Command" ? "command" : "observation";
  const decisions = record.decisions ?? [];
  const effects = record.effects ?? [];
  if (detail == null) requestFrameDetail(state.frame);
  const cause =
    record.cause != null
      ? `<button type="button" class="pill" data-seek="${record.cause - 1}" title="Jump to causing event">cause #${record.cause}</button>`
      : `<span class="pill">no cause</span>`;

  const decisionPills =
    detail == null
      ? '<span class="hint">Loading event details…</span>'
      : decisions
          .map(
            (decision) =>
              `<span class="pill decision" title="${escapeHtml(humanize(decision))}">${escapeHtml(changeName(decision))}</span>`,
          )
          .join("");
  const effectPills =
    detail == null
      ? '<span class="hint">Loading event details…</span>'
      : effects
          .map(
            (effect) =>
              `<span class="pill effect" title="${escapeHtml(humanize(effect))}">${escapeHtml(changeName(effect))}</span>`,
          )
          .join("");

  ui.eventDetail.innerHTML = `
    <h3>Event #${record.id} · ${nodeRefHtml(record.actor)}</h3>
    <div class="event-meta">
      ${messagePill}
      <span class="pill ${kindClass}">${escapeHtml(input.kind)} · ${escapeHtml(input.name)}</span>
      <span>time ${formatTime(record.at)}</span>
      <span>revision ${record.revision}</span>
      ${cause}
    </div>
    <div class="detail-lines">
      <div><strong>Input</strong> <code>${decorateNodeLabels(humanize(record.input))}</code></div>
      <div><strong>Decisions</strong> ${decisionPills || "<span class=\"hint\">none</span>"}</div>
      <div><strong>Effects</strong> ${effectPills || "<span class=\"hint\">none</span>"}</div>
    </div>
    <details>
      <summary>Raw event JSON</summary>
      <pre>${decorateNodeLabels(JSON.stringify(record, null, 2))}</pre>
    </details>`;

  ui.eventDetail.querySelectorAll("[data-seek]").forEach((button) => {
    button.addEventListener("click", () => {
      stopPlayback();
      seek(Number(button.dataset.seek));
    });
  });
}

function renderEventList() {
  if (!state.sim) return;
  const frames = state.sim.frames;
  const start = Math.max(0, state.frame - 10);
  const end = Math.min(frames.length, state.frame + 18);
  const rows = [];

  for (let index = start; index < end; index += 1) {
    const record = frames[index].record;
    const input = describeInput(record.input);
    const active = index === state.frame ? " active" : "";
    rows.push(`
      <button type="button" class="event-row${active}" data-event="${index}" title="Event at ${escapeHtml(formatTime(record.at))}">
        <span class="event-time">${escapeHtml(formatTime(record.at))}</span>
        <span class="event-index">#${record.id}</span>
        <span class="event-actor">${nodeRefHtml(record.actor)}</span>
        <span class="event-name">${escapeHtml(input.kind)} · ${escapeHtml(input.name)}</span>
      </button>`);
  }

  if (isRestFrame()) {
    const last = visualFrame();
    rows.push(`
      <button type="button" class="event-row rest active" data-event="${frames.length}" title="Simulation at rest">
        <span class="event-time">${escapeHtml(formatTime(last?.record?.at))}</span>
        <span class="event-index">—</span>
        <span class="event-actor">—</span>
        <span class="event-name">Rest · idle</span>
      </button>`);
  }
  ui.eventList.innerHTML = rows.join("");
  const activeRow = ui.eventList.querySelector(".event-row.active");
  if (activeRow) {
    ui.eventList.scrollTop = Math.max(
      0,
      activeRow.offsetTop - ui.eventList.clientHeight / 2 + activeRow.offsetHeight / 2,
    );
  }
  ui.eventList.querySelectorAll(".event-row").forEach((button) => {
    button.addEventListener("click", () => {
      stopPlayback();
      seek(Number(button.dataset.event));
    });
  });
}

function playbackTick() {
  if (!state.playing || !state.sim) return;
  if (state.frame >= state.sim.frames.length) {
    stopPlayback();
    if (state.queryTarget != null) refreshPreview();
    return;
  }
  seek(state.frame + 1);
  if (state.frame >= state.sim.frames.length) {
    stopPlayback();
    if (state.queryTarget != null) refreshPreview();
    return;
  }
  state.timer = setTimeout(playbackTick, Number(ui.speed.value));
}

function togglePlayback() {
  if (!state.sim || state.sim.frames.length === 0) return;
  if (state.playing) {
    stopPlayback();
    if (state.queryTarget != null) refreshPreview();
    return;
  }
  state.playing = true;
  ui.play.textContent = "Pause";
  invalidatePreviewState();
  if (state.frame >= state.sim.frames.length) {
    seek(0);
  } else {
    renderGraph();
    renderInspector();
  }
  state.timer = setTimeout(playbackTick, Number(ui.speed.value));
}

const GENERIC_ONLY_CONTROLS = [
  "control-seeds",
  "control-jitter",
  "control-reply-delay",
  "control-loss",
  "control-duplicate",
  "control-schedule-seed",
  "control-sweep-runs",
];

function syncSybilDefault() {
  if (
    selectedScenario() !== "vertical-target-eclipse" &&
    selectedScenario() !== "vertical-target-eclipse-naive"
  ) {
    return;
  }
  const k = Math.max(1, Number(ui.k.value) || 1);
  const minimum = k * 4 + 1;
  ui.sybils.min = String(minimum);
  const current = Number(ui.sybils.value) || 0;
  if (ui.sybils.dataset.auto !== "false" || current < minimum) {
    ui.sybils.value = String(minimum);
    ui.sybils.dataset.auto = "true";
  }
}

function syncScenarioControls() {
  const scenario = selectedScenario();
  const eclipse =
    scenario === "vertical-target-eclipse" || scenario === "vertical-target-eclipse-naive";
  const saturation = scenario === "vertical-bucket-saturation";
  const attack = eclipse || saturation;
  for (const id of GENERIC_ONLY_CONTROLS) {
    const element = $(id);
    if (element) element.hidden = attack;
  }
  $("control-sybils").hidden = !eclipse;
  $("control-buckets").hidden = !saturation;
  $("label-nodes").textContent = eclipse ? "Honest nodes" : saturation ? "Newcomers" : "Nodes";
  syncSybilDefault();
}

async function runSimulation(event) {
  if (event) event.preventDefault();
  if (window.location.protocol === "file:") {
    stopPlayback();
    state.sim = null;
    clearAttackBrief();
    clearStats();
    ui.play.disabled = true;
    ui.back.disabled = true;
    ui.forward.disabled = true;
    ui.graph.innerHTML = `<div class="empty">Start the local server to run a simulation.</div>`;
    ui.inspector.innerHTML = `<div class="empty">No node selected.</div>`;
    renderQueryPanel();
    ui.eventDetail.innerHTML = `<div class="empty">No event selected.</div>`;
    ui.eventList.innerHTML = "";
    setStatus(
      "Opened as a file. Run `cargo run --release --example web_sim --features harness`, then open http://127.0.0.1:8080",
      "error",
    );
    return;
  }
  stopPlayback();
  state.sim = null;
  clearAttackBrief();
  clearStats();
  ui.run.disabled = true;
  setStatus("Running simulation…");

  const params = new URLSearchParams({
    scenario: selectedScenario(),
    nodes: ui.nodes.value,
    sybils: ui.sybils.value,
    buckets: ui.buckets.value,
    k: ui.k.value,
    alpha: ui.alpha.value,
    seeds: ui.seeds.value,
    jitter: ui.jitter.value,
    reply_delay: ui.replyDelay.value,
    loss_per_mille: Number(ui.loss.value) * 10,
    duplicate_per_mille: Number(ui.duplicate.value) * 10,
    sweep_runs: ui.sweepRuns.value,
    schedule_seed: ui.scheduleSeed.value,
    latency: ui.latency.value,
    maintenance_minutes: ui.maintenanceMinutes.value,
  });

  try {
    const response = await fetch(`api/simulate?${params.toString()}`);
    const payload = await response.json();
    if (!response.ok) {
      throw new Error(payload.error ?? `request failed with ${response.status}`);
    }

    state.sim = payload;
    state.idToLabel = new Map(payload.actors.map((actor) => [actor.identity, actor.label]));
    state.labelToActor = new Map(payload.actors.map((actor) => [actor.label, actor.actor]));
    state.actorsById = new Map(payload.actors.map((actor) => [actor.actor, actor]));
    state.frame = -1;
    state.frameDetails = new Map();
    state.detailWanted = null;
    if (state.detailTimer != null) {
      clearTimeout(state.detailTimer);
      state.detailTimer = null;
    }
    resetNodeState();
    state.queryTarget = null;
    state.queryTargetFraction = null;
    if (payload.attack?.target) {
      state.queryTarget = BigInt(`0x${payload.attack.target}`);
      state.queryTargetFraction = targetFractionFromHex(payload.attack.target);
    }
    state.hoveredActor = null;
    state.hoveredBucket = null;
    invalidatePreviewState();
    state.selectedActor = payload.actors[0]?.actor ?? null;

    if (payload.frames.length === 0) {
      throw new Error("simulation produced no events");
    }

    const cfg = payload.config;
    const attack = payload.attack;
    const settled = payload.settled ? "settled" : "not settled";
    if (attack) {
      if ("attacked_lookups" in attack) {
        const mitigated = attack.attacked_all_attacker_lookups === 0;
        setStatus(`${cfg.scenario} · ${settled}`, mitigated ? "ok" : "attack");
      } else {
        setStatus(`${cfg.scenario} · ${settled}`, "attack");
      }
    } else {
      const metrics = payload.metrics;
      const convergence =
        metrics?.find_node_queries > 0
          ? ` · recall ${(metrics.mean_recall * 100).toFixed(1)}% · top ${(metrics.top_correct_fraction * 100).toFixed(1)}%${metrics.sweep_runs > 1 ? ` over ${metrics.sweep_runs} seeds (worst ${(metrics.worst_run_recall * 100).toFixed(1)}%)` : ""}`
          : "";
      setStatus(
        `${cfg.scenario} · ${settled}${convergence}`,
        payload.settled ? "ok" : "",
      );
    }
    ui.play.disabled = false;
    ui.back.disabled = false;
    ui.forward.disabled = false;
    seek(
      cfg.scenario === "vertical-target-eclipse" ||
        cfg.scenario === "vertical-target-eclipse-naive"
        ? payload.frames.length
        : 0,
    );
  } catch (error) {
    stopPlayback();
    state.sim = null;
    clearAttackBrief();
    clearStats();
    ui.play.disabled = true;
    ui.back.disabled = true;
    ui.forward.disabled = true;
    ui.graph.innerHTML = `<div class="empty">Simulation failed to load.</div>`;
    ui.inspector.innerHTML = `<div class="empty">No node selected.</div>`;
    renderQueryPanel();
    ui.eventDetail.innerHTML = `<div class="empty">No event selected.</div>`;
    ui.eventList.innerHTML = "";
    setStatus(`Simulation failed: ${error.message}`, "error");
  } finally {
    ui.run.disabled = false;
  }
}

ui.controls.addEventListener("submit", runSimulation);
document.querySelectorAll('input[name="scenario"]').forEach((input) => {
  input.addEventListener("change", syncScenarioControls);
});
ui.k.addEventListener("input", syncSybilDefault);
ui.sybils.addEventListener("input", () => {
  ui.sybils.dataset.auto = "false";
});
ui.clearTarget.addEventListener("click", clearQueryTarget);
ui.play.addEventListener("click", togglePlayback);
ui.back.addEventListener("click", () => {
  stopPlayback();
  seek(state.frame - 1);
});
ui.forward.addEventListener("click", () => {
  stopPlayback();
  seek(state.frame + 1);
});
ui.scrubber.addEventListener("input", () => {
  stopPlayback();
  seek(Number(ui.scrubber.value));
});

document.addEventListener("click", (event) => {
  if (!(event.target instanceof Element)) return;
  const ref = event.target.closest("[data-node-ref]");
  if (!ref || ref.closest(".node")) return;
  const actor = state.labelToActor.get(ref.dataset.nodeRef);
  if (actor == null) return;
  stopPlayback();
  state.selectedActor = actor;
  invalidatePreviewState();
  renderGraph();
  renderInspector();
  if (!state.playing && state.queryTarget != null) refreshPreview();
});

document.addEventListener("pointerover", (event) => {
  if (!(event.target instanceof Element)) return;
  const ref = event.target.closest("[data-node-ref]");
  if (!ref) return;
  const actor = state.labelToActor.get(ref.dataset.nodeRef);
  if (actor != null) setHoveredActor(actor);
});

document.addEventListener("pointerout", (event) => {
  if (!(event.target instanceof Element)) return;
  const ref = event.target.closest("[data-node-ref]");
  if (!ref) return;
  const related =
    event.relatedTarget instanceof Element
      ? event.relatedTarget.closest("[data-node-ref]")
      : null;
  if (related === ref) return;
  if (related) {
    const actor = state.labelToActor.get(related.dataset.nodeRef);
    if (actor != null) {
      setHoveredActor(actor);
      return;
    }
  }
  setHoveredActor(null);
});

document.addEventListener("keydown", (event) => {
  if (event.code === "Escape" && state.queryTarget != null) {
    event.preventDefault();
    clearQueryTarget();
    return;
  }
  if (
    event.target instanceof HTMLInputElement ||
    event.target instanceof HTMLSelectElement ||
    event.target instanceof HTMLTextAreaElement ||
    event.target instanceof HTMLButtonElement ||
    event.target instanceof HTMLElement && event.target.closest("summary, a, [contenteditable='true']")
  ) {
    return;
  }
  if (event.code === "Space") {
    event.preventDefault();
    togglePlayback();
  } else if (event.code === "ArrowLeft") {
    event.preventDefault();
    stopPlayback();
    seek(state.frame - 1);
  } else if (event.code === "ArrowRight") {
    event.preventDefault();
    stopPlayback();
    seek(state.frame + 1);
  }
});

ui.play.disabled = true;
ui.back.disabled = true;
ui.forward.disabled = true;
updateTargetToolbar();
syncScenarioControls();
setStatus("Configure a scenario and click Run simulation.");
ui.graph.innerHTML = `<div class="empty">Run a simulation to explore the routing graph.</div>`;
ui.inspector.innerHTML = `<div class="empty">No node selected.</div>`;
renderQueryPanel();
ui.eventDetail.innerHTML = `<div class="empty">No event selected.</div>`;

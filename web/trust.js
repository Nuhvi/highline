(() => {
  "use strict";

  const $ = (id) => document.getElementById(id);

  const ui = {
    form: $("trust-controls"),
    scenario: $("trust-scenario"),
    seed: $("trust-seed"),
    honest: $("trust-honest"),
    founders: $("trust-founders"),
    sybilRatio: $("trust-sybil-ratio"),
    sybilCount: $("trust-sybil-count"),
    leaky: $("trust-leaky"),
    growth: $("trust-growth"),
    adoption: $("trust-adoption"),
    reciprocity: $("trust-reciprocity"),
    shortcut: $("trust-shortcut"),
    k: $("trust-k"),
    supportCutoff: $("trust-support-cutoff"),
    supportCutoffValue: $("trust-support-cutoff-value"),
    editAnchors: $("trust-edit-anchors"),
    regenerate: $("trust-regenerate"),
    status: $("trust-status"),
    statAnchors: $("stat-anchors"),
    statHonestFlow: $("stat-honest-flow"),
    statInbound: $("stat-inbound"),
    statPoolMass: $("stat-pool-mass"),
    statPerSybil: $("stat-per-sybil"),
    observer: $("trust-observer"),
    targetMode: $("trust-target-mode"),
    target: $("trust-target"),
    sharedTargetControl: $("shared-target-control"),
    povAnchors: $("pov-anchors"),
    resetAnchors: $("reset-anchors"),
    povWarning: $("pov-warning"),
    graph: $("trust-graph"),
    inspector: $("trust-inspector"),
    zoomIn: $("zoom-in"),
    zoomOut: $("zoom-out"),
    zoomReset: $("zoom-reset"),
    zoomReadout: $("zoom-readout"),
    smallWorldStats: $("smallworld-stats"),
    bucketContext: $("bucket-context"),
    bucketObservers: $("bucket-observers"),
    bucketCaptured: $("bucket-captured"),
    bucketBlocked: $("bucket-blocked"),
    bucketShare: $("bucket-share"),
    bucketWorst: $("bucket-worst"),
    bucketVerdict: $("bucket-verdict"),
    bucketChart: $("bucket-chart"),
    bucketSummary: $("bucket-summary"),
    convergenceStats: $("convergence-stats"),
    convergenceBody: $("convergence-body"),
  };

  const SVG_NS = "http://www.w3.org/2000/svg";
  const VIEW_WIDTH = 960;
  const VIEW_HEIGHT = 640;
  const STAY_PROBABILITY = 0.85;
  const HONEST_GROUP_SIZE = 12;
  const BUCKET_COUNT = 256;
  const CHART_BUCKET_LIMIT = 20;
  const OBSERVER_SAMPLE_LIMIT = 24;
  const MAX_ZOOM = 12;
  const FLOW_EPSILON = 1e-12;
  const SYBIL_POOL_ID = "spool";

  const SCENARIOS = {
    bootstrap: {
      honest: 36,
      founders: 3,
      sybilRatio: 0,
      leaky: 0,
      growth: 0,
      adoption: 0,
      reciprocity: 50,
      shortcut: 10,
      k: 8,
      supportCutoff: 1.5,
    },
    growing: {
      honest: 60,
      founders: 3,
      sybilRatio: 0,
      leaky: 0,
      growth: 35,
      adoption: 25,
      reciprocity: 55,
      shortcut: 10,
      k: 8,
      supportCutoff: 1.0,
    },
    compromised: {
      honest: 60,
      founders: 3,
      sybilRatio: 5,
      leaky: 1,
      growth: 30,
      adoption: 20,
      reciprocity: 55,
      shortcut: 10,
      k: 8,
      supportCutoff: 1.0,
    },
    flood: {
      honest: 60,
      founders: 3,
      sybilRatio: 100,
      leaky: 1,
      growth: 30,
      adoption: 20,
      reciprocity: 55,
      shortcut: 10,
      k: 8,
      supportCutoff: 1.0,
    },
  };

  const state = {
    graph: null,
    activeObserverId: null,
    anchors: new Map(),
    targetMode: "shared",
    sharedTargetId: null,
    focus: null,
    hovered: null,
    flow: new Map(),
    maxFlowMass: 0,
    activeFlowEntry: null,
    flowCache: new Map(),
    targetCache: new Map(),
    supportCutoff: 0.015,
    reachedNodes: new Set(),
    previous: null,
    editAnchors: false,
    nodeEls: new Map(),
    edgeEls: new Map(),
    svg: null,
    zoom: 1,
    center: { x: VIEW_WIDTH / 2, y: VIEW_HEIGHT / 2 },
    baseView: { w: VIEW_WIDTH, h: VIEW_HEIGHT },
    currentView: { x: 0, y: 0, w: VIEW_WIDTH, h: VIEW_HEIGHT },
    pan: null,
    bucket: null,
    convergence: null,
  };

  function clamp(value, min, max) {
    return Math.min(max, Math.max(min, value));
  }

  function clampInt(value, min, max, fallback) {
    const parsed = Number.parseInt(value, 10);
    if (!Number.isFinite(parsed)) return fallback;
    return clamp(parsed, min, max);
  }

  function clampNumber(value, min, max, fallback) {
    const parsed = Number.parseFloat(value);
    if (!Number.isFinite(parsed)) return fallback;
    return clamp(parsed, min, max);
  }

  function hashSeed(text) {
    let hash = 2166136261 >>> 0;
    for (let i = 0; i < text.length; i += 1) {
      hash ^= text.charCodeAt(i);
      hash = Math.imul(hash, 16777619);
    }
    hash ^= hash >>> 16;
    hash = Math.imul(hash, 0x7feb352d);
    hash ^= hash >>> 15;
    hash = Math.imul(hash, 0x846ca68b);
    hash ^= hash >>> 16;
    return hash >>> 0;
  }

  function makeRng(seed) {
    let value = seed >>> 0;
    return () => {
      value = (value + 0x6d2b79f5) | 0;
      let t = Math.imul(value ^ (value >>> 15), 1 | value);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }

  function pick(items, rng) {
    return items[Math.floor(rng() * items.length)];
  }

  function shuffle(items, rng) {
    const copy = [...items];
    for (let i = copy.length - 1; i > 0; i -= 1) {
      const j = Math.floor(rng() * (i + 1));
      [copy[i], copy[j]] = [copy[j], copy[i]];
    }
    return copy;
  }

  const numberFormatter = new Intl.NumberFormat("en-US");

  function formatCount(value) {
    return numberFormatter.format(Math.round(value));
  }

  function formatCompactCount(value) {
    if (value >= 1000) {
      const thousands = value / 1000;
      const rounded = Number.isInteger(thousands) ? String(thousands) : thousands.toFixed(1);
      return `${rounded}k`;
    }
    return formatCount(value);
  }

  function formatPercent(value, digits = 1) {
    return `${(value * 100).toFixed(digits)}%`;
  }

  function formatPercentAdaptive(value) {
    const percent = value * 100;
    if (percent === 0) return "0%";
    if (Math.abs(percent) < 0.01) return `${percent.toFixed(4)}%`;
    if (Math.abs(percent) < 0.1) return `${percent.toFixed(3)}%`;
    if (Math.abs(percent) < 1) return `${percent.toFixed(2)}%`;
    return `${percent.toFixed(1)}%`;
  }

  function nodeMetrics(totalNodes) {
    if (totalNodes <= 36) return { radius: 15, fontSize: 9, minDistance: 38 };
    if (totalNodes <= 60) return { radius: 13, fontSize: 8, minDistance: 34 };
    if (totalNodes <= 100) return { radius: 11.5, fontSize: 7.3, minDistance: 31 };
    return { radius: 10.5, fontSize: 6.8, minDistance: 28.5 };
  }

  function readSettings() {
    const honest = clampInt(ui.honest.value, 12, 500, 36);
    const founders = clampInt(ui.founders.value, 2, Math.min(6, honest), 3);
    const sybilRatio = clampNumber(ui.sybilRatio.value, 0, 1000, 0);
    const sybilCount = sybilRatio > 0 ? Math.max(1, Math.round(honest * sybilRatio)) : 0;
    const leaky =
      sybilCount > 0
        ? clampInt(ui.leaky.value, 0, Math.min(10, honest - founders), 0)
        : 0;
    const growth = clampInt(ui.growth.value, 0, 100, 0);
    const adoption = clampInt(ui.adoption.value, 0, 100, 0);
    const reciprocity = clampInt(ui.reciprocity.value, 0, 100, 50);
    const shortcut = clampInt(ui.shortcut.value, 0, 50, 10);
    const k = clampInt(ui.k.value, 1, 32, 8);
    const seed = clampInt(ui.seed.value, 0, 99999, 7);
    return {
      scenario: ui.scenario.value,
      seed,
      honest,
      founders,
      sybilRatio,
      sybilCount,
      leaky,
      growth,
      adoption,
      reciprocity,
      shortcut,
      k,
    };
  }

  function writeSettings(settings) {
    ui.seed.value = String(settings.seed);
    ui.honest.value = String(settings.honest);
    ui.founders.value = String(settings.founders);
    ui.sybilRatio.value = String(settings.sybilRatio);
    ui.leaky.value = String(settings.leaky);
    ui.growth.value = String(settings.growth);
    ui.adoption.value = String(settings.adoption);
    ui.reciprocity.value = String(settings.reciprocity);
    ui.shortcut.value = String(settings.shortcut);
    ui.k.value = String(settings.k);
    ui.sybilCount.textContent = `${formatCompactCount(settings.sybilCount)} identities`;
    ui.sybilCount.title = `${formatCount(settings.sybilCount)} Sybil identities in the pool`;
    ui.leaky.disabled = settings.sybilCount === 0;
    ui.leaky.max = String(Math.min(10, settings.honest - settings.founders));
  }

  function applyScenario(name, { rebuild = true } = {}) {
    const preset = SCENARIOS[name] ?? SCENARIOS.bootstrap;
    ui.scenario.value = name;
    ui.honest.value = String(preset.honest);
    ui.founders.value = String(preset.founders);
    ui.sybilRatio.value = String(preset.sybilRatio);
    ui.leaky.value = String(preset.leaky);
    ui.growth.value = String(preset.growth);
    ui.adoption.value = String(preset.adoption);
    ui.reciprocity.value = String(preset.reciprocity);
    ui.shortcut.value = String(preset.shortcut);
    ui.k.value = String(preset.k);
    ui.supportCutoff.value = String(preset.supportCutoff);
    ui.supportCutoffValue.textContent = `${preset.supportCutoff.toFixed(2)}%`;
    if (rebuild) buildFromControls();
  }

  function buildSmallWorld(honestCount, shortcutProbability, rng) {
    const adjacency = Array.from({ length: honestCount }, () => new Set());
    if (honestCount <= 1) {
      return { adjacency, edges: [], stats: { clustering: 0, meanPath: 0, diameter: 0, components: 1 } };
    }

    const half = Math.max(1, Math.min(3, Math.floor((honestCount - 1) / 2)));
    const edgeKeys = new Set();
    const edges = [];

    function addEdge(a, b) {
      if (a === b) return false;
      const key = a < b ? `${a}|${b}` : `${b}|${a}`;
      if (edgeKeys.has(key)) return false;
      edgeKeys.add(key);
      adjacency[a].add(b);
      adjacency[b].add(a);
      edges.push([Math.min(a, b), Math.max(a, b)]);
      return true;
    }

    for (let i = 0; i < honestCount; i += 1) {
      for (let offset = 1; offset <= half; offset += 1) {
        addEdge(i, (i + offset) % honestCount);
      }
    }

    const rewired = [];
    for (const [a, b] of edges) {
      if (rng() >= shortcutProbability) {
        rewired.push([Math.min(a, b), Math.max(a, b)]);
        continue;
      }
      // Rewire from a randomly chosen endpoint so long-range shortcuts do
      // not systematically accumulate on low-index (older) identities.
      const anchor = rng() < 0.5 ? a : b;
      const other = anchor === a ? b : a;
      adjacency[a].delete(b);
      adjacency[b].delete(a);
      const oldKey = a < b ? `${a}|${b}` : `${b}|${a}`;
      edgeKeys.delete(oldKey);
      let replacement = -1;
      for (let attempt = 0; attempt < 60; attempt += 1) {
        const candidate = Math.floor(rng() * honestCount);
        if (candidate !== anchor && candidate !== other && !adjacency[anchor].has(candidate)) {
          replacement = candidate;
          break;
        }
      }
      if (replacement === -1) {
        adjacency[a].add(b);
        adjacency[b].add(a);
        edgeKeys.add(oldKey);
        rewired.push([Math.min(a, b), Math.max(a, b)]);
      } else {
        adjacency[anchor].add(replacement);
        adjacency[replacement].add(anchor);
        const key =
          anchor < replacement ? `${anchor}|${replacement}` : `${replacement}|${anchor}`;
        edgeKeys.add(key);
        rewired.push([Math.min(anchor, replacement), Math.max(anchor, replacement)]);
      }
    }

    const stats = smallWorldStats(adjacency);
    return { adjacency, edges: rewired, stats };
  }

  function smallWorldStats(adjacency) {
    const n = adjacency.length;
    if (n === 0) return { clustering: 0, meanPath: 0, diameter: 0, components: 0 };

    let clusteringSum = 0;
    for (let i = 0; i < n; i += 1) {
      const neighbors = [...adjacency[i]];
      const degree = neighbors.length;
      if (degree < 2) continue;
      let triangles = 0;
      for (let j = 0; j < neighbors.length; j += 1) {
        for (let k = j + 1; k < neighbors.length; k += 1) {
          if (adjacency[neighbors[j]].has(neighbors[k])) triangles += 1;
        }
      }
      clusteringSum += (2 * triangles) / (degree * (degree - 1));
    }

    let reachablePairs = 0;
    let pathSum = 0;
    let diameter = 0;
    const seenGlobally = new Array(n).fill(false);
    let components = 0;

    for (let start = 0; start < n; start += 1) {
      const distance = new Array(n).fill(-1);
      const queue = [start];
      distance[start] = 0;
      for (let head = 0; head < queue.length; head += 1) {
        const current = queue[head];
        for (const next of adjacency[current]) {
          if (distance[next] !== -1) continue;
          distance[next] = distance[current] + 1;
          queue.push(next);
        }
      }
      if (!seenGlobally[start]) {
        components += 1;
        for (let i = 0; i < n; i += 1) {
          if (distance[i] !== -1) seenGlobally[i] = true;
        }
      }
      for (let target = 0; target < n; target += 1) {
        if (target === start || distance[target] < 0) continue;
        reachablePairs += 1;
        pathSum += distance[target];
        if (distance[target] > diameter) diameter = distance[target];
      }
    }

    return {
      clustering: clusteringSum / n,
      meanPath: reachablePairs > 0 ? pathSum / reachablePairs : 0,
      diameter,
      components,
    };
  }

  function addTrustEdge(set, from, to) {
    if (from === to) return false;
    const key = `${from}>${to}`;
    if (set.has(key)) return false;
    set.add(key);
    return true;
  }

  function generateGraph(settings) {
    const honestCount = settings.honest;
    const founders = settings.founders;
    const sybilCount = settings.sybilCount;
    const growth = settings.growth / 100;
    const adoption = settings.adoption / 100;
    const reciprocity = settings.reciprocity / 100;
    const shortcut = settings.shortcut / 100;

    // Keep graph-shaping choices in separate deterministic streams. Changing
    // Growth, Adoption, Reciprocity, Sybil count, or leaky count must not
    // reroll the small-world substrate or founder choices.
    const topologyRng = makeRng(
      hashSeed(`trust-topology-v4:${settings.seed}:${honestCount}:${shortcut}`),
    );
    const founderRng = makeRng(
      hashSeed(`trust-founders-v4:${settings.seed}:${honestCount}:${founders}`),
    );
    const smallWorld = buildSmallWorld(honestCount, shortcut, topologyRng);
    const honestNodes = [];
    for (let index = 0; index < honestCount; index += 1) {
      const isFounder = index < founders;
      honestNodes.push({
        id: `h${index}`,
        label: isFounder ? `F${index + 1}` : `H${index - founders + 1}`,
        role: isFounder ? "founder" : "honest",
        index,
        pool: false,
        count: 1,
        cluster: Math.floor(index / HONEST_GROUP_SIZE),
        leaky: false,
        x: 0,
        y: 0,
      });
    }

    const trust = new Set();

    // Founders trust each other mutually.
    for (let a = 0; a < founders; a += 1) {
      for (let b = a + 1; b < founders; b += 1) {
        addTrustEdge(trust, `h${a}`, `h${b}`);
        addTrustEdge(trust, `h${b}`, `h${a}`);
      }
    }

    // Every newcomer starts by trusting a subset of the founders. Founders
    // never reciprocate merely because a newcomer trusts them.
    for (let index = founders; index < honestCount; index += 1) {
      const chosen = shuffle(
        Array.from({ length: founders }, (_, founder) => `h${founder}`),
        founderRng,
      ).slice(0, 1 + Math.floor(founderRng() * founders));
      for (const founderId of chosen) {
        addTrustEdge(trust, `h${index}`, founderId);
      }
    }

    // Orient small-world social contacts into trust. Each social edge has its
    // own deterministic coin stream, so changing a policy percentage changes
    // only the affected decisions on an otherwise fixed substrate.
    for (const [older, newer] of smallWorld.edges) {
      const edgeRng = makeRng(
        hashSeed(
          `trust-social-v4:${settings.seed}:${honestCount}:${founders}:${older}:${newer}`,
        ),
      );
      const olderTrustsNewer = edgeRng() < growth;
      let newerTrustsOlder = edgeRng() < growth;
      const mirrors = edgeRng() < reciprocity;
      if (olderTrustsNewer && !newerTrustsOlder && mirrors) {
        newerTrustsOlder = true;
      }
      if (olderTrustsNewer) addTrustEdge(trust, `h${older}`, `h${newer}`);
      if (newerTrustsOlder) addTrustEdge(trust, `h${newer}`, `h${older}`);
    }

    // Adoption is a limited referral channel. A willing newcomer receives at
    // most one one-way endorsement from an older member that is already
    // reachable from the founders' trust component. Prefer non-local contacts
    // so referrals can add links beyond the social ring.
    if (adoption > 0) {
      const outgoing = new Map(honestNodes.map((node) => [node.id, new Set()]));
      for (const key of trust) {
        const [from, to] = key.split(">");
        outgoing.get(from).add(to);
      }
      const reachable = new Set(honestNodes.slice(0, founders).map((node) => node.id));
      const queue = [...reachable];
      function expandReachable() {
        while (queue.length > 0) {
          const current = queue.pop();
          for (const next of outgoing.get(current) ?? []) {
            if (reachable.has(next)) continue;
            reachable.add(next);
            queue.push(next);
          }
        }
      }
      expandReachable();

      for (let newer = founders; newer < honestCount; newer += 1) {
        const decisionRng = makeRng(
          hashSeed(
            `trust-adoption-v4:${settings.seed}:${honestCount}:${founders}:${newer}`,
          ),
        );
        if (decisionRng() >= adoption) continue;
        const newerId = `h${newer}`;
        const socialContacts = smallWorld.adjacency[newer];
        const candidates = [];
        for (let older = 0; older < newer; older += 1) {
          const olderId = `h${older}`;
          if (!reachable.has(olderId)) continue;
          if (trust.has(`${olderId}>${newerId}`)) continue;
          candidates.push({
            olderId,
            nonLocal: !socialContacts.has(older),
          });
        }
        const nonLocal = candidates.filter((candidate) => candidate.nonLocal);
        const choices = nonLocal.length > 0 ? nonLocal : candidates;
        if (choices.length === 0) continue;
        const referrer = pick(choices, decisionRng);
        if (addTrustEdge(trust, referrer.olderId, newerId)) {
          outgoing.get(referrer.olderId).add(newerId);
          if (!reachable.has(newerId)) {
            reachable.add(newerId);
            queue.push(newerId);
            expandReachable();
          }
        }
      }
    }

    const incomingHonest = new Map(honestNodes.map((node) => [node.id, []]));
    const outgoingHonest = new Map(honestNodes.map((node) => [node.id, []]));
    const trustEdges = [...trust].map((key) => {
      const [from, to] = key.split(">");
      return { from, to };
    });
    trustEdges.sort((a, b) => {
      const ai = Number.parseInt(a.from.slice(1), 10);
      const bi = Number.parseInt(b.from.slice(1), 10);
      if (ai !== bi) return ai - bi;
      return Number.parseInt(a.to.slice(1), 10) - Number.parseInt(b.to.slice(1), 10);
    });
    for (const edge of trustEdges) {
      incomingHonest.get(edge.to).push(edge.from);
      outgoingHonest.get(edge.from).push(edge.to);
    }

    // Leaky endorsers remain honest identities. They are selected from
    // high-in-degree non-founders as a structural exposure heuristic.
    const leakyCandidates = honestNodes
      .filter((node) => node.role !== "founder")
      .map((node) => ({
        node,
        incoming: incomingHonest.get(node.id).length,
        degree: smallWorld.adjacency[node.index].size,
      }))
      .sort(
        (a, b) =>
          b.incoming - a.incoming || b.degree - a.degree || a.node.index - b.node.index,
      )
      .slice(0, settings.leaky)
      .map((entry) => entry.node);
    for (const node of leakyCandidates) node.leaky = true;

    const newcomerNodes = honestNodes.filter((node) => node.role !== "founder");
    const coveredNewcomers = newcomerNodes.filter(
      (node) => (incomingHonest.get(node.id) ?? []).length > 0,
    ).length;
    const cleanCoveredNewcomers = newcomerNodes.filter((node) =>
      (incomingHonest.get(node.id) ?? []).some((voucherId) => {
        const voucher = honestNodes[Number.parseInt(voucherId.slice(1), 10)];
        return voucher && !voucher.leaky;
      }),
    ).length;
    const inboundCoverage = {
      covered: coveredNewcomers,
      cleanCovered: cleanCoveredNewcomers,
      total: newcomerNodes.length,
      rate: newcomerNodes.length > 0 ? coveredNewcomers / newcomerNodes.length : 0,
      cleanRate: newcomerNodes.length > 0 ? cleanCoveredNewcomers / newcomerNodes.length : 0,
    };

    const nodes = [...honestNodes];
    let poolNode = null;
    if (sybilCount > 0) {
      poolNode = {
        id: SYBIL_POOL_ID,
        label: sybilCount === 1 ? "S1" : `S×${formatCount(sybilCount)}`,
        shortLabel: "S×",
        role: "sybil",
        index: honestCount,
        pool: true,
        count: sybilCount,
        cluster: Math.ceil(honestCount / HONEST_GROUP_SIZE),
        leaky: false,
        x: 0,
        y: 0,
      };
      nodes.push(poolNode);
    }

    // Merge opposite honest endorsements into a mutual render edge.
    const trustSet = trust;
    const visitedPairs = new Set();
    const honestRenderEdges = [];
    for (const edge of trustEdges) {
      const forward = `${edge.from}>${edge.to}`;
      if (visitedPairs.has(forward)) continue;
      const reverse = `${edge.to}>${edge.from}`;
      if (trustSet.has(reverse)) {
        visitedPairs.add(forward);
        visitedPairs.add(reverse);
        honestRenderEdges.push({ from: edge.from, to: edge.to, mutual: true });
      } else {
        visitedPairs.add(forward);
        honestRenderEdges.push({ from: edge.from, to: edge.to, mutual: false });
      }
    }

    const leakyIds = leakyCandidates.map((node) => node.id);
    const attackEdges =
      poolNode && leakyIds.length > 0
        ? leakyIds.map((from) => ({ from, to: poolNode.id }))
        : [];

    const graph = {
      settings,
      nodes,
      nodeById: new Map(nodes.map((node) => [node.id, node])),
      honestNodes,
      honestById: new Map(honestNodes.map((node) => [node.id, node])),
      founders: honestNodes.slice(0, founders),
      poolNode,
      sybilCount,
      totalIdentities: honestCount + sybilCount,
      honestCount,
      smallWorld,
      substrateEdges: smallWorld.edges,
      trust,
      trustEdges,
      incomingHonest,
      outgoingHonest,
      inboundCoverage,
      honestRenderEdges,
      attackEdges,
      leakyIds,
      flow: null,
    };

    graph.flow = buildFlowGraph(graph);
    const layoutRng = makeRng(
      hashSeed(
        `trust-layout-v4:${settings.seed}:${honestCount}:${founders}:${shortcut}:${sybilCount > 0 ? "pool" : "nopool"}`,
      ),
    );
    layoutGraph(graph, layoutRng);
    return graph;
  }

  function buildFlowGraph(graph) {
    const indexById = new Map(graph.nodes.map((node, index) => [node.id, index]));
    const outgoing = graph.nodes.map(() => []);
    for (const node of graph.nodes) {
      const from = indexById.get(node.id);
      if (node.pool) {
        // The pool is a symmetric group of Sybil identities that only endorse
        // each other, so its whole group circulates mass internally.
        outgoing[from] = [{ to: from, weight: 1 }];
        continue;
      }
      const targets = [];
      for (const targetId of graph.outgoingHonest.get(node.id) ?? []) {
        targets.push({ to: indexById.get(targetId), weight: 1 });
      }
      if (node.leaky && graph.poolNode) {
        // This voucher endorses every identity in the pool. Each is one
        // outgoing endorsement choice in the random walk.
        targets.push({ to: indexById.get(graph.poolNode.id), weight: graph.sybilCount });
      }
      outgoing[from] = targets;
    }
    return { indexById, outgoing };
  }

  function layoutGraph(graph, rng) {
    const metrics = nodeMetrics(graph.nodes.length);
    const clusterCount = Math.max(...graph.nodes.map((node) => node.cluster)) + 1;
    const useGrid = clusterCount > 5;
    let viewWidth = VIEW_WIDTH;
    let viewHeight = VIEW_HEIGHT;
    let maxRadius;
    const centers = new Map();

    if (useGrid) {
      const columns = Math.ceil(Math.sqrt(clusterCount * 1.35));
      const rows = Math.ceil(clusterCount / columns);
      const cellWidth = 190;
      const cellHeight = 178;
      const edge = 36;
      viewWidth = columns * cellWidth + edge * 2;
      viewHeight = rows * cellHeight + edge * 2;
      maxRadius = 74;

      for (let cluster = 0; cluster < clusterCount; cluster += 1) {
        const row = Math.floor(cluster / columns);
        const column = cluster % columns;
        const membersInRow = Math.min(columns, clusterCount - row * columns);
        const rowOffset = ((columns - membersInRow) * cellWidth) / 2;
        centers.set(cluster, {
          x: edge + rowOffset + cellWidth * (column + 0.5),
          y: edge + cellHeight * (row + 0.5),
        });
      }
    } else {
      const centerX = VIEW_WIDTH / 2;
      const centerY = VIEW_HEIGHT / 2 + 4;
      const rx = VIEW_WIDTH * 0.305;
      const ry = VIEW_HEIGHT * 0.255;
      maxRadius = clusterCount >= 5 ? 78 : 96;

      for (let cluster = 0; cluster < clusterCount; cluster += 1) {
        let angle;
        if (clusterCount === 1) {
          centers.set(cluster, { x: centerX, y: centerY });
          continue;
        }
        if (clusterCount === 2) {
          angle = cluster === 0 ? Math.PI : 0;
        } else {
          angle = -Math.PI / 2 + (cluster * Math.PI * 2) / clusterCount;
        }
        centers.set(cluster, {
          x: centerX + Math.cos(angle) * rx,
          y: centerY + Math.sin(angle) * ry,
        });
      }
    }

    graph.viewWidth = viewWidth;
    graph.viewHeight = viewHeight;

    const clusterMembers = new Map();
    for (const node of graph.nodes) {
      if (!clusterMembers.has(node.cluster)) clusterMembers.set(node.cluster, []);
      clusterMembers.get(node.cluster).push(node);
    }

    const localEdges = new Map();
    for (const [a, b] of graph.substrateEdges) {
      const first = graph.honestNodes[a];
      const second = graph.honestNodes[b];
      if (first.cluster !== second.cluster) continue;
      if (!localEdges.has(first.cluster)) localEdges.set(first.cluster, []);
      localEdges.get(first.cluster).push({ a: first.id, b: second.id });
    }

    for (const [cluster, members] of clusterMembers) {
      const center = centers.get(cluster);
      if (members.length === 1) {
        members[0].x = center.x;
        members[0].y = center.y;
        continue;
      }

      const count = members.length;
      const initialRadius = Math.min(70, 17 + count * 4.2);
      const phase = rng() * Math.PI * 2;
      for (let index = 0; index < count; index += 1) {
        const angle = phase + (index * Math.PI * 2) / count;
        const radius = initialRadius * (0.82 + rng() * 0.18);
        members[index].x = center.x + Math.cos(angle) * radius;
        members[index].y = center.y + Math.sin(angle) * radius;
      }

      const positions = new Map();
      for (const node of members) positions.set(node.id, { x: node.x, y: node.y });
      const edges = localEdges.get(cluster) ?? [];
      const spacing = metrics.minDistance + 8;
      const iterations = 240;

      for (let iteration = 0; iteration < iterations; iteration += 1) {
        const disp = new Map(members.map((node) => [node.id, { x: 0, y: 0 }]));

        for (let i = 0; i < count; i += 1) {
          const first = members[i];
          const firstPos = positions.get(first.id);
          for (let j = i + 1; j < count; j += 1) {
            const second = members[j];
            const secondPos = positions.get(second.id);
            let dx = firstPos.x - secondPos.x;
            let dy = firstPos.y - secondPos.y;
            let distance = Math.hypot(dx, dy);
            if (distance < 0.01) {
              const fallbackAngle = (i * 1.7 + j * 2.3) % (Math.PI * 2);
              dx = Math.cos(fallbackAngle);
              dy = Math.sin(fallbackAngle);
              distance = 1;
            }
            const force = (spacing * spacing) / Math.max(distance, 6);
            const ux = dx / distance;
            const uy = dy / distance;
            const firstDisp = disp.get(first.id);
            const secondDisp = disp.get(second.id);
            firstDisp.x += ux * force;
            firstDisp.y += uy * force;
            secondDisp.x -= ux * force;
            secondDisp.y -= uy * force;
          }
        }

        for (const edge of edges) {
          const firstPos = positions.get(edge.a);
          const secondPos = positions.get(edge.b);
          const dx = firstPos.x - secondPos.x;
          const dy = firstPos.y - secondPos.y;
          const distance = Math.hypot(dx, dy) || 1;
          const force = ((distance * distance) / spacing) * 0.72;
          const ux = dx / distance;
          const uy = dy / distance;
          const firstDisp = disp.get(edge.a);
          const secondDisp = disp.get(edge.b);
          firstDisp.x -= ux * force;
          firstDisp.y -= uy * force;
          secondDisp.x += ux * force;
          secondDisp.y += uy * force;
        }

        for (const node of members) {
          const pos = positions.get(node.id);
          const nodeDisp = disp.get(node.id);
          nodeDisp.x += (center.x - pos.x) * 0.34;
          nodeDisp.y += (center.y - pos.y) * 0.34;
        }

        const temperature = 7.5 * (1 - iteration / iterations) + 0.45;
        for (const node of members) {
          const pos = positions.get(node.id);
          const nodeDisp = disp.get(node.id);
          const length = Math.hypot(nodeDisp.x, nodeDisp.y);
          if (length > 0) {
            const step = Math.min(length, temperature);
            pos.x += (nodeDisp.x / length) * step;
            pos.y += (nodeDisp.y / length) * step;
          }
          const dx = pos.x - center.x;
          const dy = pos.y - center.y;
          const distance = Math.hypot(dx, dy);
          if (distance > maxRadius) {
            pos.x = center.x + (dx / distance) * maxRadius;
            pos.y = center.y + (dy / distance) * maxRadius;
          }
        }
      }

      const minCenterDistance = metrics.minDistance;
      for (let pass = 0; pass < 320; pass += 1) {
        let moved = false;
        for (let i = 0; i < count; i += 1) {
          const firstPos = positions.get(members[i].id);
          for (let j = i + 1; j < count; j += 1) {
            const secondPos = positions.get(members[j].id);
            let dx = firstPos.x - secondPos.x;
            let dy = firstPos.y - secondPos.y;
            let distance = Math.hypot(dx, dy);
            if (distance >= minCenterDistance) continue;
            if (distance < 0.01) {
              const fallbackAngle = (i * 1.3 + j * 2.1 + pass * 0.17) % (Math.PI * 2);
              dx = Math.cos(fallbackAngle);
              dy = Math.sin(fallbackAngle);
              distance = 1;
            }
            const push = (minCenterDistance - distance) * 0.52;
            const ux = dx / distance;
            const uy = dy / distance;
            firstPos.x += ux * push;
            firstPos.y += uy * push;
            secondPos.x -= ux * push;
            secondPos.y -= uy * push;
            moved = true;
          }
        }
        for (const node of members) {
          const pos = positions.get(node.id);
          const dx = pos.x - center.x;
          const dy = pos.y - center.y;
          const distance = Math.hypot(dx, dy);
          if (distance > maxRadius) {
            pos.x = center.x + (dx / distance) * maxRadius;
            pos.y = center.y + (dy / distance) * maxRadius;
          }
        }
        if (!moved) break;
      }

      for (const node of members) {
        const pos = positions.get(node.id);
        node.x = Math.min(viewWidth - 24, Math.max(24, pos.x));
        node.y = Math.min(viewHeight - 24, Math.max(24, pos.y));
      }
    }
  }

  function computeFlow(graph, roots) {
    const count = graph.nodes.length;
    const rootIds = [...roots].filter((id) => graph.flow.indexById.has(id));
    if (rootIds.length === 0) {
      return new Map(graph.nodes.map((node) => [node.id, 0]));
    }

    const rootIndices = rootIds.map((id) => graph.flow.indexById.get(id));
    const rootWeight = 1 / rootIndices.length;
    const restart = new Array(count).fill(0);
    for (const index of rootIndices) restart[index] = rootWeight;

    let current = restart.slice();
    let next = new Array(count).fill(0);

    for (let iteration = 0; iteration < 3000; iteration += 1) {
      for (let i = 0; i < count; i += 1) next[i] = (1 - STAY_PROBABILITY) * restart[i];
      let dangling = 0;

      for (let from = 0; from < count; from += 1) {
        const outgoing = graph.flow.outgoing[from];
        if (outgoing.length === 0) {
          dangling += STAY_PROBABILITY * current[from];
          continue;
        }
        let totalWeight = 0;
        for (const edge of outgoing) totalWeight += edge.weight;
        if (totalWeight <= 0) {
          dangling += STAY_PROBABILITY * current[from];
          continue;
        }
        const share = STAY_PROBABILITY * current[from];
        for (const edge of outgoing) {
          next[edge.to] += (share * edge.weight) / totalWeight;
        }
      }

      if (dangling > 0) {
        for (const index of rootIndices) next[index] += dangling * rootWeight;
      }

      let difference = 0;
      for (let i = 0; i < count; i += 1) difference += Math.abs(next[i] - current[i]);
      [current, next] = [next, current];
      if (difference < 1e-13) break;
    }

    return new Map(graph.nodes.map((node, index) => [node.id, current[index]]));
  }

  function anchorsForObserver(observerId) {
    return state.anchors.get(observerId) ?? new Set([observerId]);
  }

  function activeAnchors() {
    return anchorsForObserver(state.activeObserverId);
  }

  function anchorsKey(anchors) {
    return [...anchors].sort().join(",");
  }

  function nodeLabelFor(id) {
    return state.graph.nodeById.get(id)?.label ?? id;
  }

  function anchorsSummary(anchors) {
    const labels = [...anchors].map(nodeLabelFor);
    if (labels.length <= 3) return labels.join(", ");
    return `${labels.slice(0, 3).join(", ")} +${labels.length - 3}`;
  }

  function observerLabel(observerId) {
    const node = state.graph.nodeById.get(observerId);
    return node ? node.label : observerId;
  }

  function observerOptionLabel(node) {
    if (node.role === "founder") return `${node.label} · founder`;
    if (node.leaky) return `${node.label} · leaky`;
    return node.label;
  }

  function computeObserverView(observerId) {
    const graph = state.graph;
    const anchors = anchorsForObserver(observerId);
    const key = anchorsKey(anchors);
    const cached = state.flowCache.get(observerId);
    if (cached && cached.key === key) return cached;

    const flow = computeFlow(graph, anchors);
    let maxMass = 0;
    const reached = new Set();
    for (const node of graph.nodes) {
      const mass = flow.get(node.id) ?? 0;
      if (mass > maxMass) maxMass = mass;
      if (mass > FLOW_EPSILON) reached.add(node.id);
    }

    let honestFlow = 0;
    for (const node of graph.honestNodes) {
      if ((flow.get(node.id) ?? 0) > FLOW_EPSILON) honestFlow += 1;
    }
    const poolMass = graph.poolNode ? flow.get(graph.poolNode.id) ?? 0 : 0;
    const perSybilMass =
      graph.poolNode && graph.sybilCount > 0 ? poolMass / graph.sybilCount : 0;

    let reachableInbound = 0;
    let cleanReachableInbound = 0;
    for (const node of graph.honestNodes) {
      if (node.role === "founder") continue;
      const incoming = graph.incomingHonest.get(node.id) ?? [];
      const flowIncoming = incoming.filter(
        (voucherId) => (flow.get(voucherId) ?? 0) > FLOW_EPSILON,
      );
      if (flowIncoming.length > 0) {
        reachableInbound += 1;
        if (flowIncoming.some((voucherId) => !graph.nodeById.get(voucherId)?.leaky)) {
          cleanReachableInbound += 1;
        }
      }
    }

    const entry = {
      key,
      observerId,
      anchors: new Set(anchors),
      flow,
      maxMass,
      reached,
      stats: {
        honestFlow,
        poolMass,
        perSybilMass,
        reachableInbound,
        cleanReachableInbound,
      },
    };
    state.flowCache.set(observerId, entry);
    return entry;
  }

  function syncActiveView() {
    const entry = computeObserverView(state.activeObserverId);
    state.activeFlowEntry = entry;
    state.flow = entry.flow;
    state.maxFlowMass = entry.maxMass;
    state.reachedNodes = entry.reached;
    return entry;
  }

  function flowLevel(mass, maxMass) {
    if (mass <= FLOW_EPSILON) return 0;
    if (maxMass <= 0) return 1;
    const ratio = clamp(mass / maxMass, 0, 1);
    // A logarithmic gradient keeps small but nonzero flow visible alongside
    // the anchor's much larger mass. This is descriptive, not a cutoff.
    const scaled = Math.log10(1 + ratio * 999) / 3;
    return 1 + Math.min(3, Math.floor(scaled * 4));
  }

  function anchorNodes() {
    return [...activeAnchors()].map((id) => state.graph.nodeById.get(id)).filter(Boolean);
  }

  function roleLabel(node) {
    if (node.pool) return "Sybil pool";
    if (node.leaky) return "Leaky endorser";
    if (node.role === "founder") return "Founder";
    return "Honest member";
  }

  function clusterLabel(node) {
    if (node.pool) return `${formatCount(node.count)} identities · one aggregate pool`;
    if (node.role === "founder") return "founding trust anchor";
    return "newcomer / member";
  }

  function flowStats() {
    return state.activeFlowEntry.stats;
  }

  function statusTextAndClass() {
    const graph = state.graph;
    const anchors = activeAnchors();
    if (anchors.size === 0) {
      return {
        className: "status",
        text: `Observer ${observerLabel(state.activeObserverId)} has no anchors — trust flow is zero. Shift-click a node, or edit anchors, to add one.`,
      };
    }
    const stats = flowStats();
    const sybilText = graph.poolNode
      ? `Sybil pool holds ${formatPercentAdaptive(stats.poolMass)} total (${formatPercentAdaptive(stats.perSybilMass)} per Sybil)`
      : "No Sybil identities in this scenario";
    const leakyAnchor = anchors.has(SYBIL_POOL_ID);
    return {
      className: "status",
      text: `Observer ${observerLabel(state.activeObserverId)} · anchors ${anchorsSummary(anchors)} · ${formatCount(stats.honestFlow)} of ${formatCount(graph.honestCount)} honest nodes receive flow · ${sybilText}${leakyAnchor ? " · leaky anchor (Sybil identity trusted)" : ""}`,
    };
  }

  function renderStats() {
    const graph = state.graph;
    const stats = flowStats();
    const coverage = graph.inboundCoverage;
    ui.statAnchors.textContent = String(activeAnchors().size);
    ui.statHonestFlow.textContent = `${formatCount(stats.honestFlow)} / ${formatCount(graph.honestCount)}`;
    ui.statInbound.textContent =
      coverage.total > 0
        ? `${formatCount(stats.reachableInbound)} / ${formatCount(coverage.total)} (${formatPercent(stats.reachableInbound / coverage.total, 0)})`
        : "—";
    ui.statPoolMass.textContent = graph.poolNode
      ? formatPercentAdaptive(stats.poolMass)
      : "—";
    ui.statPerSybil.textContent = graph.poolNode
      ? formatPercentAdaptive(stats.perSybilMass)
      : "—";
  }

  function renderStatus() {
    const { className, text } = statusTextAndClass();
    ui.status.className = className;
    ui.status.textContent = text;
  }

  function renderSmallWorldStats() {
    const graph = state.graph;
    const stats = graph.smallWorld.stats;
    const coverage = graph.inboundCoverage;
    ui.smallWorldStats.innerHTML = `
      <span class="sw-item" title="Average local clustering coefficient of the honest social substrate">clustering <strong>${stats.clustering.toFixed(2)}</strong></span>
      <span class="sw-item" title="Average shortest path length between reachable honest identities">mean path <strong>${stats.meanPath.toFixed(2)}</strong></span>
      <span class="sw-item" title="Largest shortest path length in the honest social substrate">diameter <strong>${stats.diameter}</strong></span>
      <span class="sw-item" title="Connected components of the honest social substrate">components <strong>${stats.components}</strong></span>
      <span class="sw-item" title="Newcomers with at least one incoming honest endorsement, regardless of whether its endorser receives flow">structural inbound <strong>${formatCount(coverage.covered)} / ${formatCount(coverage.total)}</strong></span>
      <span class="sw-item" title="Honest identities whose endorsement list leaks to the entire Sybil pool">leaky <strong>${formatCount(graph.leakyIds.length)}</strong></span>
    `;
  }

  function renderPovWarning() {
    const anchors = activeAnchors();
    const leakyAnchor = anchors.has(SYBIL_POOL_ID);
    ui.povWarning.hidden = !leakyAnchor;
    if (!leakyAnchor) {
      ui.povWarning.textContent = "";
      return;
    }
    ui.povWarning.textContent = `Leaky anchor: observer ${observerLabel(state.activeObserverId)} trusts the Sybil pool as an anchor. That POV starts inside attacker-controlled identities; the bucket verdict below still uses actual support and capture rather than treating every Sybil as fully eligible.`;
  }

  function applyViewBox() {
    const base = state.baseView;
    const zoom = state.zoom;
    const width = base.w / zoom;
    const height = base.h / zoom;
    let x = clamp(state.center.x - width / 2, 0, Math.max(0, base.w - width));
    let y = clamp(state.center.y - height / 2, 0, Math.max(0, base.h - height));
    state.center = { x: x + width / 2, y: y + height / 2 };
    state.currentView = { x, y, w: width, h: height };
    if (state.svg) {
      state.svg.setAttribute(
        "viewBox",
        `${x.toFixed(2)} ${y.toFixed(2)} ${width.toFixed(2)} ${height.toFixed(2)}`,
      );
    }
    ui.zoomReadout.textContent = `${Math.round(zoom * 100)}%`;
    ui.graph.classList.toggle("is-zoomed", zoom > 1.001);
    ui.zoomOut.disabled = zoom <= 1.001;
    ui.zoomReset.disabled = zoom <= 1.001;
  }

  function resetZoom() {
    state.zoom = 1;
    state.center = { x: state.baseView.w / 2, y: state.baseView.h / 2 };
    state.currentView = { x: 0, y: 0, w: state.baseView.w, h: state.baseView.h };
    ui.graph.scrollLeft = 0;
    ui.graph.scrollTop = 0;
    applyViewBox();
  }

  function zoomAt(nextZoom, clientX, clientY) {
    if (!state.svg) return;
    const targetZoom = clamp(nextZoom, 1, MAX_ZOOM);
    if (Math.abs(targetZoom - state.zoom) < 1e-4) return;
    const rect = state.svg.getBoundingClientRect();
    let anchorX = clientX;
    let anchorY = clientY;
    if (typeof anchorX !== "number" || typeof anchorY !== "number") {
      const visible = ui.graph.getBoundingClientRect();
      anchorX = visible.left + visible.width / 2;
      anchorY = visible.top + visible.height / 2;
    }
    let u = 0.5;
    let v = 0.5;
    if (rect.width > 0 && rect.height > 0) {
      u = clamp((anchorX - rect.left) / rect.width, 0, 1);
      v = clamp((anchorY - rect.top) / rect.height, 0, 1);
    }
    const old = state.currentView;
    const worldX = old.x + u * old.w;
    const worldY = old.y + v * old.h;
    const base = state.baseView;
    const width = base.w / targetZoom;
    const height = base.h / targetZoom;
    const nextX = clamp(worldX - u * width, 0, Math.max(0, base.w - width));
    const nextY = clamp(worldY - v * height, 0, Math.max(0, base.h - height));
    state.zoom = targetZoom;
    state.center = { x: nextX + width / 2, y: nextY + height / 2 };
    applyViewBox();
  }

  function poolRadiusFor(metrics) {
    if (!state.graph || !state.graph.poolNode) return 28;
    return Math.max(25, Math.round(metrics.radius * 1.85));
  }

  function renderGraph() {
    const graph = state.graph;
    state.nodeEls = new Map();
    state.edgeEls = new Map();
    state.svg = null;
    ui.graph.replaceChildren();

    const svg = document.createElementNS(SVG_NS, "svg");
    const graphWidth = graph.viewWidth;
    const graphHeight = graph.viewHeight;
    svg.setAttribute("viewBox", `0 0 ${graphWidth} ${graphHeight}`);
    svg.setAttribute("role", "group");
    svg.setAttribute("aria-label", "Directed trust graph");
    svg.style.width =
      graph.nodes.length > 48 ? `${Math.max(960, graphWidth)}px` : "100%";

    const metrics = nodeMetrics(graph.nodes.length);
    const radius = metrics.radius;
    const fontSize = metrics.fontSize;
    const poolRadius = poolRadiusFor(metrics);
    const arrowSize = Math.max(6.2, Math.min(8.7, radius * 0.55));

    const defs = document.createElementNS(SVG_NS, "defs");
    function addArrowMarker(id, fill, size = arrowSize) {
      const half = size / 2;
      const marker = document.createElementNS(SVG_NS, "marker");
      marker.setAttribute("id", id);
      marker.setAttribute("viewBox", `0 0 ${size} ${size}`);
      marker.setAttribute("refX", size.toFixed(2));
      marker.setAttribute("refY", half.toFixed(2));
      marker.setAttribute("markerWidth", size.toFixed(2));
      marker.setAttribute("markerHeight", size.toFixed(2));
      marker.setAttribute("markerUnits", "userSpaceOnUse");
      marker.setAttribute("orient", "auto-start-reverse");
      const arrow = document.createElementNS(SVG_NS, "path");
      arrow.setAttribute(
        "d",
        `M 0 0 L ${size.toFixed(2)} ${half.toFixed(2)} L 0 ${size.toFixed(2)} z`,
      );
      arrow.setAttribute("fill", fill);
      marker.append(arrow);
      defs.append(marker);
    }
    addArrowMarker("trust-arrow-honest", "#788b98");
    addArrowMarker("trust-arrow-attack", "rgba(180, 35, 35, 0.88)", arrowSize + 0.6);
    addArrowMarker("trust-arrow-loop", "#c17a76");
    svg.append(defs);

    const edgeLayer = document.createElementNS(SVG_NS, "g");
    edgeLayer.setAttribute("aria-hidden", "true");
    const nodeLayer = document.createElementNS(SVG_NS, "g");
    svg.append(edgeLayer, nodeLayer);

    function endpointRadius(id) {
      const node = graph.nodeById.get(id);
      return node && node.pool ? poolRadius : radius;
    }

    function appendSegment(edge, options) {
      const a = graph.nodeById.get(edge.from);
      const b = graph.nodeById.get(edge.to);
      const dx = b.x - a.x;
      const dy = b.y - a.y;
      const length = Math.hypot(dx, dy) || 1;
      const ux = dx / length;
      const uy = dy / length;
      const startTrim = endpointRadius(edge.from) + 2.5;
      const endTrim = endpointRadius(edge.to) + 2.5;
      const line = document.createElementNS(SVG_NS, "line");
      line.setAttribute("x1", (a.x + ux * startTrim).toFixed(2));
      line.setAttribute("y1", (a.y + uy * startTrim).toFixed(2));
      line.setAttribute("x2", (b.x - ux * endTrim).toFixed(2));
      line.setAttribute("y2", (b.y - uy * endTrim).toFixed(2));
      line.setAttribute("class", options.className);
      if (options.markerStart) line.setAttribute("marker-start", options.markerStart);
      if (options.markerEnd) line.setAttribute("marker-end", options.markerEnd);
      line.dataset.a = edge.from;
      line.dataset.b = edge.to;
      edgeLayer.append(line);
      state.edgeEls.set(options.key, line);
    }

    let edgeCounter = 0;
    for (const edge of graph.honestRenderEdges) {
      const marker = "url(#trust-arrow-honest)";
      appendSegment(edge, {
        className: "edge honest-edge",
        markerStart: edge.mutual ? marker : null,
        markerEnd: marker,
        key: `u:${edge.from}:${edge.to}:${edgeCounter++}`,
      });
    }

    for (const edge of graph.attackEdges) {
      appendSegment(edge, {
        className: "edge attack-edge",
        markerStart: null,
        markerEnd: "url(#trust-arrow-attack)",
        key: `a:${edge.from}:${edge.to}:${edgeCounter++}`,
      });
    }

    if (graph.poolNode) {
      const pool = graph.poolNode;
      const r = poolRadius + 3;
      const path = document.createElementNS(SVG_NS, "path");
      const x = pool.x;
      const y = pool.y;
      path.setAttribute(
        "d",
        `M ${(x + r * 0.72).toFixed(2)} ${(y - r * 0.68).toFixed(2)} C ${(x + r * 1.75).toFixed(2)} ${(y - r * 1.45).toFixed(2)}, ${(x + r * 1.65).toFixed(2)} ${(y + r * 0.35).toFixed(2)}, ${(x + r * 0.68).toFixed(2)} ${(y + r * 0.72).toFixed(2)}`,
      );
      path.setAttribute("class", "edge sybil-edge self-loop");
      path.setAttribute("marker-end", "url(#trust-arrow-loop)");
      path.dataset.a = pool.id;
      path.dataset.b = pool.id;
      edgeLayer.append(path);
      state.edgeEls.set("pool-loop", path);
    }

    for (const node of graph.nodes) {
      const isPool = Boolean(node.pool);
      const nodeRadius = isPool ? poolRadius : radius;
      const group = document.createElementNS(SVG_NS, "g");
      group.setAttribute("class", `node is-${node.role} is-flow-0${node.leaky ? " is-leaky" : ""}${isPool ? " is-pool" : ""}`);
      group.setAttribute("transform", `translate(${node.x.toFixed(2)} ${node.y.toFixed(2)})`);
      group.setAttribute("tabindex", "0");
      group.setAttribute("role", "button");
      group.setAttribute("aria-pressed", "false");
      group.dataset.id = node.id;

      const rootRing = document.createElementNS(SVG_NS, "circle");
      rootRing.setAttribute("class", "node-ring");
      rootRing.setAttribute("r", (nodeRadius + 4.5).toFixed(2));

      const hoverRing = document.createElementNS(SVG_NS, "circle");
      hoverRing.setAttribute("class", "node-hover-ring");
      hoverRing.setAttribute("r", (nodeRadius + 8).toFixed(2));

      const circle = document.createElementNS(SVG_NS, "circle");
      circle.setAttribute("class", "node-circle");
      circle.setAttribute("r", nodeRadius.toFixed(2));

      const label = document.createElementNS(SVG_NS, "text");
      label.setAttribute("class", "node-label");
      label.setAttribute(
        "style",
        `font-size:${isPool ? Math.max(7.2, Math.min(9, nodeRadius * 0.29)) : fontSize}px`,
      );
      label.setAttribute("y", isPool ? "-1.8" : "0.5");
      label.textContent = node.label;

      let subLabel = null;
      if (isPool) {
        subLabel = document.createElementNS(SVG_NS, "text");
        subLabel.setAttribute("class", "pool-sub");
        subLabel.setAttribute("y", "9.5");
        subLabel.textContent = "POOL";
      }

      const rootBadge = document.createElementNS(SVG_NS, "g");
      rootBadge.setAttribute("class", "root-badge");
      const badgeOffset = nodeRadius * 0.74;
      const badgeRadius = isPool ? 7 : radius >= 14 ? 7 : radius >= 12 ? 6 : 5.5;
      rootBadge.setAttribute(
        "transform",
        `translate(${badgeOffset.toFixed(2)} ${(-badgeOffset).toFixed(2)})`,
      );
      const badgeCircle = document.createElementNS(SVG_NS, "circle");
      badgeCircle.setAttribute("r", badgeRadius.toFixed(1));
      const badgeStar = document.createElementNS(SVG_NS, "text");
      badgeStar.setAttribute("y", "0.5");
      badgeStar.setAttribute("style", `font-size:${(badgeRadius * 1.25).toFixed(1)}px`);
      badgeStar.textContent = "★";
      rootBadge.append(badgeCircle, badgeStar);

      let compBadge = null;
      if (!isPool) {
        compBadge = document.createElementNS(SVG_NS, "g");
        compBadge.setAttribute("class", "leak-badge");
        compBadge.setAttribute(
          "transform",
          `translate(${(-badgeOffset).toFixed(2)} ${badgeOffset.toFixed(2)})`,
        );
        const compCircle = document.createElementNS(SVG_NS, "circle");
        compCircle.setAttribute("r", (badgeRadius - 0.8).toFixed(1));
        const compText = document.createElementNS(SVG_NS, "text");
        compText.setAttribute("y", "0.4");
        compText.setAttribute("style", `font-size:${(badgeRadius * 1.15).toFixed(1)}px`);
        compText.textContent = "!";
        compBadge.append(compCircle, compText);
      }

      const title = document.createElementNS(SVG_NS, "title");
      title.textContent = node.label;

      const hit = document.createElementNS(SVG_NS, "circle");
      hit.setAttribute("class", "node-hit");
      hit.setAttribute(
        "r",
        isPool
          ? (nodeRadius + 4).toFixed(2)
          : Math.min(nodeRadius + 6, metrics.minDistance / 2 + 0.25).toFixed(2),
      );

      group.append(rootRing, hoverRing, circle, label);
      if (subLabel) group.append(subLabel);
      group.append(rootBadge);
      if (compBadge) group.append(compBadge);
      group.append(title, hit);

      group.addEventListener("mouseenter", () => setHover(node.id));
      group.addEventListener("mouseleave", () => {
        if (state.hovered === node.id) clearHover();
      });
      group.addEventListener("focus", () => setHover(node.id));
      group.addEventListener("blur", () => {
        if (state.hovered === node.id) clearHover();
      });
      group.addEventListener("click", (event) => activateNode(node.id, event));
      group.addEventListener("keydown", (event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          activateNode(node.id, event);
        }
      });

      nodeLayer.append(group);
      state.nodeEls.set(node.id, { el: group, title });
    }

    ui.graph.append(svg);
    state.svg = svg;
    state.zoom = 1;
    state.center = { x: graphWidth / 2, y: graphHeight / 2 };
    state.baseView = { w: graphWidth, h: graphHeight };
    ui.graph.scrollLeft = 0;
    ui.graph.scrollTop = 0;
    applyViewBox();

    svg.addEventListener("pointerdown", (event) => {
      if (event.button !== 0 || state.zoom <= 1.001) return;
      if (event.target.closest(".node")) return;
      event.preventDefault();
      state.pan = {
        pointerId: event.pointerId,
        startX: event.clientX,
        startY: event.clientY,
        view: { ...state.currentView },
        rect: svg.getBoundingClientRect(),
      };
      ui.graph.classList.add("is-panning");
    });
  }

  function clearHover() {
    if (state.hovered === null) return;
    state.hovered = null;
    for (const edge of state.edgeEls.values()) edge.classList.remove("is-hover");
    renderInspector();
  }

  function setHover(id) {
    if (state.hovered === id) return;
    state.hovered = id;
    for (const edge of state.edgeEls.values()) {
      edge.classList.toggle("is-hover", edge.dataset.a === id || edge.dataset.b === id);
    }
    renderInspector();
  }

  function updateGraphState() {
    const graph = state.graph;
    if (!graph) return;
    const maxMass = state.maxFlowMass;
    const anchors = activeAnchors();

    for (const node of graph.nodes) {
      const entry = state.nodeEls.get(node.id);
      if (!entry) continue;
      const anchor = anchors.has(node.id);
      const mass = state.flow.get(node.id) ?? 0;
      const hasFlow = mass > FLOW_EPSILON;
      const level = flowLevel(mass, maxMass);
      const perIdentity = node.pool ? mass / node.count : mass;
      for (let step = 0; step <= 4; step += 1) {
        entry.el.classList.toggle(`is-flow-${step}`, level === step);
      }
      entry.el.classList.toggle("is-root", anchor);
      entry.el.classList.toggle("is-leaky", Boolean(node.leaky));
      entry.el.setAttribute("aria-pressed", anchor ? "true" : "false");
      entry.el.setAttribute(
        "aria-label",
        node.pool
          ? `Sybil pool of ${formatCount(node.count)} identities, ${anchor ? "anchor, " : ""}${hasFlow ? "receives flow" : "no flow"}, total mass ${formatPercentAdaptive(mass)}, per identity ${formatPercentAdaptive(perIdentity)}`
          : `${node.label}, ${roleLabel(node)}, ${anchor ? "anchor, " : ""}${hasFlow ? "receives flow" : "no flow"}, trust mass ${formatPercentAdaptive(mass)}`,
      );
      entry.title.textContent = node.pool
        ? `${node.label} · ${formatCount(node.count)} identities · ${anchor ? "anchor · " : ""}${hasFlow ? "receives flow" : "no flow"} · total ${formatPercentAdaptive(mass)} · per identity ${formatPercentAdaptive(perIdentity)}`
        : `${node.label} · ${roleLabel(node)} · ${anchor ? "anchor · " : ""}${hasFlow ? "receives flow" : "no flow"} · ${formatPercentAdaptive(mass)}`;
    }
  }

  function diffForCurrent() {
    const previous = state.previous;
    if (!previous) return null;
    const gained = [];
    const lost = [];
    for (const node of state.graph.nodes) {
      const now = state.reachedNodes.has(node.id);
      const before = previous.reached.has(node.id);
      if (now && !before) gained.push(node);
      if (!now && before) lost.push(node);
    }
    return { previous, gained, lost };
  }

  function chipHtml(node, prefix, className) {
    const classes = ["diff-chip", className, node.role === "sybil" ? "sybil" : ""]
      .filter(Boolean)
      .join(" ");
    return `<span class="${classes}" title="${roleLabel(node)}">${prefix}${node.label}</span>`;
  }

  function diffChips(nodes, prefix, className) {
    if (nodes.length === 0) return "";
    const shown = nodes.slice(0, 18);
    const extra = nodes.length - shown.length;
    const chips = shown.map((node) => chipHtml(node, prefix, className)).join("");
    return chips + (extra > 0 ? `<span class="diff-chip ${className}">${prefix}${extra} more</span>` : "");
  }

  function neighborCounts(node) {
    if (node.pool) {
      return {
        trusts: node.count > 1 ? node.count - 1 : 0,
        trustedBy: state.graph.attackEdges.filter((edge) => edge.to === node.id).length,
        mutual: 0,
      };
    }
    const outgoing = state.graph.outgoingHonest.get(node.id) ?? [];
    const incoming = state.graph.incomingHonest.get(node.id) ?? [];
    let mutual = 0;
    for (const target of outgoing) {
      if (state.graph.trust.has(`${target}>${node.id}`)) mutual += 1;
    }
    return {
      trusts: outgoing.length,
      trustedBy: incoming.length,
      mutual,
      leaks: Boolean(node.leaky && state.graph.poolNode),
    };
  }

  function renderInspector() {
    const graph = state.graph;
    if (!graph) {
      ui.inspector.innerHTML = "";
      return;
    }

    const focusId = state.hovered ?? state.focus;
    const node = graph.nodeById.get(focusId);
    const anchors = activeAnchors();
    const anchor = anchors.has(focusId);
    const mass = state.flow.get(focusId) ?? 0;
    const hasFlow = mass > FLOW_EPSILON;
    const observerName = observerLabel(state.activeObserverId);
    let focusHtml = "";

    if (node) {
      const badge = anchor
        ? `<span class="badge root">Anchor</span>`
        : hasFlow
          ? `<span class="badge reached">Receives flow</span>`
          : `<span class="badge">No flow</span>`;
      const neighbors = neighborCounts(node);
      let explanation;
      if (node.pool) {
        const perIdentity = mass / node.count;
        if (anchor) {
          explanation =
            "This observer trusts a Sybil identity as an anchor, so the pool is a leaky anchor. That seeds flow into the pool, but it does not make every Sybil fully eligible; region support and actual capture still decide the bucket result.";
        } else if (hasFlow) {
          explanation = `The pool receives ${formatPercentAdaptive(mass)} of total flow in observer ${observerName}'s POV, and each of its ${formatCount(node.count)} identities receives ${formatPercentAdaptive(perIdentity)}. Flow is a neutral diagnostic: adding Sybils splits the pool mass across more identities, while total pool mass can stay the same or rise. Bucket admission is tested separately with per-region support.`;
        } else {
          explanation = `No trust flow reaches this pool in observer ${observerName}'s POV. Each of the ${formatCount(node.count)} identities has zero flow mass.`;
        }
        focusHtml = `
          <section class="inspector-section">
            <span class="kicker">${state.hovered ? "Hovered pool" : "Current focus"}</span>
            <div class="focus-head">
              <div class="focus-node pool ${hasFlow ? "" : "no-flow"}">S×</div>
              <div class="focus-title">
                <h2>Sybil pool</h2>
                <p>${formatCount(node.count)} identities · one aggregate node</p>
              </div>
              ${badge}
            </div>
            <div class="focus-mass">
              <strong>${formatPercentAdaptive(mass)}</strong>
              <span>total pool mass · neutral diagnostic</span>
            </div>
            <p>${explanation}</p>
            <div class="assessment-list compact">
              <div class="assessment-row"><span>Per-Sybil mass</span><strong>${formatPercentAdaptive(perIdentity)}</strong></div>
              <div class="assessment-row"><span>Leaked endorsements in</span><strong>${neighbors.trustedBy} leaky endorser${neighbors.trustedBy === 1 ? "" : "s"}</strong></div>
              <div class="assessment-row"><span>Internal endorsements</span><strong>complete clique (model)</strong></div>
            </div>
          </section>
        `;
      } else {
        const explanationParts = [];
        if (anchor) {
          explanationParts.push(
            anchors.size === 1
              ? `This is the only anchor for observer ${observerName}, so every restart begins here. Anchors bypass the support cutoff but are ranked by actual support, never an artificial score of 1.`
              : `This is one of ${anchors.size} equal anchors for observer ${observerName}, so each restart weight is ${formatPercent(1 / anchors.size, 1)}. Anchors bypass the support cutoff but are ranked by actual support.`,
          );
        } else if (hasFlow) {
          explanationParts.push(
            `This node receives ${formatPercentAdaptive(mass)} of the restart mass in observer ${observerName}'s POV. Fill strength is a neutral flow gradient, not an admission decision; bucket eligibility is tested separately with per-region support.`,
          );
        } else {
          explanationParts.push(
            `No trust flow reaches this node in observer ${observerName}'s POV. It can still be checked in a target region using per-region support.`,
          );
        }
        if (node.leaky) {
          explanationParts.push(
            "This identity remains honest and can still be an observer or candidate, but its endorsement list leaks to every identity in the Sybil pool.",
          );
        }
        const clickHint = state.editAnchors
          ? "click to toggle as anchor"
          : "click to view as observer · shift-click to toggle anchor";
        focusHtml = `
          <section class="inspector-section">
            <span class="kicker">${state.hovered ? "Hovered node" : "Current focus"}</span>
            <div class="focus-head">
              <div class="focus-node ${hasFlow ? "" : "no-flow"}${node.leaky ? " leaky" : ""}">${node.label}</div>
              <div class="focus-title">
                <h2>${roleLabel(node)}</h2>
                <p>${clusterLabel(node)} · ${clickHint}</p>
              </div>
              ${badge}
            </div>
            <div class="focus-mass">
              <strong>${formatPercentAdaptive(mass)}</strong>
              <span>of total trust flow · neutral diagnostic</span>
            </div>
            <p>${explanationParts.join(" ")}</p>
            <div class="assessment-list compact">
              <div class="assessment-row"><span>Honest trusts</span><strong>${neighbors.trusts}</strong></div>
              <div class="assessment-row"><span>Trusted by</span><strong>${neighbors.trustedBy}</strong></div>
              <div class="assessment-row"><span>Mutual links</span><strong>${neighbors.mutual}</strong></div>
              ${neighbors.leaks ? `<div class="assessment-row warn"><span>Leaked pool endorsement</span><strong>all ${formatCount(graph.sybilCount)} Sybils</strong></div>` : ""}
            </div>
          </section>
        `;
      }
    }

    const anchorChips =
      anchors.size > 0
        ? [...anchors]
            .map((id) => `<span class="root-chip">${nodeLabelFor(id)}</span>`)
            .join("")
        : `<span class="empty-note">No anchors selected.</span>`;
    const stats = flowStats();
    const coverage = graph.inboundCoverage;
    const leakyAnchor = anchors.has(SYBIL_POOL_ID);
    const diff = diffForCurrent();
    let diffHtml;

    if (!diff) {
      diffHtml = `<p class="empty-note">Switch observer or edit anchors to compare which nodes receive flow across two POVs.</p>`;
    } else {
      const previousText = diff.previous.label;
      const gainedChips = diffChips(diff.gained, "+", "gained");
      const lostChips = diffChips(diff.lost, "−", "lost");
      if (diff.gained.length === 0 && diff.lost.length === 0) {
        diffHtml = `<p class="diff-copy">Compared with ${previousText}: <strong>the flow-reached set is unchanged</strong>. Individual flow masses can still differ.</p>`;
      } else {
        diffHtml = `
          <p class="diff-copy">Compared with ${previousText}: <strong>+${diff.gained.length}</strong> nodes gained flow, <strong>−${diff.lost.length}</strong> lost flow.</p>
          <div class="diff-list">${gainedChips}${lostChips}</div>
        `;
      }
    }

    const structuralText =
      coverage.total > 0
        ? `${formatCount(coverage.covered)} / ${formatCount(coverage.total)} (${formatPercent(coverage.rate, 0)})`
        : "—";
    const cleanText =
      coverage.total > 0
        ? `${formatCount(coverage.cleanCovered)} / ${formatCount(coverage.total)} (${formatPercent(coverage.cleanRate, 0)})`
        : "—";
    const reachableText =
      coverage.total > 0
        ? `${formatCount(stats.reachableInbound)} / ${formatCount(coverage.total)} (${formatPercent(stats.reachableInbound / coverage.total, 0)})`
        : "—";

    ui.inspector.innerHTML = `
      ${focusHtml}
      <section class="inspector-section">
        <span class="kicker">Observer POV</span>
        <div class="root-chips"><span class="root-chip active">${observerName}</span>${anchorChips}</div>
        <div class="assessment-list">
          <div class="assessment-row"><span>Honest with flow</span><strong>${formatCount(stats.honestFlow)} / ${formatCount(graph.honestCount)}</strong></div>
          <div class="assessment-row" title="Newcomers with at least one incoming honest endorsement in the graph"><span>Structural inbound</span><strong>${structuralText}</strong></div>
          <div class="assessment-row" title="Structural inbound coverage from non-leaky endorsers only"><span>Clean structural inbound</span><strong>${cleanText}</strong></div>
          <div class="assessment-row" title="Newcomers with an incoming endorsement from a voucher carrying flow in this POV"><span>Reachable inbound</span><strong>${reachableText}</strong></div>
          <div class="assessment-row"><span>Sybil pool mass</span><strong>${graph.poolNode ? formatPercentAdaptive(stats.poolMass) : "—"}</strong></div>
          <div class="assessment-row"><span>Per-Sybil mass</span><strong>${graph.poolNode ? formatPercentAdaptive(stats.perSybilMass) : "—"}</strong></div>
          ${leakyAnchor ? `<div class="assessment-row warn"><span>Anchor sanity</span><strong>leaky (Sybil anchor)</strong></div>` : ""}
        </div>
        <p>${graph.leakyIds.length} leaky endorser${graph.leakyIds.length === 1 ? "" : "s"}${graph.poolNode ? ` each leak an endorsement to all ${formatCount(graph.sybilCount)} Sybil identities` : ""}. Shift-click a node — including the Sybil pool — to toggle it as an anchor for this observer.</p>
      </section>
      <section class="inspector-section">
        <span class="kicker">Change from previous POV</span>
        ${diffHtml}
      </section>
    `;
  }

  function binomialHalf(n, rng) {
    if (n <= 0) return 0;
    if (n <= 60) {
      let count = 0;
      for (let index = 0; index < n; index += 1) {
        if (rng() < 0.5) count += 1;
      }
      return count;
    }
    const u1 = Math.max(1e-12, rng());
    const u2 = rng();
    const z = Math.sqrt(-2 * Math.log(u1)) * Math.cos(2 * Math.PI * u2);
    return clamp(Math.round(n * 0.5 + z * Math.sqrt(n * 0.25)), 0, n);
  }

  function sampleSybilBucketCounts(total, targetId) {
    const counts = new Array(BUCKET_COUNT).fill(0);
    if (total <= 0) return counts;
    const rng = makeRng(
      hashSeed(
        `trust-sybil-buckets-v4:${state.graph.settings.seed}:${targetId}:${total}`,
      ),
    );
    let remaining = total;
    for (let bucket = 0; bucket < BUCKET_COUNT - 1 && remaining > 0; bucket += 1) {
      // Conditional on not being in a shallower bucket, a uniform identity is
      // in this bucket or deeper with probability 1/2.
      const here = binomialHalf(remaining, rng);
      counts[bucket] = here;
      remaining -= here;
    }
    if (remaining > 0) counts[BUCKET_COUNT - 1] += remaining;
    return counts;
  }

  function getTargetModel(targetId) {
    const cached = state.targetCache.get(targetId);
    if (cached) return cached;
    const graph = state.graph;
    const buckets = Array.from({ length: BUCKET_COUNT }, () => ({
      honest: [],
      sybilCount: 0,
    }));
    const sybilCounts = sampleSybilBucketCounts(graph.sybilCount, targetId);
    for (let bucket = 0; bucket < BUCKET_COUNT; bucket += 1) {
      buckets[bucket].sybilCount = sybilCounts[bucket];
    }
    for (const candidate of graph.honestNodes) {
      if (candidate.id === targetId) continue;
      const hash = hashSeed(
        `trust-bucket-v4:${graph.settings.seed}:${targetId}:${candidate.id}`,
      );
      const uniform = (hash + 0.5) / 4294967296;
      const bucket = clamp(
        Math.floor(-Math.log2(Math.max(1e-12, uniform))),
        0,
        BUCKET_COUNT - 1,
      );
      buckets[bucket].honest.push(candidate);
    }
    const model = { targetId, buckets };
    state.targetCache.set(targetId, model);
    return model;
  }

  function computeBucketView(observerId, targetId) {
    const graph = state.graph;
    const observerView = computeObserverView(observerId);
    const anchors = observerView.anchors;
    const flow = observerView.flow;
    const model = getTargetModel(targetId);
    const K = graph.settings.k;
    const supportCutoff = state.supportCutoff;
    const leakyIds = graph.leakyIds;
    const sybilCount = graph.sybilCount;
    const chartRows = Array.from({ length: CHART_BUCKET_LIMIT }, () => ({
      honest: 0,
      sybil: 0,
      empty: K,
      captured: false,
    }));
    const selectedHonest = new Set();
    let captured = 0;
    let blocked = 0;
    let filledSlots = 0;
    let sybilSlots = 0;
    let worstSlots = 0;
    let lastVisible = -1;

    for (let bucketIndex = 0; bucketIndex < BUCKET_COUNT; bucketIndex += 1) {
      const bucket = model.buckets[bucketIndex];
      const hasSybils = bucket.sybilCount > 0;
      if (bucket.honest.length === 0 && !hasSybils) continue;
      if (bucketIndex < CHART_BUCKET_LIMIT) {
        lastVisible = Math.max(lastVisible, bucketIndex);
      }

      const denominators = new Map();
      for (const candidate of bucket.honest) {
        for (const voucher of graph.incomingHonest.get(candidate.id) ?? []) {
          denominators.set(voucher, (denominators.get(voucher) ?? 0) + 1);
        }
      }
      if (hasSybils) {
        for (const voucher of leakyIds) {
          denominators.set(voucher, (denominators.get(voucher) ?? 0) + bucket.sybilCount);
        }
      }

      const eligibleHonest = [];
      for (const candidate of bucket.honest) {
        let support = 0;
        for (const voucher of graph.incomingHonest.get(candidate.id) ?? []) {
          const denominator = denominators.get(voucher) ?? 0;
          if (denominator > 0) support += (flow.get(voucher) ?? 0) / denominator;
        }
        const isAnchor = anchors.has(candidate.id);
        if (isAnchor || support >= supportCutoff - 1e-12) {
          eligibleHonest.push({ node: candidate, support });
        }
      }
      eligibleHonest.sort(
        (a, b) => b.support - a.support || a.node.index - b.node.index,
      );

      let sybilSupport = 0;
      if (hasSybils) {
        for (const voucher of leakyIds) {
          const denominator = denominators.get(voucher) ?? 0;
          if (denominator > 0) sybilSupport += (flow.get(voucher) ?? 0) / denominator;
        }
        if (graph.poolNode && sybilCount > 1) {
          const poolMass = flow.get(graph.poolNode.id) ?? 0;
          // Complete-clique internal endorsements, with self-endorsement
          // excluded. With one Sybil in the bucket all other Sybils endorse it;
          // with b >= 2 the exact per-target support is M / b.
          if (bucket.sybilCount === 1) {
            sybilSupport += (poolMass * (sybilCount - 1)) / sybilCount;
          } else {
            sybilSupport += poolMass / bucket.sybilCount;
          }
        }
      }
      const sybilEligible = hasSybils && sybilSupport >= supportCutoff - 1e-12;

      let honestCursor = 0;
      let sybilCursor = 0;
      let honestSlots = 0;
      let bucketSybilSlots = 0;
      while (honestSlots + bucketSybilSlots < K) {
        const honestSupport =
          honestCursor < eligibleHonest.length
            ? eligibleHonest[honestCursor].support
            : -Infinity;
        const availableSybil =
          sybilEligible && sybilCursor < bucket.sybilCount ? sybilSupport : -Infinity;
        if (honestSupport === -Infinity && availableSybil === -Infinity) break;
        if (honestSupport >= availableSybil) {
          selectedHonest.add(eligibleHonest[honestCursor].node.id);
          honestCursor += 1;
          honestSlots += 1;
        } else {
          sybilCursor += 1;
          bucketSybilSlots += 1;
        }
      }

      const filled = honestSlots + bucketSybilSlots;
      const empty = K - filled;
      const withoutSybils = Math.min(K, eligibleHonest.length);
      const blockedHere = Math.max(0, withoutSybils - honestSlots);
      const capturedHere = bucketSybilSlots === K && filled === K;

      filledSlots += filled;
      sybilSlots += bucketSybilSlots;
      blocked += blockedHere;
      if (capturedHere) captured += 1;
      if (bucketSybilSlots > worstSlots) worstSlots = bucketSybilSlots;

      if (bucketIndex < CHART_BUCKET_LIMIT) {
        const row = chartRows[bucketIndex];
        row.honest = honestSlots;
        row.sybil = bucketSybilSlots;
        row.empty = empty;
        row.captured = capturedHere;
      }
    }

    return {
      observerId,
      targetId,
      K,
      supportCutoff,
      captured,
      blocked,
      checkedBuckets: BUCKET_COUNT,
      filledSlots,
      sybilSlots,
      worstSlots,
      sybilCount,
      leakyCount: leakyIds.length,
      leakyAnchor: anchors.has(SYBIL_POOL_ID),
      chartRows,
      lastVisible,
      selectedHonest,
    };
  }

  function bucketVerdict(view) {
    const K = view.K;
    const share = view.filledSlots > 0 ? view.sybilSlots / view.filledSlots : 0;
    if (view.captured > 0) {
      return {
        className: "danger",
        short: "Captured",
        text: `Bucket filling succeeds: Sybils capture ${formatCount(view.captured)} of ${formatCount(view.checkedBuckets)} buckets in this view by taking all ${K} slots.`,
      };
    }
    if (view.blocked > 0) {
      return {
        className: "warn",
        short: "Pressure",
        text: `Partial pressure: no bucket is fully captured, but Sybils displace ${formatCount(view.blocked)} eligible honest candidate${view.blocked === 1 ? "" : "s"} from capacity in this view.`,
      };
    }
    if (view.sybilSlots > 0) {
      return {
        className: "ok",
        short: "Contained",
        text: `Contained: Sybils hold ${formatPercentAdaptive(share)} of filled slots, but capture no bucket and displace no honest candidate in this view.`,
      };
    }
    if (view.sybilCount === 0) {
      return { className: "ok", short: "No Sybils", text: "No Sybil identities in this scenario." };
    }
    if (view.leakyCount === 0 && !view.leakyAnchor) {
      return {
        className: "ok",
        short: "Contained",
        text: "Contained: no leaky endorser endorses the Sybil pool, so no Sybil is eligible.",
      };
    }
    return {
      className: "ok",
      short: "Contained",
      text: `Contained: Sybils are diluted below the ${formatPercent(view.supportCutoff, 2)} support cutoff in every sampled bucket of this view.`,
    };
  }

  function convergenceObserverIds() {
    const graph = state.graph;
    const honest = graph.honestNodes;
    const ids = [];
    function add(id) {
      if (id && !ids.includes(id) && ids.length < OBSERVER_SAMPLE_LIMIT) ids.push(id);
    }
    add(state.activeObserverId);
    for (const founder of graph.founders) add(founder.id);
    for (const leakyId of graph.leakyIds) add(leakyId);
    if (honest.length <= OBSERVER_SAMPLE_LIMIT) {
      for (const node of honest) add(node.id);
    } else {
      const remainingSlots = Math.max(0, OBSERVER_SAMPLE_LIMIT - ids.length);
      for (let index = 0; index < remainingSlots; index += 1) {
        const position =
          remainingSlots <= 1
            ? Math.floor(honest.length / 2)
            : Math.round((index * (honest.length - 1)) / (remainingSlots - 1));
        add(honest[position].id);
      }
    }
    return ids;
  }

  function computeConvergence() {
    if (state.targetMode !== "shared") return null;
    const targetId = state.sharedTargetId;
    const ids = convergenceObserverIds();
    const entries = ids.map((observerId) => {
      const view = computeBucketView(observerId, targetId);
      const anchors = anchorsForObserver(observerId);
      const verdict = bucketVerdict(view);
      return {
        observerId,
        label: observerLabel(observerId),
        anchorsLabel: anchorsSummary(anchors),
        anchorCount: anchors.size,
        leakyAnchor: anchors.has(SYBIL_POOL_ID),
        view,
        verdict,
      };
    });

    let overlapSum = 0;
    let overlapPairs = 0;
    let minOverlap = 1;
    for (let a = 0; a < entries.length; a += 1) {
      for (let b = a + 1; b < entries.length; b += 1) {
        const first = entries[a].view.selectedHonest;
        const second = entries[b].view.selectedHonest;
        let intersection = 0;
        for (const id of first) {
          if (second.has(id)) intersection += 1;
        }
        const union = first.size + second.size - intersection;
        const jaccard = union === 0 ? 1 : intersection / union;
        overlapSum += jaccard;
        overlapPairs += 1;
        if (jaccard < minOverlap) minOverlap = jaccard;
      }
    }

    const classCounts = { ok: 0, warn: 0, danger: 0 };
    for (const entry of entries) classCounts[entry.verdict.className] += 1;
    let modalClass = "ok";
    for (const key of ["ok", "warn", "danger"]) {
      if (classCounts[key] > classCounts[modalClass]) modalClass = key;
    }
    const modalCount = classCounts[modalClass];
    return {
      targetId,
      targetLabel: nodeLabelFor(targetId),
      entries,
      total: entries.length,
      avgOverlap: overlapPairs > 0 ? overlapSum / overlapPairs : 1,
      minOverlap: overlapPairs > 0 ? minOverlap : 1,
      modalClass,
      modalCount,
      verdictAgreement: entries.length > 0 ? modalCount / entries.length : 0,
      leakyPovs: entries.filter((entry) => entry.leakyAnchor).length,
    };
  }

  function renderBucketChart(view) {
    if (view.lastVisible < 0) {
      ui.bucketChart.innerHTML = `<p class="bucket-empty">No candidates appeared in the first ${CHART_BUCKET_LIMIT} distance buckets for this target.</p>`;
      return;
    }
    const rows = [];
    const denominator = view.K;
    for (let index = 0; index <= view.lastVisible; index += 1) {
      const row = view.chartRows[index];
      const honestPercent = (row.honest / denominator) * 100;
      const sybilPercent = (row.sybil / denominator) * 100;
      rows.push(`
        <div class="bucket-row${row.captured ? " is-captured" : ""}" title="Bucket ${index}: ${row.honest} honest, ${row.sybil} Sybil, ${row.empty} empty of ${view.K} slots">
          <span class="bucket-index">b${index}</span>
          <div class="bucket-bar">
            <i class="bucket-seg honest" style="width:${honestPercent.toFixed(2)}%"></i>
            <i class="bucket-seg sybil" style="width:${sybilPercent.toFixed(2)}%"></i>
          </div>
          <span class="bucket-row-note">H ${row.honest} · S ${row.sybil}</span>
        </div>
      `);
    }
    ui.bucketChart.innerHTML = rows.join("");
  }

  function renderConvergencePanel(convergence) {
    if (state.targetMode !== "shared") {
      ui.convergenceStats.innerHTML =
        '<span class="sw-item">local table mode</span>';
      ui.convergenceBody.innerHTML =
        '<p class="empty-note">Switch <strong>Target</strong> to <strong>Shared target</strong> to compare observers on the same target ID and bucket layout.</p>';
      return;
    }
    if (!convergence) {
      ui.convergenceStats.innerHTML = "";
      ui.convergenceBody.innerHTML = "";
      return;
    }
    const activeId = state.activeObserverId;
    ui.convergenceStats.innerHTML = `
      <span class="sw-item" title="Observers included in the comparison">observers <strong>${formatCount(convergence.total)}</strong></span>
      <span class="sw-item" title="Average pairwise Jaccard overlap of selected honest candidate sets across observers">avg overlap <strong>${formatPercent(convergence.avgOverlap, 0)}</strong></span>
      <span class="sw-item" title="Lowest pairwise Jaccard overlap between any two compared observers">min overlap <strong>${formatPercent(convergence.minOverlap, 0)}</strong></span>
      <span class="sw-item" title="Number of observers whose bucket verdict matches the most common verdict">verdict agreement <strong>${formatCount(convergence.modalCount)} / ${formatCount(convergence.total)}</strong></span>
      <span class="sw-item" title="Observers whose anchors include a Sybil identity">leaky POVs <strong>${formatCount(convergence.leakyPovs)}</strong></span>
    `;
    const rows = convergence.entries.map((entry) => {
      const view = entry.view;
      return `
        <div class="conv-row${entry.observerId === activeId ? " is-active" : ""}${entry.leakyAnchor ? " is-leaky" : ""}">
          <div class="conv-observer">
            <strong>${entry.label}</strong>
            <small>anchors ${entry.anchorsLabel}${entry.leakyAnchor ? " · leaky anchor" : ""}</small>
          </div>
          <span class="conv-verdict ${entry.verdict.className}">${entry.verdict.short}</span>
          <div class="conv-metrics">
            selected ${formatCount(view.selectedHonest.size)} honest · captured ${formatCount(view.captured)} · displaced ${formatCount(view.blocked)} · worst ${view.worstSlots}/${view.K}
          </div>
        </div>
      `;
    });
    ui.convergenceBody.innerHTML = `
      <p class="convergence-target">Shared target <strong>${convergence.targetLabel}</strong> · same target-relative buckets and Sybil IDs for every observer; only anchors and flow differ.</p>
      <div class="conv-list">${rows.join("")}</div>
    `;
  }

  function renderBucketPanel() {
    const graph = state.graph;
    if (!graph) return;
    const targetId =
      state.targetMode === "shared" ? state.sharedTargetId : state.activeObserverId;
    const bucket = computeBucketView(state.activeObserverId, targetId);
    state.bucket = bucket;
    const convergence =
      state.targetMode === "shared" ? computeConvergence() : null;
    state.convergence = convergence;
    const K = bucket.K;
    const activeName = observerLabel(state.activeObserverId);
    const targetName = nodeLabelFor(targetId);
    const anchorText = anchorsSummary(activeAnchors());

    ui.bucketContext.innerHTML = `Observer <strong>${activeName}</strong> (anchors ${anchorText}) → ${
      state.targetMode === "shared"
        ? `shared target <strong>${targetName}</strong>`
        : `own ID <strong>${targetName}</strong> as target`
    }.`;
    ui.bucketObservers.textContent = convergence ? String(convergence.total) : "1";
    ui.bucketCaptured.textContent = `${formatCount(bucket.captured)} / ${formatCount(bucket.checkedBuckets)}`;
    ui.bucketBlocked.textContent = formatCount(bucket.blocked);
    const share = bucket.filledSlots > 0 ? bucket.sybilSlots / bucket.filledSlots : 0;
    ui.bucketShare.textContent = formatPercentAdaptive(share);
    ui.bucketWorst.textContent = `${bucket.worstSlots} / ${K}`;

    const verdict = bucketVerdict(bucket);
    ui.bucketVerdict.className = `bucket-verdict ${verdict.className}`;
    ui.bucketVerdict.textContent = verdict.text;

    renderBucketChart(bucket);
    ui.bucketSummary.textContent = `Observer ${activeName} → target ${targetName} · K = ${K} · support cutoff ${formatPercent(bucket.supportCutoff, 2)} · ${formatCount(bucket.sybilCount)} Sybils from ${bucket.leakyCount} leaky endorser${bucket.leakyCount === 1 ? "" : "s"} · ${formatCount(bucket.checkedBuckets)} buckets checked · ${formatCount(bucket.filledSlots)} filled slots, ${formatCount(bucket.sybilSlots)} held by Sybils.`;
    renderConvergencePanel(convergence);
  }

  function renderPovControls() {
    if (!state.graph) return;
    ui.observer.value = state.activeObserverId;
    ui.targetMode.value = state.targetMode;
    ui.target.value = state.sharedTargetId ?? "";
    ui.sharedTargetControl.hidden = state.targetMode !== "shared";
    const anchors = activeAnchors();
    ui.povAnchors.innerHTML =
      anchors.size > 0
        ? [...anchors]
            .map((id) => `<span class="root-chip">${nodeLabelFor(id)}</span>`)
            .join("")
        : `<span class="empty-note">No anchors selected.</span>`;
  }

  function populatePovSelects() {
    const honest = state.graph.honestNodes;
    const options = honest
      .map(
        (node) =>
          `<option value="${node.id}">${observerOptionLabel(node)}</option>`,
      )
      .join("");
    ui.observer.innerHTML = options;
    ui.target.innerHTML = options;
  }

  function refreshPanels() {
    renderPovControls();
    renderStats();
    renderStatus();
    renderSmallWorldStats();
    renderPovWarning();
    updateGraphState();
    renderInspector();
    renderBucketPanel();
  }

  function snapshotCurrent() {
    const entry =
      state.activeFlowEntry ?? computeObserverView(state.activeObserverId);
    return {
      label: `observer ${observerLabel(state.activeObserverId)} (anchors ${anchorsSummary(anchorsForObserver(state.activeObserverId))})`,
      reached: new Set(entry.reached),
    };
  }

  function rememberCurrentView() {
    if (!state.graph || !state.activeObserverId) return;
    state.previous = snapshotCurrent();
  }

  function setActiveObserver(id) {
    if (!state.graph || !state.graph.honestById.has(id)) return;
    state.focus = id;
    if (id === state.activeObserverId) {
      renderInspector();
      return;
    }
    rememberCurrentView();
    state.activeObserverId = id;
    syncActiveView();
    refreshPanels();
  }

  function toggleAnchor(nodeId) {
    const graph = state.graph;
    if (!graph || !graph.nodeById.has(nodeId) || !state.activeObserverId) return;
    rememberCurrentView();
    const next = new Set(activeAnchors());
    if (next.has(nodeId)) next.delete(nodeId);
    else next.add(nodeId);
    state.anchors.set(state.activeObserverId, next);
    state.flowCache.delete(state.activeObserverId);
    syncActiveView();
    refreshPanels();
  }

  function resetAnchors() {
    if (!state.graph || !state.activeObserverId) return;
    const current = activeAnchors();
    if (current.size === 1 && current.has(state.activeObserverId)) return;
    rememberCurrentView();
    state.anchors.set(
      state.activeObserverId,
      new Set([state.activeObserverId]),
    );
    state.flowCache.delete(state.activeObserverId);
    syncActiveView();
    refreshPanels();
  }

  function activateNode(id, event) {
    const graph = state.graph;
    const node = graph.nodeById.get(id);
    const edit = state.editAnchors || Boolean(event && event.shiftKey);
    if (edit) {
      state.focus = id;
      toggleAnchor(id);
      return;
    }
    if (node && !node.pool) {
      setActiveObserver(id);
      return;
    }
    state.focus = id;
    renderInspector();
  }

  function applySupportCutoffFromControl() {
    const percentage = Number(ui.supportCutoff.value);
    state.supportCutoff = percentage / 100;
    ui.supportCutoffValue.textContent = `${percentage.toFixed(2)}%`;
  }

  function defaultObserverFor(graph) {
    return graph.honestNodes[graph.founders.length] ?? graph.honestNodes[0];
  }

  function defaultSharedTargetFor(graph) {
    return graph.honestNodes[graph.honestNodes.length - 1] ?? graph.honestNodes[0];
  }

  function buildFromControls() {
    const settings = readSettings();
    writeSettings(settings);
    state.graph = generateGraph(settings);
    state.previous = null;
    state.hovered = null;
    state.anchors = new Map(
      state.graph.honestNodes.map((node) => [node.id, new Set([node.id])]),
    );
    state.flowCache.clear();
    state.targetCache.clear();
    state.activeObserverId = defaultObserverFor(state.graph).id;
    state.focus = state.activeObserverId;
    state.sharedTargetId = defaultSharedTargetFor(state.graph).id;
    state.targetMode = ui.targetMode.value || "shared";
    state.editAnchors = ui.editAnchors.checked;
    applySupportCutoffFromControl();
    populatePovSelects();
    syncActiveView();
    renderGraph();
    refreshPanels();
  }

  function endPan(event) {
    if (!state.pan) return;
    if (event && event.pointerId !== state.pan.pointerId) return;
    state.pan = null;
    ui.graph.classList.remove("is-panning");
  }

  ui.form.addEventListener("submit", (event) => event.preventDefault());

  ui.scenario.addEventListener("change", () => {
    applyScenario(ui.scenario.value);
  });

  for (const input of [
    ui.seed,
    ui.honest,
    ui.founders,
    ui.sybilRatio,
    ui.leaky,
    ui.growth,
    ui.adoption,
    ui.reciprocity,
    ui.shortcut,
    ui.k,
  ]) {
    input.addEventListener("change", () => buildFromControls());
  }

  ui.seed.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      buildFromControls();
    }
  });

  ui.regenerate.addEventListener("click", () => {
    const current = clampInt(ui.seed.value, 0, 99999, 7);
    ui.seed.value = String((current + 1) % 100000);
    buildFromControls();
  });

  ui.supportCutoff.addEventListener("input", () => {
    applySupportCutoffFromControl();
    refreshPanels();
  });

  ui.editAnchors.addEventListener("change", () => {
    state.editAnchors = ui.editAnchors.checked;
    renderInspector();
  });

  ui.observer.addEventListener("change", () => {
    setActiveObserver(ui.observer.value);
  });

  ui.targetMode.addEventListener("change", () => {
    state.targetMode = ui.targetMode.value;
    refreshPanels();
  });

  ui.target.addEventListener("change", () => {
    state.sharedTargetId = ui.target.value;
    refreshPanels();
  });

  ui.resetAnchors.addEventListener("click", resetAnchors);

  ui.zoomIn.addEventListener("click", () => zoomAt(state.zoom * 1.35));
  ui.zoomOut.addEventListener("click", () => zoomAt(state.zoom / 1.35));
  ui.zoomReset.addEventListener("click", resetZoom);

  ui.graph.addEventListener(
    "wheel",
    (event) => {
      if (!(event.ctrlKey || event.metaKey)) return;
      event.preventDefault();
      const factor = Math.exp(-event.deltaY * 0.0015);
      zoomAt(state.zoom * factor, event.clientX, event.clientY);
    },
    { passive: false },
  );

  window.addEventListener("pointermove", (event) => {
    if (!state.pan || event.pointerId !== state.pan.pointerId) return;
    const pan = state.pan;
    const base = state.baseView;
    const dx = event.clientX - pan.startX;
    const dy = event.clientY - pan.startY;
    const worldDx = dx * (pan.view.w / pan.rect.width);
    const worldDy = dy * (pan.view.h / pan.rect.height);
    const x = clamp(pan.view.x - worldDx, 0, Math.max(0, base.w - pan.view.w));
    const y = clamp(pan.view.y - worldDy, 0, Math.max(0, base.h - pan.view.h));
    state.center = { x: x + pan.view.w / 2, y: y + pan.view.h / 2 };
    applyViewBox();
  });

  window.addEventListener("pointerup", endPan);
  window.addEventListener("pointercancel", endPan);

  applyScenario(ui.scenario.value, { rebuild: false });
  buildFromControls();
})();

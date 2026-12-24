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
    compromised: $("trust-compromised"),
    growth: $("trust-growth"),
    adoption: $("trust-adoption"),
    reciprocity: $("trust-reciprocity"),
    shortcut: $("trust-shortcut"),
    k: $("trust-k"),
    supportCutoff: $("trust-support-cutoff"),
    supportCutoffValue: $("trust-support-cutoff-value"),
    multi: $("trust-multi"),
    regenerate: $("trust-regenerate"),
    status: $("trust-status"),
    statRoots: $("stat-roots"),
    statHonestFlow: $("stat-honest-flow"),
    statInbound: $("stat-inbound"),
    statPoolMass: $("stat-pool-mass"),
    statPerSybil: $("stat-per-sybil"),
    graph: $("trust-graph"),
    inspector: $("trust-inspector"),
    zoomIn: $("zoom-in"),
    zoomOut: $("zoom-out"),
    zoomReset: $("zoom-reset"),
    zoomReadout: $("zoom-readout"),
    smallWorldStats: $("smallworld-stats"),
    bucketObservers: $("bucket-observers"),
    bucketCaptured: $("bucket-captured"),
    bucketBlocked: $("bucket-blocked"),
    bucketShare: $("bucket-share"),
    bucketWorst: $("bucket-worst"),
    bucketVerdict: $("bucket-verdict"),
    bucketChart: $("bucket-chart"),
    bucketSummary: $("bucket-summary"),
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

  const SCENARIOS = {
    bootstrap: {
      honest: 36,
      founders: 3,
      sybilRatio: 0,
      compromised: 0,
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
      compromised: 0,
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
      compromised: 1,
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
      compromised: 1,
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
    roots: new Set(),
    focus: null,
    hovered: null,
    flow: new Map(),
    supportCutoff: 0.015,
    reachedNodes: new Set(),
    previous: null,
    multiRoot: false,
    nodeEls: new Map(),
    edgeEls: new Map(),
    svg: null,
    zoom: 1,
    center: { x: VIEW_WIDTH / 2, y: VIEW_HEIGHT / 2 },
    baseView: { w: VIEW_WIDTH, h: VIEW_HEIGHT },
    currentView: { x: 0, y: 0, w: VIEW_WIDTH, h: VIEW_HEIGHT },
    pan: null,
    bucket: null,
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
    const compromised =
      sybilCount > 0
        ? clampInt(ui.compromised.value, 0, Math.min(10, honest - founders), 0)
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
      compromised,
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
    ui.compromised.value = String(settings.compromised);
    ui.growth.value = String(settings.growth);
    ui.adoption.value = String(settings.adoption);
    ui.reciprocity.value = String(settings.reciprocity);
    ui.shortcut.value = String(settings.shortcut);
    ui.k.value = String(settings.k);
    ui.sybilCount.textContent = `${formatCompactCount(settings.sybilCount)} identities`;
    ui.sybilCount.title = `${formatCount(settings.sybilCount)} Sybil identities in the pool`;
    ui.compromised.disabled = settings.sybilCount === 0;
    ui.compromised.max = String(Math.min(10, settings.honest - settings.founders));
  }

  function applyScenario(name, { rebuild = true } = {}) {
    const preset = SCENARIOS[name] ?? SCENARIOS.bootstrap;
    ui.scenario.value = name;
    ui.honest.value = String(preset.honest);
    ui.founders.value = String(preset.founders);
    ui.sybilRatio.value = String(preset.sybilRatio);
    ui.compromised.value = String(preset.compromised);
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
      adjacency[a].delete(b);
      adjacency[b].delete(a);
      const oldKey = a < b ? `${a}|${b}` : `${b}|${a}`;
      edgeKeys.delete(oldKey);
      let replacement = -1;
      for (let attempt = 0; attempt < 60; attempt += 1) {
        const candidate = Math.floor(rng() * honestCount);
        if (candidate !== a && candidate !== b && !adjacency[a].has(candidate)) {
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
        adjacency[a].add(replacement);
        adjacency[replacement].add(a);
        const key = a < replacement ? `${a}|${replacement}` : `${replacement}|${a}`;
        edgeKeys.add(key);
        rewired.push([Math.min(a, replacement), Math.max(a, replacement)]);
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
    // Sybil count and compromised voucher count are deliberately excluded:
    // the same seed and honest settings must keep the same honest graph and
    // voucher ranking while only the Sybil pool changes.
    const rng = makeRng(
      hashSeed(
        `highline-trust-v3:${settings.seed}:${settings.honest}:${settings.founders}:${settings.growth}:${settings.adoption}:${settings.reciprocity}:${settings.shortcut}`,
      ),
    );
    const honestCount = settings.honest;
    const founders = settings.founders;
    const sybilCount = settings.sybilCount;
    const growth = settings.growth / 100;
    const adoption = settings.adoption / 100;
    const reciprocity = settings.reciprocity / 100;
    const shortcut = settings.shortcut / 100;

    const smallWorld = buildSmallWorld(honestCount, shortcut, rng);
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
        compromised: false,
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
        rng,
      ).slice(0, 1 + Math.floor(rng() * founders));
      for (const founderId of chosen) {
        addTrustEdge(trust, `h${index}`, founderId);
      }
    }

    // Orient small-world social contacts into trust. Established members trust
    // newer contacts only through the growth rule. Reciprocity can only add
    // the newer-to-established direction, never make an established member
    // trust a newcomer automatically.
    for (const [older, newer] of smallWorld.edges) {
      const olderTrustsNewer = rng() < growth;
      let newerTrustsOlder = rng() < growth;
      if (olderTrustsNewer && !newerTrustsOlder && rng() < reciprocity) {
        newerTrustsOlder = true;
      }
      if (olderTrustsNewer) addTrustEdge(trust, `h${older}`, `h${newer}`);
      if (newerTrustsOlder) addTrustEdge(trust, `h${newer}`, `h${older}`);
    }

    // Adoption is a limited referral channel outside the local social ring.
    // Each willing newcomer receives at most one one-way endorsement from an
    // older member (founder or established), so founders still do not
    // auto-trust a newcomer merely because the newcomer trusts them.
    if (adoption > 0) {
      for (let newer = founders; newer < honestCount; newer += 1) {
        if (rng() >= adoption) continue;
        const socialContacts = smallWorld.adjacency[newer];
        const nonLocal = [];
        const olderMembers = [];
        for (let older = 0; older < newer; older += 1) {
          olderMembers.push(older);
          if (!socialContacts.has(older)) nonLocal.push(older);
        }
        const candidates = nonLocal.length > 0 ? nonLocal : olderMembers;
        if (candidates.length === 0) continue;
        const referrer = pick(candidates, rng);
        addTrustEdge(trust, `h${referrer}`, `h${newer}`);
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

    const newcomerNodes = honestNodes.filter((node) => node.role !== "founder");
    const coveredNewcomers = newcomerNodes.filter(
      (node) => (incomingHonest.get(node.id) ?? []).length > 0,
    ).length;
    const inboundCoverage = {
      covered: coveredNewcomers,
      total: newcomerNodes.length,
      rate: newcomerNodes.length > 0 ? coveredNewcomers / newcomerNodes.length : 0,
    };

    // Choose the most-trusted non-founders to turn into compromised vouchers.
    const compromisedCandidates = honestNodes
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
      .slice(0, settings.compromised)
      .map((entry) => entry.node);
    for (const node of compromisedCandidates) node.compromised = true;

    const nodes = [...honestNodes];
    let poolNode = null;
    if (sybilCount > 0) {
      poolNode = {
        id: "spool",
        label: sybilCount === 1 ? "S1" : `S×${formatCount(sybilCount)}`,
        shortLabel: "S×",
        role: "sybil",
        index: honestCount,
        pool: true,
        count: sybilCount,
        cluster: Math.ceil(honestCount / HONEST_GROUP_SIZE),
        compromised: false,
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

    const compromisedIds = compromisedCandidates.map((node) => node.id);
    const attackEdges =
      poolNode && compromisedIds.length > 0
        ? compromisedIds.map((from) => ({ from, to: poolNode.id }))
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
      compromisedIds,
      flow: null,
    };

    graph.flow = buildFlowGraph(graph);
    layoutGraph(graph, rng);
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
      if (node.compromised && graph.poolNode) {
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

  function recomputeFlow() {
    const graph = state.graph;
    state.flow = computeFlow(graph, state.roots);
    const reached = new Set();
    for (const node of graph.nodes) {
      if ((state.flow.get(node.id) ?? 0) > FLOW_EPSILON) reached.add(node.id);
    }
    state.reachedNodes = reached;
  }

  function maxFlowMass() {
    let max = 0;
    for (const mass of state.flow.values()) {
      if (mass > max) max = mass;
    }
    return max;
  }

  function flowLevel(mass, maxMass) {
    if (mass <= FLOW_EPSILON) return 0;
    if (maxMass <= 0) return 1;
    const ratio = clamp(mass / maxMass, 0, 1);
    // A logarithmic gradient keeps small but nonzero flow visible alongside
    // the root's much larger mass. This is descriptive, not a cutoff.
    const scaled = Math.log10(1 + ratio * 999) / 3;
    return 1 + Math.min(3, Math.floor(scaled * 4));
  }

  function nodeSeeds() {
    return [...state.roots].map((id) => state.graph.nodeById.get(id)).filter(Boolean);
  }

  function rootSummaryText() {
    const seeds = nodeSeeds();
    if (seeds.length === 0) return "no root";
    const labels = seeds.map((node) => node.label);
    if (labels.length <= 3) return labels.join(", ");
    return `${labels.slice(0, 3).join(", ")} +${labels.length - 3}`;
  }

  function roleLabel(node) {
    if (node.pool) return "Sybil pool";
    if (node.compromised) return "Compromised voucher";
    if (node.role === "founder") return "Founder";
    return "Honest member";
  }

  function clusterLabel(node) {
    if (node.pool) return `${formatCount(node.count)} identities · one aggregate pool`;
    if (node.role === "founder") return "founding trust anchor";
    return "newcomer / member";
  }

  function flowStats() {
    const graph = state.graph;
    let honestFlow = 0;
    for (const node of graph.honestNodes) {
      if ((state.flow.get(node.id) ?? 0) > FLOW_EPSILON) honestFlow += 1;
    }
    const poolMass = graph.poolNode ? state.flow.get(graph.poolNode.id) ?? 0 : 0;
    const perSybilMass =
      graph.poolNode && graph.sybilCount > 0 ? poolMass / graph.sybilCount : 0;
    return {
      honestFlow,
      poolMass,
      perSybilMass,
    };
  }

  function statusTextAndClass() {
    const graph = state.graph;
    if (state.roots.size === 0) {
      return {
        className: "status",
        text: "No root selected — trust flow is zero. Click any node or the Sybil pool to choose one.",
      };
    }
    const stats = flowStats();
    const rootPhrase = state.roots.size === 1 ? `Root ${rootSummaryText()}` : `Roots ${rootSummaryText()}`;
    const sybilText = graph.poolNode
      ? `Sybil pool holds ${formatPercentAdaptive(stats.poolMass)} total (${formatPercentAdaptive(stats.perSybilMass)} per Sybil)`
      : "No Sybil identities in this scenario";
    const poolRoot = graph.poolNode && state.roots.has(graph.poolNode.id);
    return {
      className: "status",
      text: `${rootPhrase} · ${formatCount(stats.honestFlow)} of ${formatCount(graph.honestCount)} honest nodes receive flow · ${sybilText}${poolRoot ? " · Sybil pool is a root" : ""}`,
    };
  }

  function renderStats() {
    const graph = state.graph;
    const stats = flowStats();
    const coverage = graph.inboundCoverage;
    ui.statRoots.textContent = String(state.roots.size);
    ui.statHonestFlow.textContent = `${formatCount(stats.honestFlow)} / ${formatCount(graph.honestCount)}`;
    ui.statInbound.textContent =
      coverage.total > 0
        ? `${formatCount(coverage.covered)} / ${formatCount(coverage.total)} (${formatPercent(coverage.rate, 0)})`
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
    const stats = state.graph.smallWorld.stats;
    ui.smallWorldStats.innerHTML = `
      <span class="sw-item" title="Average local clustering coefficient of the honest social substrate">clustering <strong>${stats.clustering.toFixed(2)}</strong></span>
      <span class="sw-item" title="Average shortest path length between reachable honest identities">mean path <strong>${stats.meanPath.toFixed(2)}</strong></span>
      <span class="sw-item" title="Largest shortest path length in the honest social substrate">diameter <strong>${stats.diameter}</strong></span>
      <span class="sw-item" title="Connected components of the honest social substrate">components <strong>${stats.components}</strong></span>
    `;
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
      group.setAttribute("class", `node is-${node.role} is-flow-0${node.compromised ? " is-compromised" : ""}${isPool ? " is-pool" : ""}`);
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
        compBadge.setAttribute("class", "comp-badge");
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
    const maxMass = maxFlowMass();

    for (const node of graph.nodes) {
      const entry = state.nodeEls.get(node.id);
      if (!entry) continue;
      const root = state.roots.has(node.id);
      const mass = state.flow.get(node.id) ?? 0;
      const hasFlow = mass > FLOW_EPSILON;
      const level = flowLevel(mass, maxMass);
      const perIdentity = node.pool ? mass / node.count : mass;
      for (let step = 0; step <= 4; step += 1) {
        entry.el.classList.toggle(`is-flow-${step}`, level === step);
      }
      entry.el.classList.toggle("is-root", root);
      entry.el.classList.toggle("is-compromised", Boolean(node.compromised));
      entry.el.setAttribute("aria-pressed", root ? "true" : "false");
      entry.el.setAttribute(
        "aria-label",
        node.pool
          ? `Sybil pool of ${formatCount(node.count)} identities, ${root ? "root, " : ""}${hasFlow ? "receives flow" : "no flow"}, total mass ${formatPercentAdaptive(mass)}, per identity ${formatPercentAdaptive(perIdentity)}`
          : `${node.label}, ${roleLabel(node)}, ${root ? "root, " : ""}${hasFlow ? "receives flow" : "no flow"}, trust mass ${formatPercentAdaptive(mass)}`,
      );
      entry.title.textContent = node.pool
        ? `${node.label} · ${formatCount(node.count)} identities · ${root ? "root · " : ""}${hasFlow ? "receives flow" : "no flow"} · total ${formatPercentAdaptive(mass)} · per identity ${formatPercentAdaptive(perIdentity)}`
        : `${node.label} · ${roleLabel(node)} · ${root ? "root · " : ""}${hasFlow ? "receives flow" : "no flow"} · ${formatPercentAdaptive(mass)}`;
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
    return {
      previous,
      gained,
      lost,
      previousRoots: [...previous.roots]
        .map((id) => state.graph.nodeById.get(id))
        .filter(Boolean),
    };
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
      trusts: outgoing.length + (node.compromised && state.graph.poolNode ? 1 : 0),
      trustedBy: incoming.length,
      mutual,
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
    const root = state.roots.has(focusId);
    const mass = state.flow.get(focusId) ?? 0;
    const hasFlow = mass > FLOW_EPSILON;
    let focusHtml = "";

    if (node) {
      const badge = root
        ? `<span class="badge root">Root</span>`
        : hasFlow
          ? `<span class="badge reached">Receives flow</span>`
          : `<span class="badge">No flow</span>`;
      const neighbors = neighborCounts(node);
      let explanation;
      if (node.pool) {
        const perIdentity = mass / node.count;
        if (root) {
          explanation =
            "The whole Sybil pool is pinned as a root, so every identity in it is fully eligible in the bucket test. That is a bucket verdict, not a property of the flow gradient.";
        } else if (hasFlow) {
          explanation = `The pool receives ${formatPercentAdaptive(mass)} of total flow, and each of its ${formatCount(node.count)} identities receives ${formatPercentAdaptive(perIdentity)}. Flow is a neutral diagnostic: adding Sybils splits the pool mass across more identities, while total pool mass can stay the same or rise. Bucket admission is tested separately with per-bucket support.`;
        } else {
          explanation = `No trust flow reaches this pool. Each of the ${formatCount(node.count)} identities has zero flow mass.`;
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
              <span>total pool mass</span>
            </div>
            <p>${explanation}</p>
            <div class="assessment-list compact">
              <div class="assessment-row"><span>Per-Sybil mass</span><strong>${formatPercentAdaptive(perIdentity)}</strong></div>
              <div class="assessment-row"><span>Attack endorsements in</span><strong>${neighbors.trustedBy} compromised voucher${neighbors.trustedBy === 1 ? "" : "s"}</strong></div>
              <div class="assessment-row"><span>Internal endorsements</span><strong>mutual within pool</strong></div>
            </div>
          </section>
        `;
      } else {
        const explanationParts = [];
        if (root) {
          explanationParts.push(
            state.roots.size === 1
              ? "This is the only root, so every restart begins here. A root seeds flow and is always a fully eligible bucket candidate."
              : `This is one of ${state.roots.size} equal roots, so each restart weight is ${formatPercent(1 / state.roots.size, 1)}. Roots seed flow and are always fully eligible bucket candidates.`,
          );
        } else if (hasFlow) {
          explanationParts.push(
            `This node receives ${formatPercentAdaptive(mass)} of the restart mass. Fill strength is a neutral flow gradient, not an admission decision; bucket eligibility is tested separately with per-bucket support.`,
          );
        } else {
          explanationParts.push(
            "No trust flow reaches this node under the current root set. It can still be checked in a target bucket using per-bucket support.",
          );
        }
        if (node.compromised) {
          explanationParts.push(
            "This voucher is compromised: it endorses the entire Sybil pool as well as its normal honest contacts.",
          );
        }
        focusHtml = `
          <section class="inspector-section">
            <span class="kicker">${state.hovered ? "Hovered node" : "Current focus"}</span>
            <div class="focus-head">
              <div class="focus-node ${hasFlow ? "" : "no-flow"}${node.compromised ? " compromised" : ""}">${node.label}</div>
              <div class="focus-title">
                <h2>${roleLabel(node)}</h2>
                <p>${clusterLabel(node)} · click to ${state.multiRoot ? "toggle as root" : "make root"}</p>
              </div>
              ${badge}
            </div>
            <div class="focus-mass">
              <strong>${formatPercentAdaptive(mass)}</strong>
              <span>of total trust flow · neutral diagnostic</span>
            </div>
            <p>${explanationParts.join(" ")}</p>
            <div class="assessment-list compact">
              <div class="assessment-row"><span>Trusts</span><strong>${neighbors.trusts}</strong></div>
              <div class="assessment-row"><span>Trusted by</span><strong>${neighbors.trustedBy}</strong></div>
              <div class="assessment-row"><span>Mutual links</span><strong>${neighbors.mutual}</strong></div>
            </div>
          </section>
        `;
      }
    }

    const roots = nodeSeeds();
    const rootChips =
      roots.length > 0
        ? roots.map((item) => `<span class="root-chip">${item.label}</span>`).join("")
        : `<span class="empty-note">No roots selected.</span>`;
    const stats = flowStats();
    const coverage = graph.inboundCoverage;
    const diff = diffForCurrent();
    let diffHtml;

    if (!diff) {
      diffHtml = `<p class="empty-note">Choose a different root to compare which nodes receive flow under each root set.</p>`;
    } else {
      const previousLabels = diff.previousRoots.map((item) => item.label);
      const previousText = previousLabels.length > 0 ? previousLabels.join(", ") : "no root";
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

    const coverageText =
      coverage.total > 0
        ? `${formatCount(coverage.covered)} / ${formatCount(coverage.total)} (${formatPercent(coverage.rate, 0)})`
        : "—";

    ui.inspector.innerHTML = `
      ${focusHtml}
      <section class="inspector-section">
        <span class="kicker">Root assessment</span>
        <div class="root-chips">${rootChips}</div>
        <div class="assessment-list">
          <div class="assessment-row"><span>Honest with flow</span><strong>${formatCount(stats.honestFlow)} / ${formatCount(graph.honestCount)}</strong></div>
          <div class="assessment-row"><span>Inbound coverage</span><strong>${coverageText}</strong></div>
          <div class="assessment-row"><span>Sybil pool mass</span><strong>${graph.poolNode ? formatPercentAdaptive(stats.poolMass) : "—"}</strong></div>
          <div class="assessment-row"><span>Per-Sybil mass</span><strong>${graph.poolNode ? formatPercentAdaptive(stats.perSybilMass) : "—"}</strong></div>
        </div>
        <p>${graph.compromisedIds.length} compromised voucher${graph.compromisedIds.length === 1 ? "" : "s"}${graph.poolNode ? ` endorse all ${formatCount(graph.sybilCount)} identities in the pool` : ""}. Shift-click any node to add it to the root set without leaving this assessment.</p>
      </section>
      <section class="inspector-section">
        <span class="kicker">Change from previous root set</span>
        ${diffHtml}
      </section>
    `;
  }

  function expectedSybilBuckets(total) {
    const counts = new Array(BUCKET_COUNT).fill(0);
    if (total <= 0) return counts;
    const parts = [];
    let floors = 0;
    const maxBucket = Math.min(BUCKET_COUNT - 1, 64);
    for (let bucket = 0; bucket <= maxBucket; bucket += 1) {
      const exact = total * 2 ** -(bucket + 1);
      const whole = Math.floor(exact);
      counts[bucket] = whole;
      floors += whole;
      if (exact - whole > 0) parts.push({ bucket, fraction: exact - whole });
    }
    let remaining = total - floors;
    parts.sort((a, b) => b.fraction - a.fraction || a.bucket - b.bucket);
    for (let index = 0; remaining > 0 && index < parts.length; index += 1) {
      counts[parts[index].bucket] += 1;
      remaining -= 1;
    }
    return counts;
  }

  function randomBucketFor(rng) {
    const value = Math.max(1e-16, Math.min(1, rng() || 1e-16));
    return clamp(Math.floor(-Math.log2(value)), 0, BUCKET_COUNT - 1);
  }

  function sampleObservers(honestNodes) {
    const limit = OBSERVER_SAMPLE_LIMIT;
    if (honestNodes.length <= limit) return honestNodes;
    const indices = new Set();
    for (let index = 0; index < limit; index += 1) {
      indices.add(Math.round((index * (honestNodes.length - 1)) / (limit - 1)));
    }
    return [...indices].map((index) => honestNodes[index]);
  }

  function computeBucketFill() {
    const graph = state.graph;
    const settings = graph.settings;
    const K = settings.k;
    const supportCutoff = state.supportCutoff;
    const observers = sampleObservers(graph.honestNodes);
    const sybilBuckets = expectedSybilBuckets(graph.sybilCount);
    const poolRoot = graph.poolNode ? state.roots.has(graph.poolNode.id) : false;
    const compromisedIds = graph.compromisedIds;
    const roots = state.roots;
    const flow = state.flow;

    const aggregate = Array.from({ length: CHART_BUCKET_LIMIT }, () => ({
      honest: 0,
      sybil: 0,
      empty: 0,
      captured: false,
    }));

    let captured = 0;
    let blocked = 0;
    let observedBuckets = 0;
    let filledSlots = 0;
    let sybilSlots = 0;
    let worstSlots = 0;

    for (const observer of observers) {
      const rng = makeRng(hashSeed(`bucket:${settings.seed}:${observer.id}`));
      const buckets = new Map();
      function bucketAt(index) {
        if (!buckets.has(index)) {
          buckets.set(index, { honest: [], sybilCount: sybilBuckets[index] ?? 0 });
        }
        return buckets.get(index);
      }

      for (let index = 0; index < BUCKET_COUNT; index += 1) {
        if (sybilBuckets[index] > 0) bucketAt(index);
      }
      for (const candidate of graph.honestNodes) {
        if (candidate.id === observer.id) continue;
        const bucket = randomBucketFor(rng);
        bucketAt(bucket).honest.push(candidate);
      }

      for (const [bucketIndex, bucket] of buckets) {
        const denominators = new Map();
        for (const candidate of bucket.honest) {
          for (const voucher of graph.incomingHonest.get(candidate.id) ?? []) {
            denominators.set(voucher, (denominators.get(voucher) ?? 0) + 1);
          }
        }
        if (bucket.sybilCount > 0) {
          for (const voucher of compromisedIds) {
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
          if (roots.has(candidate.id)) support = Math.max(support, 1);
          if (support >= supportCutoff - 1e-12) {
            eligibleHonest.push({ node: candidate, support });
          }
        }
        eligibleHonest.sort(
          (a, b) => b.support - a.support || a.node.index - b.node.index,
        );

        let sybilSupport = 0;
        if (bucket.sybilCount > 0) {
          if (poolRoot) {
            sybilSupport = 1;
          } else {
            for (const voucher of compromisedIds) {
              const denominator = denominators.get(voucher) ?? 0;
              if (denominator > 0) sybilSupport += (flow.get(voucher) ?? 0) / denominator;
            }
            // Internal Sybil endorsements contribute using the pool's
            // per-identity flow, without consulting any global flow cutoff.
            // Adding Sybils splits this support across more identities too.
            if (graph.poolNode && graph.sybilCount > 1) {
              const poolMass = flow.get(graph.poolNode.id) ?? 0;
              sybilSupport +=
                (poolMass * (graph.sybilCount - 1)) /
                (graph.sybilCount * bucket.sybilCount);
            }
          }
        }
        let sybilEligible =
          bucket.sybilCount > 0 && (poolRoot || sybilSupport >= supportCutoff - 1e-12);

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

        observedBuckets += 1;
        filledSlots += filled;
        sybilSlots += bucketSybilSlots;
        blocked += blockedHere;
        if (capturedHere) captured += 1;
        if (bucketSybilSlots > worstSlots) worstSlots = bucketSybilSlots;

        if (bucketIndex < CHART_BUCKET_LIMIT) {
          const row = aggregate[bucketIndex];
          row.honest += honestSlots;
          row.sybil += bucketSybilSlots;
          row.empty += empty;
          row.captured ||= capturedHere;
        }
      }
    }

    return {
      observers: observers.length,
      captured,
      blocked,
      observedBuckets,
      filledSlots,
      sybilSlots,
      worstSlots,
      poolRoot,
      K,
      supportCutoff,
      aggregate,
      sybilCount: graph.sybilCount,
      compromisedCount: compromisedIds.length,
      maxBucket: CHART_BUCKET_LIMIT,
    };
  }

  function renderBucketPanel() {
    const graph = state.graph;
    if (!graph) return;
    const bucket = computeBucketFill();
    state.bucket = bucket;
    const K = bucket.K;

    ui.bucketObservers.textContent = String(bucket.observers);
    ui.bucketCaptured.textContent = `${formatCount(bucket.captured)} / ${formatCount(bucket.observedBuckets)}`;
    ui.bucketBlocked.textContent = formatCount(bucket.blocked);
    const share = bucket.filledSlots > 0 ? bucket.sybilSlots / bucket.filledSlots : 0;
    ui.bucketShare.textContent = formatPercentAdaptive(share);
    ui.bucketWorst.textContent = `${bucket.worstSlots} / ${K}`;

    let verdict;
    let verdictClass;
    if (bucket.poolRoot) {
      verdict = "Sybil pool is a root, so every Sybil identity is fully eligible and bucket capture is immediate.";
      verdictClass = "danger";
    } else if (bucket.captured > 0) {
      verdict = `Bucket filling succeeds: Sybils capture ${formatCount(bucket.captured)} of ${formatCount(bucket.observedBuckets)} observer-buckets by taking all ${K} slots.`;
      verdictClass = "danger";
    } else if (bucket.blocked > 0) {
      verdict = `Partial pressure: no bucket is fully captured, but Sybils displace ${formatCount(bucket.blocked)} eligible honest candidate${bucket.blocked === 1 ? "" : "s"} from capacity.`;
      verdictClass = "warn";
    } else if (bucket.sybilSlots > 0) {
      verdict = `Contained: Sybils hold ${formatPercentAdaptive(share)} of filled slots, but capture no bucket and block no honest candidate.`;
      verdictClass = "ok";
    } else if (bucket.sybilCount === 0) {
      verdict = "No Sybil identities in this scenario.";
      verdictClass = "ok";
    } else if (bucket.compromisedCount === 0) {
      verdict = "Contained: no compromised voucher endorses the Sybil pool, so no Sybil is eligible.";
      verdictClass = "ok";
    } else {
      verdict = `Contained: Sybils are diluted below the ${formatPercent(bucket.supportCutoff, 2)} support cutoff in every sampled bucket.`;
      verdictClass = "ok";
    }
    ui.bucketVerdict.className = `bucket-verdict ${verdictClass}`;
    ui.bucketVerdict.textContent = verdict;

    const observerCount = Math.max(1, bucket.observers);
    const denominator = observerCount * K;
    let lastNonEmpty = -1;
    for (let index = 0; index < CHART_BUCKET_LIMIT; index += 1) {
      if (bucket.aggregate[index].honest + bucket.aggregate[index].sybil > 0) {
        lastNonEmpty = index;
      }
    }

    if (lastNonEmpty < 0) {
      ui.bucketChart.innerHTML = `<p class="bucket-empty">No eligible candidates appeared in any sampled bucket.</p>`;
    } else {
      const rows = [];
      for (let index = 0; index <= lastNonEmpty; index += 1) {
        const row = bucket.aggregate[index];
        const honestPercent = (row.honest / denominator) * 100;
        const sybilPercent = (row.sybil / denominator) * 100;
        const avgHonest = row.honest / observerCount;
        const avgSybil = row.sybil / observerCount;
        const avgEmpty = row.empty / observerCount;
        rows.push(`
          <div class="bucket-row${row.captured ? " is-captured" : ""}" title="Bucket ${index}: average ${avgHonest.toFixed(2)} honest, ${avgSybil.toFixed(2)} Sybil, ${avgEmpty.toFixed(2)} empty slots per observer">
            <span class="bucket-index">b${index}</span>
            <div class="bucket-bar">
              <i class="bucket-seg honest" style="width:${honestPercent.toFixed(2)}%"></i>
              <i class="bucket-seg sybil" style="width:${sybilPercent.toFixed(2)}%"></i>
            </div>
            <span class="bucket-row-note">H ${avgHonest.toFixed(2)} · S ${avgSybil.toFixed(2)}</span>
          </div>
        `);
      }
      ui.bucketChart.innerHTML = rows.join("");
    }

    ui.bucketSummary.textContent = `K = ${K} · support cutoff ${formatPercent(bucket.supportCutoff, 2)} · ${formatCount(bucket.sybilCount)} Sybils from ${bucket.compromisedCount} compromised voucher${bucket.compromisedCount === 1 ? "" : "s"} · ${formatCount(bucket.observedBuckets)} observer-buckets checked · ${formatCount(bucket.filledSlots)} filled slots, ${formatCount(bucket.sybilSlots)} held by Sybils.`;
  }

  function refreshPanels() {
    renderStats();
    renderStatus();
    renderSmallWorldStats();
    updateGraphState();
    renderInspector();
    renderBucketPanel();
  }

  function snapshotCurrent() {
    return {
      roots: new Set(state.roots),
      reached: new Set(state.reachedNodes),
    };
  }

  function activateNode(id, event) {
    const multi = state.multiRoot || Boolean(event && event.shiftKey);
    const next = new Set(state.roots);
    if (multi) {
      if (next.has(id)) next.delete(id);
      else next.add(id);
    } else {
      next.clear();
      next.add(id);
    }

    const unchanged =
      next.size === state.roots.size && [...next].every((item) => state.roots.has(item));
    state.focus = id;
    if (unchanged) {
      renderInspector();
      return;
    }

    state.previous = state.roots.size > 0 ? snapshotCurrent() : null;
    state.roots = next;
    recomputeFlow();
    refreshPanels();
  }

  function applySupportCutoffFromControl() {
    const percentage = Number(ui.supportCutoff.value);
    state.supportCutoff = percentage / 100;
    ui.supportCutoffValue.textContent = `${percentage.toFixed(2)}%`;
  }

  function defaultRootFor(settings, graph) {
    if (settings.scenario === "bootstrap") {
      return graph.honestNodes[graph.settings.founders] ?? graph.honestNodes[0];
    }
    return graph.honestNodes[0];
  }

  function buildFromControls() {
    const settings = readSettings();
    writeSettings(settings);
    state.graph = generateGraph(settings);
    state.previous = null;
    state.hovered = null;
    const rootNode = defaultRootFor(settings, state.graph);
    state.roots = new Set(rootNode ? [rootNode.id] : []);
    state.focus = rootNode ? rootNode.id : null;
    state.multiRoot = ui.multi.checked;
    applySupportCutoffFromControl();
    recomputeFlow();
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
    ui.compromised,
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

  ui.multi.addEventListener("change", () => {
    state.multiRoot = ui.multi.checked;
    renderInspector();
  });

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

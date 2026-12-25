(() => {
  "use strict";

  const DEGREE = 4;
  const HONEST_MIN = 10;
  const HONEST_MAX = 200;
  const MULT_MAX = 50;
  const MAX_SYBILS = 10000;
  const SYBIL_MESH_MAX_PAIRS = 30000;
  const EXTENDED_MIN_WEIGHT = 0.05;
  const EXTENDED_EPSILON = 1e-9;
  const BUCKET_COUNT = 256;
  const DEFAULT_BUCKET_SIZE = 20;
  const FULL_RING = 1n << 256n;
  const HALF_RING = 1n << 255n;
  const TAU = Math.PI * 2;

  const HONEST_COLOR = "rgba(45, 95, 139, 0.86)";
  const HONEST_FADE = "rgba(45, 95, 139, 0.18)";
  const SYBIL_COLOR = "rgba(180, 35, 35, 0.77)";
  const SYBIL_FADE = "rgba(180, 35, 35, 0.16)";
  const MUTUAL_COLOR = "#2d5f8b";
  const ONE_WAY_COLOR = "#2f7d4f";
  const SYBIL_EDGE_COLOR = "#b42323";
  const HUB_COLOR = "#9b6700";
  const INK = "#171713";

  const ui = {
    honest: document.getElementById("honest-count"),
    honestOut: document.getElementById("honest-count-out"),
    mult: document.getElementById("sybil-mult"),
    multOut: document.getElementById("sybil-mult-out"),
    creatorTrust: document.getElementById("creator-trust"),
    creatorTrustOut: document.getElementById("creator-trust-out"),
    trustMode: document.getElementById("trust-mode"),
    hopWeight: document.getElementById("hop-weight"),
    hopWeightOut: document.getElementById("hop-weight-out"),
    hopWeightControl: document.getElementById("hop-weight-control"),
    trustViewControls: document.getElementById("trust-view-controls"),
    mutual: document.getElementById("mutual"),
    mutualOut: document.getElementById("mutual-out"),
    hub: document.getElementById("hub"),
    hubOut: document.getElementById("hub-out"),
    seed: document.getElementById("trust-seed"),
    newSeed: document.getElementById("new-seed"),
    smooth: document.getElementById("smooth-layout"),
    canvas: document.getElementById("trust-canvas"),
    sybilPaneSub: document.getElementById("sybil-pane-sub"),
    honestPaneSub: document.getElementById("honest-pane-sub"),
    selectionBody: document.getElementById("selection-body"),
    clearSelection: document.getElementById("clear-selection"),
    routingBody: document.getElementById("routing-body"),
    routingContext: document.getElementById("routing-context"),
    bucketK: document.getElementById("bucket-k"),
    bucketKOut: document.getElementById("bucket-k-out"),
    summaryGrid: document.getElementById("summary-grid"),
    aggregateGrid: document.getElementById("aggregate-grid"),
    aggregateNote: document.getElementById("aggregate-note"),
  };

  const ctx = ui.canvas.getContext("2d");
  const edgeLayer = document.createElement("canvas");
  const edgeCtx = edgeLayer.getContext("2d");
  let edgeLayerKey = "";

  const honestLayoutCache = new Map();
  let idCache = { key: "", honestIds: [], sybilIds: [] };
  let bucketRowCache = { key: "", rows: [] };
  let aggregateCache = { key: "", value: null };

  const state = {
    settings: null,
    graph: null,
    honestPositions: [],
    sybilPositions: [],
    honestIds: [],
    sybilIds: [],
    creatorTrusters: [],
    creatorTrusterSet: new Set(),
    selected: null,
    graphVersion: 0,
  };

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

  // Each side has its own stream. The first n draws are stable, so growing a
  // population keeps existing nodes where they are and adds new nodes.
  function makeLayout(count, seed, side) {
    const rng = makeRng([side, "layout", seed]);
    const positions = new Array(count);
    for (let i = 0; i < count; i++) {
      positions[i] = { x: rng(), y: rng() };
    }
    return positions;
  }

  // ---------- honest graph ----------

  function pickHubs(honestCount, seed) {
    const minByDegree = Math.min(DEGREE, Math.floor((honestCount - 1) / 2));
    const count = Math.min(
      honestCount - 1,
      Math.max(Math.round(honestCount * 0.1), minByDegree),
    );
    const rng = makeRng(["hubs", seed, honestCount]);
    const ids = Array.from({ length: honestCount }, (_, i) => i);
    for (let i = 0; i < count; i++) {
      const j = i + Math.floor(rng() * (honestCount - i));
      const tmp = ids[i];
      ids[i] = ids[j];
      ids[j] = tmp;
    }
    return ids.slice(0, count).sort((a, b) => a - b);
  }

  function generateHonestGraph(settings) {
    const H = settings.honest;
    const degree = Math.min(DEGREE, H - 1);
    const totalDirected = H * degree;
    const mutualRatio = settings.mutualPct / 100;
    const hubMix = settings.hubPct / 100;

    const hubs = pickHubs(H, settings.seed);
    const hubFlag = new Uint8Array(H);
    for (const idx of hubs) hubFlag[idx] = 1;

    // Directed adjacency matrix; H <= 200 so this stays tiny.
    const adj = Array.from({ length: H }, () => new Uint8Array(H));
    const rng = makeRng([
      "honest-edges",
      settings.seed,
      H,
      settings.mutualPct,
      settings.hubPct,
    ]);

    const requestedPairs = Math.round((totalDirected * mutualRatio) / 2);
    const mutualPairs = Math.max(
      0,
      Math.min(Math.floor(totalDirected / 2), requestedPairs),
    );
    const singlesTotal = totalDirected - mutualPairs * 2;

    const hubIds = hubs.slice();
    const nonHubIds = [];
    for (let i = 0; i < H; i++) {
      if (!hubFlag[i]) nonHubIds.push(i);
    }
    const pickFrom = (list) => list[Math.floor(rng() * list.length)];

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

    // Hub-and-spoke one-way trust points from a spoke into a hub: spokes
    // trust hubs, not the other way around.
    function addSpokeToHubSingle() {
      if (hubIds.length === 0 || nonHubIds.length === 0) return false;
      for (let attempt = 0; attempt < 80; attempt++) {
        const u = pickFrom(nonHubIds);
        const allowed = [];
        for (let h = 0; h < hubIds.length; h++) {
          const v = hubIds[h];
          if (!adj[u][v] && !adj[v][u]) allowed.push(v);
        }
        if (allowed.length === 0) continue;
        const v = pickFrom(allowed);
        adj[u][v] = 1;
        return true;
      }
      return false;
    }

    // One pair contributes two directed edges: A -> B and B -> A.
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
            if (adj[a][b] === 0 && adj[b][a] === 0) {
              options.push([a, b]);
            }
          }
        }
        if (options.length === 0) break;
        const [a, b] = options[Math.floor(rng() * options.length)];
        if (rng() < 0.5) adj[a][b] = 1;
        else adj[b][a] = 1;
      }
      singlesAdded++;
    }

    // Every honest node must trust at least one other node to be in the DHT.
    // Reassign existing edges where possible so the directed-edge total and
    // the two-way / one-way split stay unchanged.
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

        // Move an existing one-way edge to u instead of its donor.
        for (let a = 0; a < H && !repaired; a++) {
          if (outDegree[a] < 2) continue;
          for (let b = 0; b < H && !repaired; b++) {
            if (!adj[a][b] || adj[b][a]) continue;
            let x = -1;
            if (b !== u && b !== a && !adj[b][u]) {
              x = b;
            } else {
              for (let v = 0; v < H; v++) {
                if (v !== u && v !== a && !adj[v][u] && v !== b) {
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

        // Reverse an incoming one-way edge from a donor with spare out-degree.
        for (let x = 0; x < H; x++) {
          if (adj[x][u] && !adj[u][x] && outDegree[x] >= 2) {
            adj[x][u] = 0;
            adj[u][x] = 1;
            repaired = true;
            break;
          }
        }
        if (repaired) continue;

        // Reattach a mutual pair to u, keeping it a two-way friendship.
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

        // Last resort: give u a new one-way edge to a node not already
        // trusting u.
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

    const outList = Array.from({ length: H }, () => []);
    const inCounts = new Uint16Array(H);
    let directed = 0;
    let mutualDirected = 0;
    for (let u = 0; u < H; u++) {
      for (let v = 0; v < H; v++) {
        if (!adj[u][v]) continue;
        outList[u].push(v);
        inCounts[v]++;
        directed++;
        if (adj[v][u]) mutualDirected++;
      }
    }

    return {
      H,
      degree,
      directed,
      adj,
      outList,
      inCounts,
      hubs,
      hubFlag,
      mutualDirected,
      mutualPairs: mutualDirected / 2,
      oneWayDirected: directed - mutualDirected,
      mutualFraction: directed > 0 ? mutualDirected / directed : 0,
    };
  }

  // ---------- creator trust and honest layout ----------

  function chooseCreatorTrusters(honestCount, count, seed) {
    if (count <= 0 || honestCount <= 0) return [];
    const rng = makeRng(["creator-trusters", seed, honestCount]);
    const ids = Array.from({ length: honestCount }, (_, i) => i);
    const take = Math.min(count, honestCount);
    for (let i = 0; i < take; i++) {
      const j = i + Math.floor(rng() * (honestCount - i));
      const tmp = ids[i];
      ids[i] = ids[j];
      ids[j] = tmp;
    }
    return ids.slice(0, take).sort((a, b) => a - b);
  }

  // Max-product trust propagation from the selected node. At 100% per hop
  // this is ordinary transitive reachability; below 100% weights decay per
  // hop and anything under EXTENDED_MIN_WEIGHT is left out.
  function computeExtendedTrust(selected) {
    const settings = state.settings;
    const graph = state.graph;
    const H = settings.honest;
    const S = settings.sybilCount;
    const w = settings.hopWeightPct / 100;
    const cutoff = EXTENDED_MIN_WEIGHT;
    const eps = EXTENDED_EPSILON;

    const honestWeights = new Float64Array(H);
    const sybilWeights = new Float64Array(S);
    const honestEdges = [];
    const crossEdges = [];
    let sybilStar = null;

    if (selected.side === "honest") {
      honestWeights[selected.index] = 1;

      let changed = true;
      let pass = 0;
      while (changed && pass <= H + 1) {
        changed = false;
        pass++;
        for (let u = 0; u < H; u++) {
          const wu = honestWeights[u];
          if (wu <= 0) continue;
          const next = wu * w;
          if (next < cutoff - eps) continue;
          const outs = graph.outList[u] || [];
          for (const v of outs) {
            if (next > honestWeights[v] + 1e-12) {
              honestWeights[v] = next;
              changed = true;
            }
          }
        }
      }

      let s001Weight = 0;
      if (S > 0) {
        for (const h of state.creatorTrusters) {
          const hw = honestWeights[h];
          if (hw <= 0) continue;
          const candidate = hw * w;
          if (candidate >= cutoff - eps && candidate > s001Weight) {
            s001Weight = candidate;
          }
        }
        if (s001Weight > 0) {
          sybilWeights[0] = s001Weight;
          for (const h of state.creatorTrusters) {
            const hw = honestWeights[h];
            if (hw <= 0) continue;
            const candidate = hw * w;
            if (
              candidate >= cutoff - eps &&
              candidate >= s001Weight - eps
            ) {
              crossEdges.push({ honest: h, weight: candidate });
            }
          }
          if (S > 1) {
            const next = s001Weight * w;
            if (next >= cutoff - eps) {
              for (let j = 1; j < S; j++) sybilWeights[j] = next;
              sybilStar = { from: 0, weight: next };
            }
          }
        }
      }

      for (let u = 0; u < H; u++) {
        const wu = honestWeights[u];
        if (wu <= 0) continue;
        const candidate = wu * w;
        if (candidate < cutoff - eps) continue;
        const outs = graph.outList[u] || [];
        for (const v of outs) {
          if (
            honestWeights[v] > 0 &&
            honestWeights[v] >= candidate - eps
          ) {
            honestEdges.push({
              u,
              v,
              weight: candidate,
              mutual: graph.adj[v][u] === 1,
            });
          }
        }
      }
    } else {
      sybilWeights[selected.index] = 1;
      if (S > 1) {
        const next = w;
        if (next >= cutoff - eps) {
          for (let j = 0; j < S; j++) {
            if (j !== selected.index) sybilWeights[j] = next;
          }
          sybilStar = { from: selected.index, weight: next };
        }
      }
    }

    let honestReached = 0;
    for (let i = 0; i < H; i++) {
      if (honestWeights[i] > 0) honestReached++;
    }
    let sybilReached = 0;
    for (let i = 0; i < S; i++) {
      if (sybilWeights[i] > 0) sybilReached++;
    }

    return {
      hopWeight: w,
      honestWeights,
      sybilWeights,
      honestEdges,
      crossEdges,
      sybilStar,
      honestReached,
      sybilReached,
    };
  }

  function weightAlpha(weight) {
    return clamp(0.15 + 0.8 * Math.pow(clamp(weight, 0, 1), 0.7), 0.15, 0.95);
  }

  function weightLineWidth(weight) {
    return 0.85 + 0.9 * Math.pow(clamp(weight, 0, 1), 0.6);
  }

  function nodeWeightAlpha(weight) {
    return 0.34 + 0.66 * Math.sqrt(clamp(weight, 0, 1));
  }

  // ---------- node IDs, routing buckets, and table statistics ----------

  function randomBigId(rng) {
    let value = 0n;
    for (let i = 0; i < 8; i++) {
      value = (value << 32n) | BigInt((rng() * 0x100000000) >>> 0);
    }
    return value;
  }

  function ensureIds(settings) {
    const key = `${settings.seed}|${settings.honest}|${settings.sybilCount}`;
    if (idCache.key === key) {
      state.honestIds = idCache.honestIds;
      state.sybilIds = idCache.sybilIds;
      return;
    }
    const honestRng = makeRng(["honest", "ids", settings.seed]);
    const honestIds = new Array(settings.honest);
    for (let i = 0; i < settings.honest; i++) {
      honestIds[i] = randomBigId(honestRng);
    }
    const sybilRng = makeRng(["sybil", "ids", settings.seed]);
    const sybilIds = new Array(settings.sybilCount);
    for (let i = 0; i < settings.sybilCount; i++) {
      sybilIds[i] = randomBigId(sybilRng);
    }
    idCache = { key, honestIds, sybilIds };
    bucketRowCache = { key: "", rows: [] };
    aggregateCache = { key: "", value: null };
    state.honestIds = honestIds;
    state.sybilIds = sybilIds;
  }

  // Leading zero count of the shorter numeric ring distance, matching the
  // 256 ring buckets used by the routing table (0..255).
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

  function honestBucketRows(settings) {
    ensureIds(settings);
    const key = `${settings.seed}|${settings.honest}|${settings.sybilCount}`;
    if (bucketRowCache.key === key) return bucketRowCache.rows;
    const H = settings.honest;
    const S = settings.sybilCount;
    const rows = new Array(H);
    for (let observer = 0; observer < H; observer++) {
      const row = new Uint8Array(H - 1 + S);
      const local = state.honestIds[observer];
      let p = 0;
      for (let j = 0; j < H; j++) {
        if (j === observer) continue;
        row[p++] = ringBucket(local, state.honestIds[j]);
      }
      for (let j = 0; j < S; j++) {
        row[p++] = ringBucket(local, state.sybilIds[j]);
      }
      rows[observer] = row;
    }
    bucketRowCache = { key, rows };
    return rows;
  }

  function trustWeightsFor(side, index) {
    if (state.settings.trustMode === "extended") {
      return computeExtendedTrust({ side, index });
    }
    const H = state.settings.honest;
    const S = state.settings.sybilCount;
    const honestWeights = new Float64Array(H);
    const sybilWeights = new Float64Array(S);
    if (side === "honest") {
      honestWeights[index] = 1;
      for (const target of state.graph.outList[index] || []) {
        honestWeights[target] = 1;
      }
      if (S > 0 && state.creatorTrusterSet.has(index)) {
        sybilWeights[0] = 1;
      }
    } else {
      for (let j = 0; j < S; j++) sybilWeights[j] = 1;
    }
    return { honestWeights, sybilWeights };
  }

  function buildRoutingTable(observerSide, observerIndex, weights, withCells = true) {
    const settings = state.settings;
    const H = settings.honest;
    const S = settings.sybilCount;
    const K = settings.bucketSize;
    const buckets = Array.from({ length: BUCKET_COUNT }, () => []);

    // Only nodes with positive trust weight are inserted. Zero-weight nodes
    // are ignored rather than filling leftover slots by population size.
    if (observerSide === "honest") {
      const rows = honestBucketRows(settings);
      const row = rows[observerIndex];
      let p = 0;
      for (let j = 0; j < H; j++) {
        if (j === observerIndex) continue;
        const bucket = row[p++];
        if (weights.honestWeights[j] > 0) buckets[bucket].push(j);
      }
      for (let j = 0; j < S; j++) {
        const bucket = row[p++];
        if (weights.sybilWeights[j] > 0) buckets[bucket].push(H + j);
      }
    } else {
      const local = state.sybilIds[observerIndex];
      for (let j = 0; j < H; j++) {
        if (weights.honestWeights[j] > 0) {
          buckets[ringBucket(local, state.honestIds[j])].push(j);
        }
      }
      for (let j = 0; j < S; j++) {
        if (j === observerIndex) continue;
        if (weights.sybilWeights[j] > 0) {
          buckets[ringBucket(local, state.sybilIds[j])].push(H + j);
        }
      }
    }

    const weightOf = (global) =>
      global < H
        ? weights.honestWeights[global]
        : weights.sybilWeights[global - H];
    const idOf = (global) =>
      global < H ? state.honestIds[global] : state.sybilIds[global - H];

    const cells = withCells ? new Array(BUCKET_COUNT) : null;
    let filled = 0;
    let honestSlots = 0;
    let sybilSlots = 0;
    let emptyBuckets = 0;
    let sybilOnlyBuckets = 0;
    let capturedBuckets = 0;
    let honestBuckets = 0;
    let noHonestBuckets = 0;

    for (let bucket = 0; bucket < BUCKET_COUNT; bucket++) {
      const list = buckets[bucket];
      if (list.length === 0) {
        emptyBuckets++;
        noHonestBuckets++;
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
        noHonestBuckets++;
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
      noHonestBuckets,
    };
  }

  function getAggregateStats() {
    ensureIds(state.settings);
    const key = `${state.graphVersion}|${state.settings.trustMode}|${state.settings.hopWeightPct}|${state.settings.bucketSize}`;
    if (aggregateCache.key === key) return aggregateCache.value;
    const H = state.settings.honest;
    const shares = [];
    let totalShare = 0;
    let totalSybilOnly = 0;
    let affectedNodes = 0;
    let worstShare = { share: -1, index: 0, sybilOnly: 0, populated: 0 };
    let worstSybilOnly = { sybilOnly: -1, index: 0, populated: 0, share: 0 };

    for (let observer = 0; observer < H; observer++) {
      const weights = trustWeightsFor("honest", observer);
      const table = buildRoutingTable("honest", observer, weights, false);
      const populated = BUCKET_COUNT - table.emptyBuckets;
      shares.push(table.sybilShare);
      totalShare += table.sybilShare;
      totalSybilOnly += table.sybilOnlyBuckets;
      if (table.sybilSlots > 0) affectedNodes++;

      if (
        table.sybilShare > worstShare.share + 1e-9 ||
        (Math.abs(table.sybilShare - worstShare.share) <= 1e-9 &&
          table.sybilOnlyBuckets > worstShare.sybilOnly)
      ) {
        worstShare = {
          share: table.sybilShare,
          index: observer,
          sybilOnly: table.sybilOnlyBuckets,
          populated,
        };
      }
      if (
        table.sybilOnlyBuckets > worstSybilOnly.sybilOnly ||
        (table.sybilOnlyBuckets === worstSybilOnly.sybilOnly &&
          table.sybilShare > worstSybilOnly.share + 1e-9)
      ) {
        worstSybilOnly = {
          sybilOnly: table.sybilOnlyBuckets,
          index: observer,
          populated,
          share: table.sybilShare,
        };
      }
    }

    shares.sort((a, b) => a - b);
    const mid = Math.floor(H / 2);
    const medianShare =
      H % 2 === 1 ? shares[mid] : (shares[mid - 1] + shares[mid]) / 2;

    const value = {
      totalHonest: H,
      avgSybilShare: H > 0 ? totalShare / H : 0,
      medianSybilShare: medianShare,
      avgSybilOnlyBuckets: H > 0 ? totalSybilOnly / H : 0,
      worstShare,
      worstSybilOnly,
      affectedNodes,
    };
    aggregateCache = { key, value };
    return value;
  }

  function renderRoutingPanel() {
    const selected = state.selected;
    const settings = state.settings;
    const K = settings.bucketSize;
    if (!selected) {
      ui.routingContext.textContent = "";
      ui.routingBody.innerHTML =
        `<p class="routing-empty">Select any node to build its internal routing table under the current Mode. Each of the ${BUCKET_COUNT} ring buckets holds up to K=${K} nodes. Only nodes with positive trust weight are inserted; the local node is assumed to eventually hear from every such node, and each bucket is ranked by trust weight with ties broken by node ID.</p>`;
      return;
    }

    const weights = trustWeightsFor(selected.side, selected.index);
    const table = buildRoutingTable(selected.side, selected.index, weights, true);
    const label =
      selected.side === "honest"
        ? `H${padHonest(selected.index)}`
        : `S${padSybil(selected.index)}`;
    const modeLabel =
      settings.trustMode === "extended"
        ? `${settings.hopWeightPct}% per hop`
        : "direct";
    ui.routingContext.textContent = `local ${label} · ${modeLabel} · K=${K}`;

    const populated = BUCKET_COUNT - table.emptyBuckets;
    const sybilPct =
      table.filled > 0 ? Math.round(table.sybilShare * 100) : 0;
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

    const weightNote =
      settings.trustMode === "extended"
        ? `Simple extended trust uses ${settings.hopWeightPct}% per hop with a 5% floor; unreached nodes are ignored.`
        : "Direct weights are 100% for directly trusted nodes and 0% otherwise; zero-weight nodes are ignored.";

    const honestSummary =
      populated === 0
        ? "No positive-weight nodes to place in buckets"
        : table.honestBuckets === populated
          ? `All ${populated} populated buckets include honest nodes`
          : `${table.honestBuckets} of ${populated} populated buckets include honest nodes`;

    ui.routingBody.innerHTML = `
      <div class="routing-main">
        <span>Sybil-only buckets (no honest)</span>
        <strong>${table.sybilOnlyBuckets} / ${populated}</strong>
        <span class="routing-main-label">${honestSummary}</span>
        <small>${formatCount(table.capturedBuckets)} captured (all ${K} Sybil) · ${formatCount(table.emptyBuckets)} empty buckets not counted</small>
      </div>
      <div class="routing-stats">
        <div class="routing-stat"><span>Sybil slots</span><strong>${formatCount(table.sybilSlots)} / ${formatCount(table.filled)} (${sybilPct}%)</strong></div>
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
      <p class="routing-note">Only positive-weight nodes are inserted. Assumes ${label} eventually hears from every such node and fills each bucket by highest trust weight, ties by node ID. ${weightNote}</p>`;
  }

  function renderAggregateStats() {
    const agg = getAggregateStats();
    const settings = state.settings;
    const pct = (value) => `${Math.round(value * 100)}%`;
    const cards = [
      {
        label: "Average Sybil control",
        value: pct(agg.avgSybilShare),
        note: `mean across ${agg.totalHonest} honest nodes`,
      },
      {
        label: "Median / majority",
        value: pct(agg.medianSybilShare),
        note: "typical honest node",
      },
      {
        label: "Worst honest node",
        value: pct(agg.worstShare.share),
        noteHtml: `<span class="metric-node">H${padHonest(agg.worstShare.index)}</span> · ${formatCount(agg.worstShare.sybilOnly)} Sybil-only`,
        selectIndex: agg.worstShare.index,
      },
      {
        label: "Avg Sybil-only buckets",
        value: agg.avgSybilOnlyBuckets.toFixed(1),
        note: "populated buckets with no honest",
      },
      {
        label: "Worst Sybil-only buckets",
        value: `${agg.worstSybilOnly.sybilOnly}`,
        noteHtml: `<span class="metric-node">H${padHonest(agg.worstSybilOnly.index)}</span> · ${agg.worstSybilOnly.populated} populated`,
        selectIndex: agg.worstSybilOnly.index,
      },
      {
        label: "Honest nodes with Sybil slots",
        value: `${agg.affectedNodes} / ${agg.totalHonest}`,
        note: "any Sybil in local table",
      },
    ];
    ui.aggregateGrid.innerHTML = cards
      .map((card) => {
        const inner = `
            <span>${card.label}</span>
            <strong>${card.value}</strong>
            <small>${card.noteHtml ?? card.note}</small>`;
        if (Number.isInteger(card.selectIndex)) {
          return `<button type="button" class="metric metric-button" data-node-index="${card.selectIndex}" title="Select H${padHonest(card.selectIndex)} and highlight it on the graph">${inner}</button>`;
        }
        return `<div class="metric">${inner}</div>`;
      })
      .join("");
    ui.aggregateNote.textContent = `Each honest node is treated as the local table under the current Mode. Only positive-weight nodes are inserted. Sybil control is the Sybil share of filled slots across 256 ring buckets with K=${settings.bucketSize}; the worst node has the highest share.`;
  }

  // Deterministic Fruchterman-Reingold-style layout inside the normalised
  // pane (0..1). Trust edges act as springs, every pair of nodes repels, and
  // positions stay inside the right-hand pane.
  function computeForceLayout(settings, graph) {
    const H = graph.H;
    const positions = makeLayout(H, settings.seed, "honest").map((p) => ({
      x: p.x,
      y: p.y,
    }));
    if (H <= 2) return positions;

    const links = [];
    for (let u = 0; u < H; u++) {
      for (let v = u + 1; v < H; v++) {
        if (graph.adj[u][v] || graph.adj[v][u]) links.push([u, v]);
      }
    }

    const k = 0.78 / Math.sqrt(H);
    const iterations = H > 120 ? 85 : 110;
    const pad = 0.055;
    const dxs = new Float64Array(H);
    const dys = new Float64Array(H);
    let temperature = 0.14;
    const cooling = Math.pow(0.002 / temperature, 1 / (iterations - 1));

    for (let iter = 0; iter < iterations; iter++) {
      dxs.fill(0);
      dys.fill(0);

      // Pairwise repulsion.
      for (let i = 0; i < H; i++) {
        const xi = positions[i].x;
        const yi = positions[i].y;
        for (let j = i + 1; j < H; j++) {
          let dx = xi - positions[j].x;
          let dy = yi - positions[j].y;
          let distSq = dx * dx + dy * dy;
          if (distSq < 1e-8) {
            dx = (((i + 1) % 7) - 3) * 0.001 + 0.0013;
            dy = (((j + 1) % 5) - 2) * 0.001 + 0.0007;
            distSq = dx * dx + dy * dy;
          }
          const dist = Math.sqrt(distSq);
          const force = (k * k) / dist;
          const fx = (dx / dist) * force;
          const fy = (dy / dist) * force;
          dxs[i] += fx;
          dys[i] += fy;
          dxs[j] -= fx;
          dys[j] -= fy;
        }
      }

      // Spring attraction along trust links.
      for (let i = 0; i < links.length; i++) {
        const u = links[i][0];
        const v = links[i][1];
        const dx = positions[u].x - positions[v].x;
        const dy = positions[u].y - positions[v].y;
        const dist = Math.max(Math.hypot(dx, dy), 1e-4);
        const force = (dist * dist) / k;
        const fx = (dx / dist) * force;
        const fy = (dy / dist) * force;
        dxs[u] -= fx;
        dys[u] -= fy;
        dxs[v] += fx;
        dys[v] += fy;
      }

      // Weak centering so disconnected clusters do not drift to a corner.
      for (let i = 0; i < H; i++) {
        dxs[i] += (0.5 - positions[i].x) * 0.03;
        dys[i] += (0.5 - positions[i].y) * 0.03;
      }

      for (let i = 0; i < H; i++) {
        const dx = dxs[i];
        const dy = dys[i];
        const dist = Math.hypot(dx, dy);
        if (dist > 1e-9) {
          const step = Math.min(dist, temperature);
          positions[i].x = clamp(
            positions[i].x + (dx / dist) * step,
            pad,
            1 - pad,
          );
          positions[i].y = clamp(
            positions[i].y + (dy / dist) * step,
            pad,
            1 - pad,
          );
        }
      }
      temperature *= cooling;
    }
    return positions;
  }

  function honestPositionsFor(settings, graph) {
    const key = settings.smooth
      ? `force|${settings.seed}|${settings.honest}|${settings.mutualPct}|${settings.hubPct}`
      : `soup|${settings.seed}|${settings.honest}`;
    const cached = honestLayoutCache.get(key);
    if (cached) return cached;
    const positions = settings.smooth
      ? computeForceLayout(settings, graph)
      : makeLayout(settings.honest, settings.seed, "honest");
    if (honestLayoutCache.size >= 24) {
      const oldest = honestLayoutCache.keys().next().value;
      honestLayoutCache.delete(oldest);
    }
    honestLayoutCache.set(key, positions);
    return positions;
  }

  // ---------- helpers ----------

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
    return Number.isInteger(value) ? String(value) : String(Number(value.toFixed(2)));
  }

  function formatWeightPercent(weight) {
    const pct = Math.round(weight * 1000) / 10;
    return Number.isInteger(pct) ? `${pct}%` : `${pct.toFixed(1)}%`;
  }

  function padHonest(index) {
    return String(index + 1).padStart(2, "0");
  }

  function padSybil(index) {
    return String(index + 1).padStart(3, "0");
  }

  function readSettings() {
    const seed = clampInt(ui.seed.value, 0, 99999, 7);
    const honest = clampInt(ui.honest.value, HONEST_MIN, HONEST_MAX, 60);
    const parsedMult = Number.parseFloat(ui.mult.value);
    const mult = Number.isFinite(parsedMult) ? clamp(parsedMult, 0, MULT_MAX) : 3;
    const creatorRequested = clampInt(ui.creatorTrust.value, 0, honest, 2);
    const mutualPct = clampInt(ui.mutual.value, 0, 100, 50);
    const hubPct = clampInt(ui.hub.value, 0, 100, 25);
    const sybilCount = Math.min(MAX_SYBILS, Math.round(honest * mult));
    const creatorTrusters = sybilCount > 0 ? creatorRequested : 0;
    const smooth = ui.smooth.checked;
    const trustMode = ui.trustMode.value === "extended" ? "extended" : "direct";
    const hopWeightPct = clampInt(ui.hopWeight.value, 5, 100, 50);
    const bucketSize = clampInt(ui.bucketK.value, 1, 64, DEFAULT_BUCKET_SIZE);
    return {
      seed,
      honest,
      mult,
      mutualPct,
      hubPct,
      sybilCount,
      creatorRequested,
      creatorTrusters,
      smooth,
      trustMode,
      hopWeightPct,
      bucketSize,
    };
  }

  // ---------- geometry and rendering ----------

  function geometryFor(width, height) {
    const settings = state.settings;
    const w = Math.max(1, width);
    const h = Math.max(1, height);
    const mid = w / 2;
    const pad = Math.max(8, Math.min(16, Math.min(w, h) * 0.025));
    const paneW = Math.max(1, mid - pad * 2);
    const paneH = Math.max(1, h - pad * 2);
    const area = paneW * paneH;
    const H = settings ? settings.honest : 0;
    const S = settings ? settings.sybilCount : 0;
    const honestRadius = H > 0 ? clamp(0.09 * Math.sqrt(area / H), 0.85, 8) : 0;
    const sybilRadius = S > 0 ? clamp(0.09 * Math.sqrt(area / S), 0.6, 6) : 0;
    return { w, h, mid, pad, paneW, paneH, honestRadius, sybilRadius };
  }

  function projectPoint(side, pos, geo) {
    if (side === "honest") {
      return {
        x: geo.mid + geo.pad + pos.x * geo.paneW,
        y: geo.pad + pos.y * geo.paneH,
      };
    }
    return {
      x: geo.pad + pos.x * geo.paneW,
      y: geo.pad + pos.y * geo.paneH,
    };
  }

  function addCircle(pathCtx, x, y, radius) {
    pathCtx.moveTo(x + radius, y);
    pathCtx.arc(x, y, radius, 0, TAU);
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

  function drawDirectedEdge(
    from,
    to,
    rFrom,
    rTo,
    mutual,
    color,
    alpha = 1,
    lineWidth = 1.55,
  ) {
    const dx = to.x - from.x;
    const dy = to.y - from.y;
    const dist = Math.hypot(dx, dy);
    if (dist < 0.01) return;
    const ux = dx / dist;
    const uy = dy / dist;
    const startGap = Math.min(rFrom + 1.5, dist * 0.3);
    const endGap = Math.min(rTo + 1.5, dist * 0.3);
    const sx = from.x + ux * startGap;
    const sy = from.y + uy * startGap;
    const ex = to.x - ux * endGap;
    const ey = to.y - uy * endGap;

    ctx.save();
    ctx.globalAlpha = alpha;
    ctx.strokeStyle = color;
    ctx.lineWidth = lineWidth;
    ctx.lineCap = "round";
    ctx.beginPath();
    ctx.moveTo(sx, sy);
    ctx.lineTo(ex, ey);
    ctx.stroke();
    const head = clamp(dist * 0.13, 3.6, 7);
    drawArrowHead(ex, ey, ux, uy, head, color);
    if (mutual) drawArrowHead(sx, sy, -ux, -uy, head, color);
    ctx.restore();
  }

  // All trust links are drawn once into an offscreen layer and shown faintly
  // behind the nodes. Selecting a node dims this whole layer further, while
  // the selected node's outgoing edges are redrawn brightly on top.
  function renderBackgroundEdges(pixelWidth, pixelHeight, width, height, dpr, geo) {
    edgeLayer.width = pixelWidth;
    edgeLayer.height = pixelHeight;
    edgeCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
    edgeCtx.clearRect(0, 0, width, height);

    const graph = state.graph;
    const H = state.settings.honest;

    edgeCtx.lineCap = "round";

    // One-way honest edges, with small arrowheads so trust direction stays
    // visible even before any node is selected.
    edgeCtx.beginPath();
    for (let u = 0; u < H; u++) {
      const from = projectPoint("honest", state.honestPositions[u], geo);
      for (let v = 0; v < H; v++) {
        if (!graph.adj[u][v] || graph.adj[v][u]) continue;
        const to = projectPoint("honest", state.honestPositions[v], geo);
        edgeCtx.moveTo(from.x, from.y);
        edgeCtx.lineTo(to.x, to.y);
      }
    }
    edgeCtx.strokeStyle = "rgba(47, 125, 79, 0.13)";
    edgeCtx.lineWidth = 0.85;
    edgeCtx.stroke();

    edgeCtx.beginPath();
    for (let u = 0; u < H; u++) {
      const from = projectPoint("honest", state.honestPositions[u], geo);
      for (let v = 0; v < H; v++) {
        if (!graph.adj[u][v] || graph.adj[v][u]) continue;
        const to = projectPoint("honest", state.honestPositions[v], geo);
        const dx = to.x - from.x;
        const dy = to.y - from.y;
        const dist = Math.hypot(dx, dy);
        if (dist < 0.01) continue;
        const ux = dx / dist;
        const uy = dy / dist;
        const size = clamp(dist * 0.1, 3.2, 5.2);
        const tipDist = Math.min(dist * 0.5, geo.honestRadius + 1.5);
        const tipX = to.x - ux * tipDist;
        const tipY = to.y - uy * tipDist;
        const baseX = tipX - ux * size;
        const baseY = tipY - uy * size;
        const perpX = -uy * size * 0.5;
        const perpY = ux * size * 0.5;
        edgeCtx.moveTo(tipX, tipY);
        edgeCtx.lineTo(baseX + perpX, baseY + perpY);
        edgeCtx.lineTo(baseX - perpX, baseY - perpY);
        edgeCtx.closePath();
      }
    }
    edgeCtx.fillStyle = "rgba(47, 125, 79, 0.24)";
    edgeCtx.fill();

    // Mutual honest friendship pairs, drawn once per pair.
    edgeCtx.beginPath();
    for (let u = 0; u < H; u++) {
      const from = projectPoint("honest", state.honestPositions[u], geo);
      for (let v = u + 1; v < H; v++) {
        if (!graph.adj[u][v] || !graph.adj[v][u]) continue;
        const to = projectPoint("honest", state.honestPositions[v], geo);
        edgeCtx.moveTo(from.x, from.y);
        edgeCtx.lineTo(to.x, to.y);
      }
    }
    edgeCtx.strokeStyle = "rgba(45, 95, 139, 0.16)";
    edgeCtx.lineWidth = 0.95;
    edgeCtx.stroke();

    // Complete Sybil mutual trust. Above the pair threshold, draw a
    // deterministic uniform sample so large populations stay readable.
    const S = state.settings.sybilCount;
    if (S > 1) {
      const totalPairs = (S * (S - 1)) / 2;
      edgeCtx.beginPath();
      if (totalPairs <= SYBIL_MESH_MAX_PAIRS) {
        for (let a = 0; a < S; a++) {
          const from = projectPoint("sybil", state.sybilPositions[a], geo);
          for (let b = a + 1; b < S; b++) {
            const to = projectPoint("sybil", state.sybilPositions[b], geo);
            edgeCtx.moveTo(from.x, from.y);
            edgeCtx.lineTo(to.x, to.y);
          }
        }
      } else {
        const rng = makeRng(["sybil-mesh", state.settings.seed, S]);
        for (let i = 0; i < SYBIL_MESH_MAX_PAIRS; i++) {
          const a = Math.floor(rng() * S);
          let b = Math.floor(rng() * (S - 1));
          if (b >= a) b++;
          const from = projectPoint("sybil", state.sybilPositions[a], geo);
          const to = projectPoint("sybil", state.sybilPositions[b], geo);
          edgeCtx.moveTo(from.x, from.y);
          edgeCtx.lineTo(to.x, to.y);
        }
      }
      edgeCtx.strokeStyle =
        totalPairs <= SYBIL_MESH_MAX_PAIRS
          ? "rgba(180, 35, 35, 0.014)"
          : "rgba(180, 35, 35, 0.03)";
      edgeCtx.lineWidth = 0.55;
      edgeCtx.stroke();
    }

    // Honest trust into the Sybil creator (one-way, green).
    if (S > 0 && state.creatorTrusters.length > 0) {
      const creator = projectPoint("sybil", state.sybilPositions[0], geo);
      edgeCtx.beginPath();
      for (const honestIndex of state.creatorTrusters) {
        const from = projectPoint(
          "honest",
          state.honestPositions[honestIndex],
          geo,
        );
        edgeCtx.moveTo(from.x, from.y);
        edgeCtx.lineTo(creator.x, creator.y);
      }
      edgeCtx.strokeStyle = "rgba(47, 125, 79, 0.2)";
      edgeCtx.lineWidth = 0.9;
      edgeCtx.stroke();

      edgeCtx.beginPath();
      for (const honestIndex of state.creatorTrusters) {
        const from = projectPoint(
          "honest",
          state.honestPositions[honestIndex],
          geo,
        );
        const dx = creator.x - from.x;
        const dy = creator.y - from.y;
        const dist = Math.hypot(dx, dy);
        if (dist < 0.01) continue;
        const ux = dx / dist;
        const uy = dy / dist;
        const size = clamp(dist * 0.08, 3.6, 5.5);
        const tipDist = Math.min(
          dist * 0.5,
          Math.max(geo.sybilRadius + 3.2, 4.8),
        );
        const tipX = creator.x - ux * tipDist;
        const tipY = creator.y - uy * tipDist;
        const baseX = tipX - ux * size;
        const baseY = tipY - uy * size;
        const perpX = -uy * size * 0.5;
        const perpY = ux * size * 0.5;
        edgeCtx.moveTo(tipX, tipY);
        edgeCtx.lineTo(baseX + perpX, baseY + perpY);
        edgeCtx.lineTo(baseX - perpX, baseY - perpY);
        edgeCtx.closePath();
      }
      edgeCtx.fillStyle = "rgba(47, 125, 79, 0.38)";
      edgeCtx.fill();
    }
  }

  function drawSybilStar(fromIndex, geo, weight = 1, weighted = false) {
    const S = state.settings.sybilCount;
    if (S <= 1) return;
    const sourcePos = state.sybilPositions[fromIndex];
    if (!sourcePos) return;
    const from = projectPoint("sybil", sourcePos, geo);

    if (S <= 160) {
      const alpha = weighted ? weightAlpha(weight) : 1;
      const lineWidth = weighted ? weightLineWidth(weight) : 1.55;
      for (let j = 0; j < S; j++) {
        if (j === fromIndex) continue;
        const to = projectPoint("sybil", state.sybilPositions[j], geo);
        drawDirectedEdge(
          from,
          to,
          geo.sybilRadius,
          geo.sybilRadius,
          true,
          SYBIL_EDGE_COLOR,
          alpha,
          lineWidth,
        );
      }
      return;
    }

    // For large Sybil populations, draw a single starburst instead of
    // thousands of individual arrowheads.
    const baseAlpha = S <= 1000 ? 0.18 : 0.07;
    const alpha = weighted
      ? baseAlpha * clamp(0.35 + 0.75 * weight, 0.2, 1)
      : baseAlpha;
    const lineWidth = (S <= 1000 ? 0.9 : 0.6) * (weighted ? 0.9 + 0.25 * weight : 1);
    ctx.save();
    ctx.strokeStyle = `rgba(180, 35, 35, ${alpha})`;
    ctx.lineWidth = lineWidth;
    ctx.beginPath();
    for (let j = 0; j < S; j++) {
      if (j === fromIndex) continue;
      const to = projectPoint("sybil", state.sybilPositions[j], geo);
      ctx.moveTo(from.x, from.y);
      ctx.lineTo(to.x, to.y);
    }
    ctx.stroke();
    ctx.restore();
  }

  function drawSelectedEdges(selected, geo) {
    if (selected.side === "honest") {
      const graph = state.graph;
      const sourcePos = state.honestPositions[selected.index];
      if (!sourcePos) return;
      const from = projectPoint("honest", sourcePos, geo);
      for (const target of graph.outList[selected.index] || []) {
        const to = projectPoint("honest", state.honestPositions[target], geo);
        const mutual = graph.adj[target][selected.index] === 1;
        drawDirectedEdge(
          from,
          to,
          geo.honestRadius,
          geo.honestRadius,
          mutual,
          mutual ? MUTUAL_COLOR : ONE_WAY_COLOR,
        );
      }
      if (state.creatorTrusterSet.has(selected.index) && state.settings.sybilCount > 0) {
        const creator = projectPoint("sybil", state.sybilPositions[0], geo);
        drawDirectedEdge(
          from,
          creator,
          geo.honestRadius,
          geo.sybilRadius,
          false,
          ONE_WAY_COLOR,
        );
      }
      return;
    }

    const S = state.settings.sybilCount;
    if (S > 1) {
      drawSybilStar(selected.index, geo, 1, false);
    }

    // Selecting the creator also shows incoming honest trusters.
    if (
      selected.index === 0 &&
      state.creatorTrusters.length > 0 &&
      state.sybilPositions[0] &&
      state.honestPositions.length > 0
    ) {
      const from = projectPoint("sybil", state.sybilPositions[0], geo);
      for (const honestIndex of state.creatorTrusters) {
        const truster = projectPoint(
          "honest",
          state.honestPositions[honestIndex],
          geo,
        );
        drawDirectedEdge(
          truster,
          from,
          geo.honestRadius,
          geo.sybilRadius,
          false,
          ONE_WAY_COLOR,
        );
      }
    }
  }

  function drawExtendedEdges(propagation, geo) {
    for (const edge of propagation.honestEdges) {
      const from = projectPoint(
        "honest",
        state.honestPositions[edge.u],
        geo,
      );
      const to = projectPoint("honest", state.honestPositions[edge.v], geo);
      drawDirectedEdge(
        from,
        to,
        geo.honestRadius,
        geo.honestRadius,
        edge.mutual,
        edge.mutual ? MUTUAL_COLOR : ONE_WAY_COLOR,
        weightAlpha(edge.weight),
        weightLineWidth(edge.weight),
      );
    }

    if (state.settings.sybilCount > 0) {
      const creator = projectPoint("sybil", state.sybilPositions[0], geo);
      for (const cross of propagation.crossEdges) {
        const from = projectPoint(
          "honest",
          state.honestPositions[cross.honest],
          geo,
        );
        drawDirectedEdge(
          from,
          creator,
          geo.honestRadius,
          geo.sybilRadius,
          false,
          ONE_WAY_COLOR,
          weightAlpha(cross.weight),
          weightLineWidth(cross.weight),
        );
      }
    }

    if (propagation.sybilStar) {
      drawSybilStar(
        propagation.sybilStar.from,
        geo,
        propagation.sybilStar.weight,
        true,
      );
    }
  }

  function drawSideNodes(side, geo, selectionContext) {
    const settings = state.settings;
    const count = side === "honest" ? settings.honest : settings.sybilCount;
    if (count === 0) return;
    const positions = side === "honest" ? state.honestPositions : state.sybilPositions;
    const radius = side === "honest" ? geo.honestRadius : geo.sybilRadius;
    const fullColor = side === "honest" ? HONEST_COLOR : SYBIL_COLOR;
    const fadeColor = side === "honest" ? HONEST_FADE : SYBIL_FADE;
    const mode = selectionContext[side];

    if (mode === "all") {
      ctx.fillStyle = fullColor;
      ctx.beginPath();
      for (let i = 0; i < count; i++) {
        const p = projectPoint(side, positions[i], geo);
        addCircle(ctx, p.x, p.y, radius);
      }
      ctx.fill();
      return;
    }

    if (mode === "none") {
      ctx.fillStyle = fadeColor;
      ctx.beginPath();
      for (let i = 0; i < count; i++) {
        const p = projectPoint(side, positions[i], geo);
        addCircle(ctx, p.x, p.y, radius);
      }
      ctx.fill();
      return;
    }

    if (mode === "weights") {
      const weights =
        side === "honest"
          ? selectionContext.honestWeights
          : selectionContext.sybilWeights;
      if (!weights) return;
      ctx.fillStyle = fadeColor;
      ctx.beginPath();
      for (let i = 0; i < count; i++) {
        if (weights[i] > 0) continue;
        const p = projectPoint(side, positions[i], geo);
        addCircle(ctx, p.x, p.y, radius);
      }
      ctx.fill();

      const groups = new Map();
      for (let i = 0; i < count; i++) {
        const w = weights[i];
        if (!(w > 0)) continue;
        const key = Math.round(w * 100000) / 100000;
        let group = groups.get(key);
        if (!group) {
          group = [];
          groups.set(key, group);
        }
        group.push(i);
      }

      ctx.fillStyle = fullColor;
      for (const [w, indices] of groups) {
        ctx.save();
        ctx.globalAlpha = nodeWeightAlpha(w);
        ctx.beginPath();
        for (let k = 0; k < indices.length; k++) {
          const p = projectPoint(side, positions[indices[k]], geo);
          addCircle(ctx, p.x, p.y, radius);
        }
        ctx.fill();
        ctx.restore();
      }
      return;
    }

    // mode === "subset": only nodes involved in the selection stay bright.
    const involved =
      side === "honest"
        ? selectionContext.honestInvolved
        : selectionContext.sybilInvolved;
    if (!involved) return;
    ctx.fillStyle = fadeColor;
    ctx.beginPath();
    for (let i = 0; i < count; i++) {
      if (involved.has(i)) continue;
      const p = projectPoint(side, positions[i], geo);
      addCircle(ctx, p.x, p.y, radius);
    }
    ctx.fill();

    ctx.fillStyle = fullColor;
    ctx.beginPath();
    for (let i = 0; i < count; i++) {
      if (!involved.has(i)) continue;
      const p = projectPoint(side, positions[i], geo);
      addCircle(ctx, p.x, p.y, radius);
    }
    ctx.fill();
  }

  function drawHubRings(geo, selectionContext) {
    const settings = state.settings;
    if (settings.hubPct <= 0) return;
    const graph = state.graph;
    const radius = geo.honestRadius;
    if (radius <= 0) return;
    const involved = selectionContext.honestInvolved;
    for (const hub of graph.hubs) {
      const active =
        selectionContext.honest === "all" ||
        (selectionContext.honest === "subset" &&
          involved &&
          involved.has(hub)) ||
        (selectionContext.honest === "weights" &&
          selectionContext.honestWeights &&
          selectionContext.honestWeights[hub] > 0);
      ctx.beginPath();
      const p = projectPoint("honest", state.honestPositions[hub], geo);
      ctx.arc(p.x, p.y, radius + 1.8, 0, TAU);
      ctx.strokeStyle = active
        ? "rgba(155, 103, 0, 0.72)"
        : "rgba(155, 103, 0, 0.22)";
      ctx.lineWidth = 1.2;
      ctx.stroke();
    }
  }

  function drawCreatorRing(geo, selectionContext) {
    if (state.settings.sybilCount <= 0) return;
    const active =
      selectionContext.sybil === "all" ||
      (selectionContext.sybil === "subset" &&
        selectionContext.sybilInvolved &&
        selectionContext.sybilInvolved.has(0)) ||
      (selectionContext.sybil === "weights" &&
        selectionContext.sybilWeights &&
        selectionContext.sybilWeights[0] > 0);
    const p = projectPoint("sybil", state.sybilPositions[0], geo);
    const radius = Math.max(geo.sybilRadius + 2.8, 4.6);
    ctx.beginPath();
    ctx.arc(p.x, p.y, radius, 0, TAU);
    ctx.strokeStyle = active
      ? "rgba(23, 23, 19, 0.82)"
      : "rgba(23, 23, 19, 0.25)";
    ctx.lineWidth = 1.35;
    ctx.stroke();
  }

  function drawSelectionOverlay(selected, geo) {
    const graph = state.graph;
    const extended = state.settings.trustMode === "extended";
    if (!extended && selected.side === "honest") {
      const radius = geo.honestRadius;
      for (const target of graph.outList[selected.index] || []) {
        const p = projectPoint("honest", state.honestPositions[target], geo);
        const mutual = graph.adj[target][selected.index] === 1;
        ctx.beginPath();
        ctx.arc(p.x, p.y, Math.max(radius + 2.4, 4.2), 0, TAU);
        ctx.strokeStyle = mutual ? MUTUAL_COLOR : ONE_WAY_COLOR;
        ctx.lineWidth = 1.7;
        ctx.stroke();
      }
      if (state.creatorTrusterSet.has(selected.index) && state.settings.sybilCount > 0) {
        const p = projectPoint("sybil", state.sybilPositions[0], geo);
        ctx.beginPath();
        ctx.arc(p.x, p.y, Math.max(geo.sybilRadius + 2.4, 4.2), 0, TAU);
        ctx.strokeStyle = ONE_WAY_COLOR;
        ctx.lineWidth = 1.7;
        ctx.stroke();
      }
    } else if (
      !extended &&
      selected.side === "sybil" &&
      selected.index === 0 &&
      state.creatorTrusters.length > 0
    ) {
      // Ring the honest nodes that trust the selected creator.
      for (const honestIndex of state.creatorTrusters) {
        const p = projectPoint("honest", state.honestPositions[honestIndex], geo);
        ctx.beginPath();
        ctx.arc(p.x, p.y, Math.max(geo.honestRadius + 2.4, 4.2), 0, TAU);
        ctx.strokeStyle = ONE_WAY_COLOR;
        ctx.lineWidth = 1.7;
        ctx.stroke();
      }
    }

    const pos =
      selected.side === "honest"
        ? state.honestPositions[selected.index]
        : state.sybilPositions[selected.index];
    if (!pos) return;
    const p = projectPoint(selected.side, pos, geo);
    const radius =
      selected.side === "honest" ? geo.honestRadius : geo.sybilRadius;
    const halo = Math.max(radius + 4.5, 6);
    ctx.beginPath();
    ctx.arc(p.x, p.y, halo, 0, TAU);
    ctx.strokeStyle = "rgba(251, 250, 247, 0.92)";
    ctx.lineWidth = 5;
    ctx.stroke();
    ctx.strokeStyle = INK;
    ctx.lineWidth = 1.8;
    ctx.stroke();
  }

  function draw() {
    if (!state.settings) return;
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

    const geo = geometryFor(width, height);

    // Two half-pane backgrounds and a divider.
    ctx.fillStyle = "rgba(180, 35, 35, 0.045)";
    ctx.fillRect(0, 0, geo.mid, height);
    ctx.fillStyle = "rgba(45, 95, 139, 0.045)";
    ctx.fillRect(geo.mid, 0, width - geo.mid, height);
    ctx.strokeStyle = "rgba(23, 23, 19, 0.18)";
    ctx.lineWidth = 1;
    const dividerX = Math.round(geo.mid) + 0.5;
    ctx.beginPath();
    ctx.moveTo(dividerX, 0);
    ctx.lineTo(dividerX, height);
    ctx.stroke();

    if (state.settings.sybilCount === 0) {
      ctx.save();
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillStyle = "rgba(95, 93, 85, 0.72)";
      ctx.font =
        '600 12px ui-monospace, "SFMono-Regular", Menlo, Consolas, monospace';
      ctx.fillText("Sybil cluster is empty", geo.mid / 2, height / 2 - 8);
      ctx.font =
        '11px ui-monospace, "SFMono-Regular", Menlo, Consolas, monospace';
      ctx.fillText(
        "Raise the Sybil multiplier to add nodes",
        geo.mid / 2,
        height / 2 + 11,
      );
      ctx.restore();
    }

    const cacheKey = `${state.graphVersion}:${pixelWidth}x${pixelHeight}`;
    if (edgeLayerKey !== cacheKey) {
      renderBackgroundEdges(pixelWidth, pixelHeight, width, height, dpr, geo);
      edgeLayerKey = cacheKey;
    }
    ctx.save();
    ctx.globalAlpha = state.selected ? 0.3 : 1;
    ctx.drawImage(edgeLayer, 0, 0, width, height);
    ctx.restore();

    const selected = state.selected;
    const selectionContext = {};
    const extended =
      selected && state.settings.trustMode === "extended"
        ? computeExtendedTrust(selected)
        : null;

    if (!selected) {
      selectionContext.honest = "all";
      selectionContext.sybil = "all";
    } else if (extended) {
      selectionContext.honest = "weights";
      selectionContext.honestWeights = extended.honestWeights;
      selectionContext.sybil = "weights";
      selectionContext.sybilWeights = extended.sybilWeights;
    } else if (selected.side === "honest") {
      const targets = new Set(state.graph.outList[selected.index] || []);
      targets.add(selected.index);
      selectionContext.honestInvolved = targets;
      selectionContext.honest = "subset";
      if (
        state.creatorTrusterSet.has(selected.index) &&
        state.settings.sybilCount > 0
      ) {
        selectionContext.sybil = "subset";
        selectionContext.sybilInvolved = new Set([0]);
      } else {
        selectionContext.sybil = "none";
      }
    } else {
      selectionContext.sybil = "all";
      if (selected.index === 0 && state.creatorTrusters.length > 0) {
        selectionContext.honest = "subset";
        selectionContext.honestInvolved = new Set(state.creatorTrusters);
      } else {
        selectionContext.honest = "none";
      }
    }

    if (selected) {
      if (extended) drawExtendedEdges(extended, geo);
      else drawSelectedEdges(selected, geo);
    }

    drawSideNodes("sybil", geo, selectionContext);
    drawSideNodes("honest", geo, selectionContext);
    drawCreatorRing(geo, selectionContext);
    drawHubRings(geo, selectionContext);
    if (selected) drawSelectionOverlay(selected, geo);
  }

  // ---------- controls, summary, and selection UI ----------

  function syncControlOutputs(settings) {
    ui.honestOut.textContent = `${settings.honest} nodes`;
    ui.multOut.textContent = `×${formatMultiplier(settings.mult)} · ${formatCount(settings.sybilCount)} Sybils`;
    const extended = settings.trustMode === "extended";
    ui.trustViewControls.classList.toggle("is-extended", extended);
    ui.hopWeightControl.hidden = !extended;
    ui.hopWeight.disabled = !extended;
    ui.hopWeightOut.textContent = `${settings.hopWeightPct}% per hop`;
    if (Number(ui.bucketK.value) !== settings.bucketSize) {
      ui.bucketK.value = String(settings.bucketSize);
    }
    ui.bucketKOut.textContent = String(settings.bucketSize);
    ui.creatorTrust.max = String(settings.honest);
    ui.creatorTrust.disabled = settings.sybilCount === 0;
    if (Number(ui.creatorTrust.value) !== settings.creatorRequested) {
      ui.creatorTrust.value = String(settings.creatorRequested);
    }
    if (settings.sybilCount === 0) {
      ui.creatorTrustOut.textContent = "no Sybils yet";
    } else {
      const trusters = settings.creatorTrusters;
      ui.creatorTrustOut.textContent = `${trusters} honest ${trusters === 1 ? "node" : "nodes"} → S001`;
    }
    ui.mutualOut.textContent = `${settings.mutualPct}% two-way · ${100 - settings.mutualPct}% one-way`;
    if (settings.hubPct === 0) {
      ui.hubOut.textContent = "0% · flat horizontal";
    } else if (settings.hubPct === 100) {
      ui.hubOut.textContent = "100% · pure hub-and-spoke";
    } else {
      ui.hubOut.textContent = `${settings.hubPct}% hub-and-spoke`;
    }
    if (Number.parseInt(ui.seed.value, 10) !== settings.seed) {
      ui.seed.value = String(settings.seed);
    }
  }

  function renderStaticInfo() {
    const settings = state.settings;
    const graph = state.graph;
    const S = settings.sybilCount;
    const H = settings.honest;
    const trusterCount = state.creatorTrusters.length;

    ui.sybilPaneSub.textContent =
      S === 0
        ? "0 nodes · Sybil cluster is empty"
        : `${formatCount(S)} ${S === 1 ? "node" : "nodes"} · one entity · creator S001 trusted by ${formatCount(trusterCount)} honest`;
    if (settings.hubPct > 0) {
      ui.honestPaneSub.textContent = `${formatCount(H)} ${H === 1 ? "node" : "nodes"} · ${graph.hubs.length} hubs · ${settings.smooth ? "smoothed" : "uniform soup"}`;
    } else {
      ui.honestPaneSub.textContent = `${formatCount(H)} nodes · flat horizontal · ${settings.smooth ? "smoothed" : "uniform soup"}`;
    }

    ui.canvas.setAttribute(
      "aria-label",
      `Trust soup: ${formatCount(S)} Sybil nodes from one entity on the left and ${formatCount(H)} honest nodes on the right. The Sybil creator S001 is trusted by ${formatCount(trusterCount)} honest nodes. Click a node to inspect who it trusts directly.`,
    );

    const twoWayPct = Math.round(graph.mutualFraction * 100);
    const oneWayPct = graph.directed > 0 ? 100 - twoWayPct : 0;
    const sybilTrusts = S > 1 ? S * (S - 1) : 0;
    const cards = [
      {
        label: "Honest nodes",
        value: formatCount(H),
        note: settings.hubPct > 0 ? `${graph.hubs.length} hubs in the web` : "flat uniform web",
      },
      {
        label: "Honest direct trusts",
        value: formatCount(graph.directed),
        note: `${formatCount(graph.mutualPairs)} mutual friendships`,
      },
      {
        label: "Two-way friendship",
        value: `${twoWayPct}%`,
        note: `${formatCount(graph.mutualDirected)} of ${formatCount(graph.directed)} directed edges`,
      },
      {
        label: "One-way trust",
        value: `${oneWayPct}%`,
        note: `${formatCount(graph.oneWayDirected)} directed edges`,
      },
      {
        label: "Sybil cluster",
        value: formatCount(S),
        note:
          S === 0
            ? "empty — multiplier 0"
            : `1 entity · ${formatCount(trusterCount)} honest trust S001`,
      },
      {
        label: "Sybil internal trust",
        value: formatCount(sybilTrusts),
        note: S === 0 ? "no Sybil edges" : "100% mutual · complete clique",
      },
    ];

    ui.summaryGrid.innerHTML = cards
      .map(
        (card) => `
          <div class="metric">
            <span>${card.label}</span>
            <strong>${card.value}</strong>
            <small>${card.note}</small>
          </div>`,
      )
      .join("");

    renderAggregateStats();
  }

  function chipHtml(side, index, kind, symbol, title) {
    const label =
      side === "honest"
        ? `H${padHonest(index)}`
        : `S${padSybil(index)}`;
    return `<button type="button" class="target-chip ${kind}" data-side="${side}" data-index="${index}" title="${title}">${label} <span aria-hidden="true">${symbol}</span></button>`;
  }

  function weightedChipHtml(side, index, weight, title) {
    const label =
      side === "honest" ? `H${padHonest(index)}` : `S${padSybil(index)}`;
    const cls = side === "honest" ? "weighted" : "weighted sybil";
    return `<button type="button" class="target-chip ${cls}" data-side="${side}" data-index="${index}" title="${title}">${label} <span class="chip-weight">${formatWeightPercent(weight)}</span></button>`;
  }

  function extendedSelectionHtml(selected) {
    const settings = state.settings;
    const graph = state.graph;
    const propagation = computeExtendedTrust(selected);
    const H = settings.honest;
    const S = settings.sybilCount;
    const pct = settings.hopWeightPct;
    const isHonest = selected.side === "honest";
    const idx = selected.index;

    let head;
    let summary;

    if (isHonest) {
      const isHub = settings.hubPct > 0 && graph.hubFlag[idx] === 1;
      head = `
        <div class="selection-head">
          <span class="node-badge honest">H${padHonest(idx)}</span>
          <strong>Honest node #${idx + 1}</strong>
          ${isHub ? '<span class="tag hub">hub</span>' : ""}
          <span class="tag">honest</span>
          <span class="tag">extended</span>
        </div>`;
      const sybilPart =
        S === 0
          ? "0 Sybils"
          : `${formatCount(propagation.sybilReached)} of ${formatCount(S)} Sybils`;
      summary = `Simple extended trust at ${pct}% per hop (5% floor): reaches ${formatCount(propagation.honestReached)} of ${formatCount(H)} honest nodes and ${sybilPart}.`;
    } else {
      const isCreator = idx === 0;
      const otherWeight = propagation.sybilStar
        ? propagation.sybilStar.weight
        : 0;
      head = `
        <div class="selection-head">
          <span class="node-badge sybil">S${padSybil(idx)}</span>
          <strong>Sybil node #${idx + 1}</strong>
          ${isCreator ? '<span class="tag creator">creator</span>' : ""}
          <span class="tag sybil">sybil</span>
          <span class="tag">one entity</span>
          <span class="tag">extended</span>
        </div>`;

      if (S <= 1) {
        summary = isCreator
          ? "S001 is the Sybil creator — the operator behind the whole cluster. It is the only Sybil, so extended trust reaches nothing else."
          : "This is the only Sybil in the cluster, so extended trust reaches nothing else.";
      } else {
        const base = isCreator
          ? "S001 is the Sybil creator — the operator behind the whole cluster. "
          : `One of ${formatCount(S)} Sybils controlled by the same entity as creator S001. `;
        summary =
          `${base}Simple extended trust at ${pct}% per hop reaches all ${formatCount(S)} Sybils: ` +
          `the other Sybils arrive at ${formatWeightPercent(otherWeight)} weight. ` +
          "No honest nodes are reached from the Sybil side.";
        if (isCreator) {
          const trusters = state.creatorTrusters.length;
          summary += ` S001 is trusted directly by ${formatCount(trusters)} honest ${trusters === 1 ? "node" : "nodes"}.`;
        }
      }
    }

    const honestList = [];
    for (let i = 0; i < H; i++) {
      if (isHonest && i === idx) continue;
      const weight = propagation.honestWeights[i];
      if (weight > 0) honestList.push({ index: i, weight });
    }
    honestList.sort((a, b) => b.weight - a.weight || a.index - b.index);
    const honestChips = honestList
      .map((item) =>
        weightedChipHtml(
          "honest",
          item.index,
          item.weight,
          `H${padHonest(item.index)} reached with weight ${formatWeightPercent(item.weight)}`,
        ),
      )
      .join("");
    const honestBlock =
      honestList.length > 0
        ? `<span class="chip-label">Other reached honest nodes (${formatCount(honestList.length)})</span>
           <div class="target-chips">${honestChips}</div>`
        : "";

    let sybilBlock = "";
    if (S > 0) {
      const otherSybilCount =
        propagation.sybilReached - (selected.side === "sybil" ? 1 : 0);
      if (otherSybilCount > 0) {
        let sybilChips = "";
        if (isHonest) {
          sybilChips += weightedChipHtml(
            "sybil",
            0,
            propagation.sybilWeights[0],
            `Sybil creator S001 reached with weight ${formatWeightPercent(propagation.sybilWeights[0])}`,
          );
          if (S > 1 && propagation.sybilWeights[1] > 0) {
            const others = S - 1;
            sybilChips += `<span class="more-note">+${formatCount(others)} other ${others === 1 ? "Sybil" : "Sybils"} at ${formatWeightPercent(propagation.sybilWeights[1])}</span>`;
          } else if (S > 1) {
            sybilChips +=
              '<span class="more-note">Other Sybils fall below the 5% floor at this hop weight</span>';
          }
        } else {
          const others = [];
          for (let j = 0; j < S; j++) {
            if (j === idx) continue;
            if (propagation.sybilWeights[j] > 0) {
              others.push({ index: j, weight: propagation.sybilWeights[j] });
            }
          }
          if (others.length <= 20) {
            others.sort((a, b) => a.index - b.index);
            sybilChips = others
              .map((item) =>
                weightedChipHtml(
                  "sybil",
                  item.index,
                  item.weight,
                  `S${padSybil(item.index)} reached with weight ${formatWeightPercent(item.weight)}`,
                ),
              )
              .join("");
          } else {
            if (idx !== 0) {
              sybilChips += weightedChipHtml(
                "sybil",
                0,
                propagation.sybilWeights[0],
                `Sybil creator S001 reached with weight ${formatWeightPercent(propagation.sybilWeights[0])}`,
              );
            }
            const rest = others.length - (idx !== 0 ? 1 : 0);
            const weight =
              propagation.sybilWeights[idx === 0 ? 1 : 0];
            sybilChips += `<span class="more-note">+${formatCount(rest)} more Sybils at ${formatWeightPercent(weight)}</span>`;
          }
        }
        sybilBlock = `<span class="chip-label">Reached Sybils (${formatCount(propagation.sybilReached)} of ${formatCount(S)})</span>
          <div class="target-chips">${sybilChips}</div>`;
      }
    }

    const note = `Simple extended trust follows outgoing edges only. Weight starts at 100% on the selected node, multiplies by ${pct}% per hop, and nodes below 5% are hidden. Click a chip to inspect that node.`;

    return `
      ${head}
      <p class="selection-summary">${summary}</p>
      ${honestBlock}
      ${sybilBlock}
      <p class="selection-note">${note}</p>`;
  }

  function renderSelection() {
    const selected = state.selected;
    ui.clearSelection.hidden = !selected;

    if (!selected) {
      ui.selectionBody.innerHTML = `
        <p class="selection-empty">
          Click any node — or tap on mobile — to highlight trust from it.
          Background links stay faint; selecting a node dims the rest and brightens
          the trust it reaches. Change <strong>Mode</strong> to
          <strong>Simple extended trust</strong> for weighted transitive reachability.
          There is no flow or root calculation.
        </p>`;
      return;
    }

    if (state.settings.trustMode === "extended") {
      ui.selectionBody.innerHTML = extendedSelectionHtml(selected);
      return;
    }

    if (selected.side === "honest") {
      const graph = state.graph;
      const idx = selected.index;
      const targets = graph.outList[idx] || [];
      const mutualCount = targets.reduce(
        (count, target) => count + (graph.adj[target][idx] === 1 ? 1 : 0),
        0,
      );
      const oneWayCount = targets.length - mutualCount;
      const isHub = state.settings.hubPct > 0 && graph.hubFlag[idx] === 1;
      const trustsCreator =
        state.settings.sybilCount > 0 && state.creatorTrusterSet.has(idx);

      let chips = targets
        .map((target) => {
          const mutual = graph.adj[target][idx] === 1;
          return chipHtml(
            "honest",
            target,
            mutual ? "mutual" : "one-way",
            mutual ? "↔" : "→",
            mutual
              ? `Mutual friendship: H${padHonest(idx)} and H${padHonest(target)} trust each other`
              : `One-way trust: H${padHonest(idx)} trusts H${padHonest(target)}`,
          );
        })
        .join("");
      if (trustsCreator) {
        chips += chipHtml(
          "sybil",
          0,
          "one-way cross",
          "→",
          `One-way trust: H${padHonest(idx)} trusts the Sybil creator S001 directly`,
        );
      }

      let summary =
        targets.length === 0
          ? "Trusts no honest nodes directly."
          : `Trusts ${formatCount(targets.length)} honest ${targets.length === 1 ? "node" : "nodes"} directly: ${formatCount(mutualCount)} mutual ${mutualCount === 1 ? "friendship" : "friendships"} ↔ and ${formatCount(oneWayCount)} one-way →.`;
      if (trustsCreator) {
        summary += " Also trusts the Sybil creator S001 directly (one-way →).";
      }
      const trustedBy = `Trusted directly by ${formatCount(graph.inCounts[idx])} honest ${graph.inCounts[idx] === 1 ? "node" : "nodes"}.`;

      ui.selectionBody.innerHTML = `
        <div class="selection-head">
          <span class="node-badge honest">H${padHonest(idx)}</span>
          <strong>Honest node #${idx + 1}</strong>
          ${isHub ? '<span class="tag hub">hub</span>' : ""}
          <span class="tag">honest</span>
        </div>
        <p class="selection-summary">${summary} ${trustedBy}</p>
        <div class="target-chips">${
          chips ||
          '<span class="selection-empty">No outgoing trust edges.</span>'
        }</div>
        <p class="selection-note">Direct outgoing trust only. Choose Simple extended trust in Mode for weighted transitive reach. Click a chip to inspect that node.</p>`;
      return;
    }

    const S = state.settings.sybilCount;
    const idx = selected.index;
    const others = S - 1;
    const isCreator = idx === 0;
    let chips = "";
    if (others > 0) {
      const limit = 20;
      if (S - 1 <= limit) {
        for (let j = 0; j < S; j++) {
          if (j === idx) continue;
          chips += chipHtml(
            "sybil",
            j,
            "sybil",
            "↔",
            `Sybil S${padSybil(j)} trusts S${padSybil(idx)} back`,
          );
        }
      } else {
        let shown = 0;
        for (let j = 0; j < S && shown < limit; j++) {
          if (j === idx) continue;
          chips += chipHtml(
            "sybil",
            j,
            "sybil",
            "↔",
            `Sybil S${padSybil(j)} trusts S${padSybil(idx)} back`,
          );
          shown++;
        }
        chips += `<span class="more-note">+${formatCount(others - limit)} more Sybils</span>`;
      }
    }

    let summary;
    if (isCreator) {
      const trusterCount = state.creatorTrusters.length;
      summary =
        `S001 is the Sybil creator — the operator behind the whole cluster. ` +
        (others === 0
          ? "It is the only Sybil in the cluster. "
          : `It trusts all ${formatCount(others)} other ${others === 1 ? "Sybil" : "Sybils"} directly, and every one of them trusts it back — complete mutual trust. `) +
        (trusterCount === 0
          ? "No honest nodes trust it yet."
          : `Trusted directly by ${formatCount(trusterCount)} honest ${trusterCount === 1 ? "node" : "nodes"}.`);
    } else {
      summary =
        others === 0
          ? `This is the only Sybil in the cluster, so it has no Sybil peers to trust.`
          : `One of ${formatCount(S)} Sybils controlled by the same entity as creator S001. It trusts all ${formatCount(others)} other ${others === 1 ? "Sybil" : "Sybils"} directly, and every one of them trusts it back — complete mutual trust.`;
    }

    let chipsBlock = "";
    if (isCreator) {
      const trusterChips = state.creatorTrusters
        .map((honestIndex) =>
          chipHtml(
            "honest",
            honestIndex,
            "one-way",
            "→",
            `H${padHonest(honestIndex)} trusts the Sybil creator S001 directly`,
          ),
        )
        .join("");
      chipsBlock = `
        <span class="chip-label">Trusts ${formatCount(others)} other ${others === 1 ? "Sybil" : "Sybils"} directly</span>
        <div class="target-chips">${
          chips ||
          '<span class="selection-empty">No other Sybils to trust.</span>'
        }</div>
        <span class="chip-label">Trusted directly by ${formatCount(state.creatorTrusters.length)} honest ${state.creatorTrusters.length === 1 ? "node" : "nodes"}</span>
        <div class="target-chips">${
          trusterChips ||
          '<span class="selection-empty">No honest nodes trust S001 yet.</span>'
        }</div>`;
    } else {
      chipsBlock = `<div class="target-chips">${chips}</div>`;
    }

    const note = isCreator
      ? "The creator is the operator who generated the Sybil cluster. Honest trust into S001 arrives as one-way green edges. Click a chip to inspect that node."
      : "Maximally co-trusting strategy: the Sybils form a complete clique where every Sybil trusts every other Sybil. Choose Simple extended trust in Mode for weighted transitive reach.";

    ui.selectionBody.innerHTML = `
      <div class="selection-head">
        <span class="node-badge sybil">S${padSybil(idx)}</span>
        <strong>Sybil node #${idx + 1}</strong>
        ${isCreator ? '<span class="tag creator">creator</span>' : ""}
        <span class="tag sybil">sybil</span>
        <span class="tag">one entity</span>
      </div>
      <p class="selection-summary">${summary}</p>
      ${chipsBlock}
      <p class="selection-note">${note}</p>`;
  }

  function rebuild() {
    const settings = readSettings();
    const previousSeed = state.settings ? state.settings.seed : null;
    const graph = generateHonestGraph(settings);
    const honestPositions = honestPositionsFor(settings, graph);
    const sybilPositions = makeLayout(settings.sybilCount, settings.seed, "sybil");
    const creatorTrusters =
      settings.sybilCount > 0
        ? chooseCreatorTrusters(
            settings.honest,
            settings.creatorTrusters,
            settings.seed,
          )
        : [];

    state.settings = settings;
    state.graph = graph;
    state.honestPositions = honestPositions;
    state.sybilPositions = sybilPositions;
    state.creatorTrusters = creatorTrusters;
    state.creatorTrusterSet = new Set(creatorTrusters);
    state.graphVersion++;
    ensureIds(settings);

    if (previousSeed !== null && previousSeed !== settings.seed) {
      state.selected = null;
    }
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
    renderStaticInfo();
    renderSelection();
    renderRoutingPanel();
    draw();
  }

  function updateTrustView() {
    if (!state.settings) {
      rebuild();
      return;
    }
    const trustMode = ui.trustMode.value === "extended" ? "extended" : "direct";
    const hopWeightPct = clampInt(ui.hopWeight.value, 5, 100, 50);
    if (
      state.settings.trustMode === trustMode &&
      state.settings.hopWeightPct === hopWeightPct
    ) {
      return;
    }
    state.settings = { ...state.settings, trustMode, hopWeightPct };
    syncControlOutputs(state.settings);
    renderStaticInfo();
    renderSelection();
    renderRoutingPanel();
    draw();
  }

  function updateBucketK() {
    if (!state.settings) {
      rebuild();
      return;
    }
    const bucketSize = clampInt(ui.bucketK.value, 1, 64, DEFAULT_BUCKET_SIZE);
    if (state.settings.bucketSize === bucketSize) return;
    state.settings = { ...state.settings, bucketSize };
    syncControlOutputs(state.settings);
    renderRoutingPanel();
    renderAggregateStats();
  }

  function selectNode(side, index) {
    if (!state.settings) return;
    if (side === "honest" && (index < 0 || index >= state.settings.honest)) return;
    if (side === "sybil" && (index < 0 || index >= state.settings.sybilCount)) return;
    state.selected = { side, index };
    renderSelection();
    renderRoutingPanel();
    draw();
  }

  function clearSelection() {
    if (!state.selected) return;
    state.selected = null;
    renderSelection();
    renderRoutingPanel();
    draw();
  }

  // ---------- hit testing and events ----------

  function findNodeAt(clientX, clientY) {
    if (!state.settings) return null;
    const rect = ui.canvas.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;
    const x = clientX - rect.left;
    const y = clientY - rect.top;
    if (x < 0 || y < 0 || x > rect.width || y > rect.height) return null;

    const geo = geometryFor(rect.width, rect.height);
    const side = x < geo.mid ? "sybil" : "honest";
    const positions = side === "honest" ? state.honestPositions : state.sybilPositions;
    const radius = side === "honest" ? geo.honestRadius : geo.sybilRadius;
    const threshold = Math.max(radius + 6, 11);
    const thresholdSq = threshold * threshold;

    let best = null;
    let bestDistSq = Infinity;
    for (let i = 0; i < positions.length; i++) {
      const pos = positions[i];
      const px =
        side === "honest"
          ? geo.mid + geo.pad + pos.x * geo.paneW
          : geo.pad + pos.x * geo.paneW;
      const py = geo.pad + pos.y * geo.paneH;
      const dx = px - x;
      const dy = py - y;
      const distSq = dx * dx + dy * dy;
      if (distSq <= thresholdSq && distSq < bestDistSq) {
        bestDistSq = distSq;
        best = { side, index: i };
      }
    }
    return best;
  }

  for (const input of [ui.honest, ui.mult, ui.creatorTrust, ui.mutual, ui.hub]) {
    input.addEventListener("input", rebuild);
  }

  ui.smooth.addEventListener("change", rebuild);
  ui.trustMode.addEventListener("change", updateTrustView);
  ui.hopWeight.addEventListener("input", updateTrustView);
  ui.bucketK.addEventListener("input", updateBucketK);
  ui.seed.addEventListener("change", rebuild);
  ui.seed.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      rebuild();
    }
  });

  ui.newSeed.addEventListener("click", () => {
    const current = clampInt(ui.seed.value, 0, 99999, 7);
    ui.seed.value = String((current + 1) % 100000);
    rebuild();
  });

  ui.clearSelection.addEventListener("click", clearSelection);

  ui.aggregateGrid.addEventListener("click", (event) => {
    const card = event.target.closest(".metric-button");
    if (!card) return;
    const index = Number.parseInt(card.dataset.nodeIndex, 10);
    if (!Number.isFinite(index)) return;
    selectNode("honest", index);
    const stage = ui.canvas.closest(".stage-panel");
    if (stage && typeof stage.scrollIntoView === "function") {
      stage.scrollIntoView({ behavior: "smooth", block: "center" });
    }
  });

  ui.selectionBody.addEventListener("click", (event) => {
    const chip = event.target.closest(".target-chip");
    if (!chip) return;
    const side = chip.dataset.side;
    const index = Number.parseInt(chip.dataset.index, 10);
    if (!Number.isFinite(index)) return;
    selectNode(side, index);
  });

  ui.canvas.addEventListener("click", (event) => {
    const hit = findNodeAt(event.clientX, event.clientY);
    if (!hit) {
      clearSelection();
      return;
    }
    if (
      state.selected &&
      state.selected.side === hit.side &&
      state.selected.index === hit.index
    ) {
      clearSelection();
      return;
    }
    selectNode(hit.side, hit.index);
  });

  ui.canvas.addEventListener("pointermove", (event) => {
    if (event.pointerType === "touch") return;
    const hit = findNodeAt(event.clientX, event.clientY);
    ui.canvas.style.cursor = hit ? "pointer" : "default";
  });

  ui.canvas.addEventListener("pointerleave", () => {
    ui.canvas.style.cursor = "default";
  });

  window.addEventListener("keydown", (event) => {
    if (event.key === "Escape") clearSelection();
  });

  if ("ResizeObserver" in window) {
    const observer = new ResizeObserver(() => {
      if (state.settings) draw();
    });
    observer.observe(ui.canvas);
  } else {
    window.addEventListener("resize", () => {
      if (state.settings) draw();
    });
  }

  rebuild();
})();

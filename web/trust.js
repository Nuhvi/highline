(() => {
  "use strict";

  const $ = (id) => document.getElementById(id);

  const ui = {
    form: $("trust-controls"),
    seed: $("trust-seed"),
    honest: $("trust-honest"),
    sybils: $("trust-sybils"),
    attacks: $("trust-attacks"),
    cutoff: $("trust-cutoff"),
    cutoffValue: $("trust-cutoff-value"),
    multi: $("trust-multi"),
    regenerate: $("trust-regenerate"),
    status: $("trust-status"),
    statRoots: $("stat-roots"),
    statTrusted: $("stat-trusted"),
    statHonest: $("stat-honest"),
    statSybils: $("stat-sybils"),
    statSybilMass: $("stat-sybil-mass"),
    graph: $("trust-graph"),
    inspector: $("trust-inspector"),
  };

  const SVG_NS = "http://www.w3.org/2000/svg";
  const VIEW_WIDTH = 960;
  const VIEW_HEIGHT = 640;
  const VIEW_PAD = 48;
  const STAY_PROBABILITY = 0.85;

  const state = {
    graph: null,
    roots: new Set(),
    focus: null,
    hovered: null,
    flow: new Map(),
    trusted: new Set(),
    cutoff: 0.015,
    previous: null,
    multiRoot: false,
    nodeEls: new Map(),
    edgeEls: new Map(),
  };

  function clampInt(value, min, max, fallback) {
    const parsed = Number.parseInt(value, 10);
    if (!Number.isFinite(parsed)) return fallback;
    return Math.min(max, Math.max(min, parsed));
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

  function splitSizes(total, groups) {
    const base = Math.floor(total / groups);
    const remainder = total % groups;
    return Array.from({ length: groups }, (_, index) => base + (index < remainder ? 1 : 0));
  }

  function communityCountFor(honestCount) {
    if (honestCount >= 48) return 4;
    if (honestCount >= 24) return 3;
    if (honestCount >= 14) return 2;
    return 1;
  }

  function readSettings() {
    const honest = clampInt(ui.honest.value, 12, 48, 28);
    const sybils = clampInt(ui.sybils.value, 0, 10, 6);
    const attacks = clampInt(ui.attacks.value, 0, 5, 2);
    const seed = clampInt(ui.seed.value, 0, 99999, 7);
    return { seed, honest, sybils, attacks };
  }

  function writeSettings(settings) {
    ui.seed.value = String(settings.seed);
    ui.honest.value = String(settings.honest);
    ui.sybils.value = String(settings.sybils);
    ui.attacks.value = String(settings.attacks);
    ui.attacks.disabled = settings.sybils === 0;
  }

  function generateGraph(settings) {
    const rng = makeRng(
      hashSeed(
        `highline-trust-v1:${settings.seed}:${settings.honest}:${settings.sybils}:${settings.attacks}`,
      ),
    );
    const communityCount = communityCountFor(settings.honest);
    const communitySizes = splitSizes(settings.honest, communityCount);
    const clusterCount = communityCount + (settings.sybils > 0 ? 1 : 0);
    const sybilCluster = communityCount;

    const nodes = [];
    const communities = Array.from({ length: communityCount }, () => []);

    let honestIndex = 0;
    for (let community = 0; community < communityCount; community += 1) {
      for (let local = 0; local < communitySizes[community]; local += 1) {
        const id = `h${honestIndex}`;
        nodes.push({
          id,
          label: `H${honestIndex + 1}`,
          role: "honest",
          cluster: community,
          community,
          x: 0,
          y: 0,
        });
        communities[community].push(id);
        honestIndex += 1;
      }
    }

    const sybilIds = [];
    for (let i = 0; i < settings.sybils; i += 1) {
      const id = `s${i}`;
      nodes.push({
        id,
        label: `S${i + 1}`,
        role: "sybil",
        cluster: sybilCluster,
        community: null,
        x: 0,
        y: 0,
      });
      sybilIds.push(id);
    }

    const nodeById = new Map(nodes.map((node) => [node.id, node]));
    const undirected = new Map();
    const edgeKey = (a, b) => (a < b ? `${a}|${b}` : `${b}|${a}`);

    function addUndirected(a, b, kind = "honest") {
      if (a === b) return false;
      const key = edgeKey(a, b);
      if (undirected.has(key)) return false;
      undirected.set(key, { a, b, kind });
      return true;
    }

    function addRing(group, kind) {
      if (group.length < 2) return;
      for (let i = 0; i < group.length; i += 1) {
        addUndirected(group[i], group[(i + 1) % group.length], kind);
      }
    }

    function addRandomWithin(group, targetCount, kind) {
      if (group.length < 2) return;
      for (let n = 0; n < targetCount; n += 1) {
        for (let attempt = 0; attempt < 50; attempt += 1) {
          const a = pick(group, rng);
          const b = pick(group, rng);
          if (addUndirected(a, b, kind)) break;
        }
      }
    }

    for (let community = 0; community < communityCount; community += 1) {
      const group = communities[community];
      addRing(group, "honest");
      addRandomWithin(group, Math.max(1, Math.round(group.length * 1.05)), "honest");
    }

    // Keep the honest world connected, but with sparse bridges so trust is local.
    if (communityCount > 1) {
      for (let community = 0; community < communityCount - 1; community += 1) {
        addUndirected(
          pick(communities[community], rng),
          pick(communities[community + 1], rng),
          "honest",
        );
      }
      const extraBridges = Math.max(1, communityCount - 1);
      for (let n = 0; n < extraBridges; n += 1) {
        for (let attempt = 0; attempt < 60; attempt += 1) {
          const first = Math.floor(rng() * communityCount);
          let second = Math.floor(rng() * (communityCount - 1));
          if (second >= first) second += 1;
          if (addUndirected(pick(communities[first], rng), pick(communities[second], rng), "honest")) {
            break;
          }
        }
      }
    }

    if (sybilIds.length > 0) {
      addRing(sybilIds, "sybil");
      addRandomWithin(sybilIds, Math.max(1, Math.round(sybilIds.length * 1.35)), "sybil");
    }

    // Attack endorsements are one-way: an honest node vouches for a Sybil.
    // They are concentrated in the first community so changing the root between
    // communities produces visibly different leakage.
    const attackEdges = [];
    if (sybilIds.length > 0 && settings.attacks > 0) {
      const sourcePool = [...shuffle(communities[0], rng)];
      for (let community = 1; community < communityCount; community += 1) {
        sourcePool.push(...shuffle(communities[community], rng));
      }
      const targetPool = shuffle(sybilIds, rng);
      const total = Math.min(settings.attacks, sourcePool.length);
      for (let i = 0; i < total; i += 1) {
        const a = sourcePool[i];
        const b = targetPool[i % targetPool.length];
        if (!attackEdges.some((edge) => edge.a === a && edge.b === b)) {
          attackEdges.push({ a, b });
        }
      }
    }

    const graph = {
      settings,
      communityCount,
      clusterCount,
      nodes,
      nodeById,
      communities,
      sybilIds,
      undirected: [...undirected.values()],
      attackEdges,
      attackTotal: attackEdges.length,
    };

    graph.outgoing = buildOutgoing(graph);
    layoutGraph(graph, clusterCount, rng);
    return graph;
  }

  function buildOutgoing(graph) {
    const indexById = new Map(graph.nodes.map((node, index) => [node.id, index]));
    const outgoing = graph.nodes.map(() => new Set());
    for (const edge of graph.undirected) {
      const a = indexById.get(edge.a);
      const b = indexById.get(edge.b);
      outgoing[a].add(b);
      outgoing[b].add(a);
    }
    for (const edge of graph.attackEdges) {
      const a = indexById.get(edge.a);
      const b = indexById.get(edge.b);
      outgoing[a].add(b);
    }
    const indexByNodeId = new Map(graph.nodes.map((node, index) => [node.id, index]));
    return {
      indexById: indexByNodeId,
      lists: outgoing.map((set) => [...set]),
    };
  }

  function layoutGraph(graph, clusterCount, rng) {
    const centerX = VIEW_WIDTH / 2;
    const centerY = VIEW_HEIGHT / 2 + 4;
    const rx = VIEW_WIDTH * 0.305;
    const ry = VIEW_HEIGHT * 0.255;
    const centers = new Map();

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

    const clusterMembers = new Map();
    for (const node of graph.nodes) {
      if (!clusterMembers.has(node.cluster)) clusterMembers.set(node.cluster, []);
      clusterMembers.get(node.cluster).push(node);
    }

    const localEdges = new Map();
    for (const edge of graph.undirected) {
      const a = graph.nodeById.get(edge.a);
      const b = graph.nodeById.get(edge.b);
      if (a.cluster !== b.cluster) continue;
      if (!localEdges.has(a.cluster)) localEdges.set(a.cluster, []);
      localEdges.get(a.cluster).push(edge);
    }

    // Lay out each community locally around its own anchor. Sparse bridges and
    // attack links are drawn afterwards and must not pull whole communities
    // into the canvas edges.
    for (const [cluster, members] of clusterMembers) {
      const center = centers.get(cluster);
      const count = members.length;
      if (count === 1) {
        members[0].x = center.x;
        members[0].y = center.y;
        continue;
      }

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
      const spacing = count > 10 ? 44 : 48;
      const iterations = 240;
      const maxRadius = clusterCount >= 5 ? 78 : 96;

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

      // Force layouts can leave two labels nearly on top of each other.
      // Finish with a deterministic separation pass so every node stays easy
      // to click even in a ten-member community.
      const minCenterDistance = graph.nodes.length <= 36 ? 38 : graph.nodes.length <= 48 ? 34 : 30;
      for (let pass = 0; pass < 260; pass += 1) {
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
        node.x = Math.min(VIEW_WIDTH - VIEW_PAD, Math.max(VIEW_PAD, pos.x));
        node.y = Math.min(VIEW_HEIGHT - VIEW_PAD, Math.max(VIEW_PAD, pos.y));
      }
    }
  }

  function computeFlow(graph, roots) {
    const count = graph.nodes.length;
    const rootIds = [...roots].filter((id) => graph.outgoing.indexById.has(id));
    const masses = new Array(count).fill(0);

    if (rootIds.length === 0) {
      return new Map(graph.nodes.map((node) => [node.id, 0]));
    }

    const rootIndices = rootIds.map((id) => graph.outgoing.indexById.get(id));
    const rootWeight = 1 / rootIndices.length;
    const restart = new Array(count).fill(0);
    for (const index of rootIndices) restart[index] = rootWeight;

    let current = restart.slice();
    let next = new Array(count).fill(0);

    for (let iteration = 0; iteration < 2000; iteration += 1) {
      for (let i = 0; i < count; i += 1) next[i] = (1 - STAY_PROBABILITY) * restart[i];
      let dangling = 0;

      for (let from = 0; from < count; from += 1) {
        const outgoing = graph.outgoing.lists[from];
        const share = STAY_PROBABILITY * current[from];
        if (outgoing.length === 0) {
          dangling += share;
        } else {
          const each = share / outgoing.length;
          for (const to of outgoing) next[to] += each;
        }
      }

      if (dangling > 0) {
        for (const index of rootIndices) next[index] += dangling * rootWeight;
      }

      let difference = 0;
      for (let i = 0; i < count; i += 1) difference += Math.abs(next[i] - current[i]);
      [current, next] = [next, current];
      if (difference < 1e-14) break;
    }

    for (let i = 0; i < count; i += 1) masses[i] = current[i];
    return new Map(graph.nodes.map((node, index) => [node.id, masses[index]]));
  }

  function refreshTrust() {
    state.flow = computeFlow(state.graph, state.roots);
    const trusted = new Set();
    for (const node of state.graph.nodes) {
      const mass = state.flow.get(node.id) ?? 0;
      if (state.roots.has(node.id) || mass >= state.cutoff - 1e-12) {
        trusted.add(node.id);
      }
    }
    state.trusted = trusted;
  }

  function activeFocus() {
    return state.hovered ?? state.focus;
  }

  function roleLabel(node) {
    return node.role === "sybil" ? "Sybil identity" : "Honest member";
  }

  function clusterLabel(node) {
    if (node.role === "sybil") return "Sybil cluster";
    return `community ${node.cluster + 1} of ${state.graph.communityCount}`;
  }

  function formatPercent(value, digits = 1) {
    return `${(value * 100).toFixed(digits)}%`;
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

  function statusTextAndClass() {
    const graph = state.graph;
    if (state.roots.size === 0) {
      return {
        className: "status warn",
        text: "No root selected — trust flow is zero. Click any node to choose one.",
      };
    }

    let trustedHonest = 0;
    let trustedSybils = 0;
    let sybilMass = 0;
    for (const node of graph.nodes) {
      const trusted = state.trusted.has(node.id);
      if (node.role === "sybil") {
        sybilMass += state.flow.get(node.id) ?? 0;
        if (trusted) trustedSybils += 1;
      } else if (trusted) {
        trustedHonest += 1;
      }
    }

    const roots = nodeSeeds();
    const sybilRoot = roots.some((node) => node.role === "sybil");
    const rootPhrase = roots.length === 1 ? `Root ${rootSummaryText()}` : `Roots ${rootSummaryText()}`;
    const base = `${rootPhrase} · ${state.trusted.size} of ${graph.nodes.length} nodes trusted (${trustedHonest} honest, ${trustedSybils} Sybils) · Sybils hold ${formatPercent(sybilMass, 1)} of total trust mass`;

    if (sybilRoot) {
      return {
        className: "status warn",
        text: `${base} · a Sybil is acting as root, so its cluster is trusted`,
      };
    }
    if (trustedSybils > 0) {
      return {
        className: "status warn",
        text: `${base} · attack links leaked enough mass for Sybils to pass the cutoff`,
      };
    }
    return { className: "status ok", text: base };
  }

  function renderStats() {
    const graph = state.graph;
    const honest = graph.nodes.filter((node) => node.role === "honest");
    const sybils = graph.nodes.filter((node) => node.role === "sybil");
    const honestTrusted = honest.filter((node) => state.trusted.has(node.id)).length;
    const sybilTrusted = sybils.filter((node) => state.trusted.has(node.id)).length;
    let sybilMass = 0;
    for (const node of sybils) sybilMass += state.flow.get(node.id) ?? 0;

    ui.statRoots.textContent = String(state.roots.size);
    ui.statTrusted.textContent = `${state.trusted.size} / ${graph.nodes.length}`;
    ui.statHonest.textContent = `${honestTrusted} / ${honest.length}`;
    ui.statSybils.textContent = `${sybilTrusted} / ${sybils.length}`;
    ui.statSybilMass.textContent = formatPercent(sybilMass, 1);
  }

  function renderStatus() {
    const { className, text } = statusTextAndClass();
    ui.status.className = className;
    ui.status.textContent = text;
  }

  function updateGraphState() {
    const graph = state.graph;
    if (!graph) return;

    for (const node of graph.nodes) {
      const entry = state.nodeEls.get(node.id);
      if (!entry) continue;
      const mass = state.flow.get(node.id) ?? 0;
      const trusted = state.trusted.has(node.id);
      const root = state.roots.has(node.id);
      entry.el.classList.toggle("is-trusted", trusted);
      entry.el.classList.toggle("is-untrusted", !trusted);
      entry.el.classList.toggle("is-root", root);
      entry.el.setAttribute("aria-pressed", root ? "true" : "false");
      entry.el.setAttribute(
        "aria-label",
        `${node.label}, ${roleLabel(node)}, ${root ? "root, " : ""}${trusted ? "trusted" : "below cutoff"}, trust mass ${formatPercent(mass, 2)}`,
      );
      const summary = `${node.label} · ${trusted ? "trusted" : "below cutoff"}${root ? " · root" : ""} · t = ${formatPercent(mass, 2)}`;
      entry.title.textContent = summary;
    }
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

  function normalEdgeClass(edge) {
    return edge.kind === "sybil" ? "edge sybil-edge" : "edge honest-edge";
  }

  function renderGraph() {
    const graph = state.graph;
    state.nodeEls = new Map();
    state.edgeEls = new Map();
    ui.graph.replaceChildren();

    const svg = document.createElementNS(SVG_NS, "svg");
    svg.setAttribute("viewBox", `0 0 ${VIEW_WIDTH} ${VIEW_HEIGHT}`);
    svg.setAttribute("role", "group");
    svg.setAttribute("aria-label", "Root-dependent endorsement graph");

    const defs = document.createElementNS(SVG_NS, "defs");
    const marker = document.createElementNS(SVG_NS, "marker");
    marker.setAttribute("id", "trust-arrow");
    marker.setAttribute("viewBox", "0 0 8 8");
    marker.setAttribute("refX", "7");
    marker.setAttribute("refY", "4");
    marker.setAttribute("markerWidth", "7");
    marker.setAttribute("markerHeight", "7");
    marker.setAttribute("orient", "auto-start-reverse");
    const arrow = document.createElementNS(SVG_NS, "path");
    arrow.setAttribute("d", "M 0 0 L 8 4 L 0 8 z");
    arrow.setAttribute("fill", "rgba(180, 35, 35, 0.82)");
    marker.append(arrow);
    defs.append(marker);
    svg.append(defs);

    const edgeLayer = document.createElementNS(SVG_NS, "g");
    edgeLayer.setAttribute("aria-hidden", "true");
    const nodeLayer = document.createElementNS(SVG_NS, "g");
    svg.append(edgeLayer, nodeLayer);

    const radius = graph.nodes.length <= 36 ? 15 : graph.nodes.length <= 48 ? 13.5 : 12;
    const fontSize = radius <= 12 ? 7.4 : radius <= 13.5 ? 8 : 9;

    const orderedEdges = [
      ...graph.undirected.filter((edge) => edge.kind !== "sybil"),
      ...graph.undirected.filter((edge) => edge.kind === "sybil"),
    ];
    for (const edge of orderedEdges) {
      const a = graph.nodeById.get(edge.a);
      const b = graph.nodeById.get(edge.b);
      const line = document.createElementNS(SVG_NS, "line");
      line.setAttribute("x1", a.x.toFixed(2));
      line.setAttribute("y1", a.y.toFixed(2));
      line.setAttribute("x2", b.x.toFixed(2));
      line.setAttribute("y2", b.y.toFixed(2));
      line.setAttribute("class", normalEdgeClass(edge));
      line.dataset.a = edge.a;
      line.dataset.b = edge.b;
      edgeLayer.append(line);
      state.edgeEls.set(`u:${edge.a}:${edge.b}`, line);
    }

    for (const edge of graph.attackEdges) {
      const a = graph.nodeById.get(edge.a);
      const b = graph.nodeById.get(edge.b);
      const dx = b.x - a.x;
      const dy = b.y - a.y;
      const length = Math.hypot(dx, dy) || 1;
      const endX = b.x - (dx / length) * (radius + 5);
      const endY = b.y - (dy / length) * (radius + 5);
      const line = document.createElementNS(SVG_NS, "line");
      line.setAttribute("x1", a.x.toFixed(2));
      line.setAttribute("y1", a.y.toFixed(2));
      line.setAttribute("x2", endX.toFixed(2));
      line.setAttribute("y2", endY.toFixed(2));
      line.setAttribute("class", "edge attack-edge");
      line.setAttribute("marker-end", "url(#trust-arrow)");
      line.dataset.a = edge.a;
      line.dataset.b = edge.b;
      edgeLayer.append(line);
      state.edgeEls.set(`a:${edge.a}:${edge.b}`, line);
    }

    for (const node of graph.nodes) {
      const group = document.createElementNS(SVG_NS, "g");
      group.setAttribute("class", `node is-${node.role} is-untrusted`);
      group.setAttribute("transform", `translate(${node.x.toFixed(2)} ${node.y.toFixed(2)})`);
      group.setAttribute("tabindex", "0");
      group.setAttribute("role", "button");
      group.setAttribute("aria-pressed", "false");
      group.dataset.id = node.id;

      const rootRing = document.createElementNS(SVG_NS, "circle");
      rootRing.setAttribute("class", "node-ring");
      rootRing.setAttribute("r", (radius + 4.5).toFixed(2));

      const hoverRing = document.createElementNS(SVG_NS, "circle");
      hoverRing.setAttribute("class", "node-hover-ring");
      hoverRing.setAttribute("r", (radius + 8).toFixed(2));

      const circle = document.createElementNS(SVG_NS, "circle");
      circle.setAttribute("class", "node-circle");
      circle.setAttribute("r", radius.toFixed(2));

      const label = document.createElementNS(SVG_NS, "text");
      label.setAttribute("class", "node-label");
      label.setAttribute("style", `font-size:${fontSize}px`);
      label.setAttribute("y", "0.5");
      label.textContent = node.label;

      const rootBadge = document.createElementNS(SVG_NS, "g");
      rootBadge.setAttribute("class", "root-badge");
      const badgeOffset = radius * 0.72;
      rootBadge.setAttribute("transform", `translate(${badgeOffset.toFixed(2)} ${(-badgeOffset).toFixed(2)})`);
      const badgeCircle = document.createElementNS(SVG_NS, "circle");
      badgeCircle.setAttribute("r", "7");
      const badgeStar = document.createElementNS(SVG_NS, "text");
      badgeStar.setAttribute("y", "0.5");
      badgeStar.textContent = "★";
      rootBadge.append(badgeCircle, badgeStar);

      const title = document.createElementNS(SVG_NS, "title");
      title.textContent = node.label;

      const hit = document.createElementNS(SVG_NS, "circle");
      hit.setAttribute("class", "node-hit");
      hit.setAttribute("r", (radius + 7).toFixed(2));

      group.append(rootRing, hoverRing, circle, label, rootBadge, title, hit);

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
  }

  function diffForCurrent() {
    const previous = state.previous;
    if (!previous) return null;
    const gained = [];
    const lost = [];
    for (const node of state.graph.nodes) {
      const now = state.trusted.has(node.id);
      const before = previous.trusted.has(node.id);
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

  function chipHtml(node, prefix = "", className = "") {
    const classes = ["diff-chip", className, node.role === "sybil" ? "sybil" : ""]
      .filter(Boolean)
      .join(" ");
    return `<span class="${classes}" title="${node.role === "sybil" ? "Sybil identity" : "Honest member"}">${prefix}${node.label}</span>`;
  }

  function diffChips(nodes, prefix, className) {
    if (nodes.length === 0) return "";
    const shown = nodes.slice(0, 16);
    const extra = nodes.length - shown.length;
    const chips = shown.map((node) => chipHtml(node, prefix, className)).join("");
    return chips + (extra > 0 ? `<span class="diff-chip ${className}">+${extra} more</span>` : "");
  }

  function renderInspector() {
    const graph = state.graph;
    if (!graph) {
      ui.inspector.innerHTML = "";
      return;
    }

    const focusId = activeFocus() ?? state.focus;
    const node = graph.nodeById.get(focusId);
    const mass = state.flow.get(focusId) ?? 0;
    const trusted = state.trusted.has(focusId);
    const root = state.roots.has(focusId);

    let focusHtml = "";
    if (node) {
      const badge = root
        ? `<span class="badge root">Root</span>`
        : trusted
          ? `<span class="badge trusted">Trusted</span>`
          : `<span class="badge">Below cutoff</span>`;
      let explanation;
      if (root) {
        explanation = state.roots.size === 1
          ? "This is the only root, so every restart begins here. A root is always marked trusted, even if its own mass is below the cutoff."
          : `This is one of ${state.roots.size} equal roots, so each restart weight is ${formatPercent(1 / state.roots.size, 1)}. Roots are always marked trusted.`;
      } else if (trusted) {
        explanation = `Its flow mass is at or above the ${formatPercent(state.cutoff, 2)} cutoff. Mass is an output of graph position, not a rating assigned by the root.`;
      } else {
        explanation = `Its flow mass is below the ${formatPercent(state.cutoff, 2)} cutoff. It can still receive a small amount of flow without being counted as trusted.`;
      }
      if (node.role === "sybil" && trusted && !root) {
        explanation += " This Sybil identity is trusted because attack endorsements leaked enough mass into its cluster.";
      } else if (node.role === "sybil" && !trusted && mass > 0) {
        explanation += " It receives leaked mass but not enough to pass the cutoff.";
      }

      focusHtml = `
        <section class="inspector-section">
          <span class="kicker">${state.hovered ? "Hovered node" : "Current focus"}</span>
          <div class="focus-head">
            <div class="focus-node ${node.role === "sybil" ? "sybil" : ""} ${trusted ? "" : "untrusted"}">${node.label}</div>
            <div class="focus-title">
              <h2>${roleLabel(node)}</h2>
              <p>${clusterLabel(node)} · click to ${state.multiRoot ? "toggle as root" : "make root"}</p>
            </div>
            ${badge}
          </div>
          <div class="focus-mass">
            <strong>${formatPercent(mass, 2)}</strong>
            <span>of total trust mass · cutoff ${formatPercent(state.cutoff, 2)}</span>
          </div>
          <p>${explanation}</p>
        </section>
      `;
    }

    const roots = nodeSeeds();
    const rootChips = roots.length > 0
      ? roots.map((item) => `<span class="root-chip">${item.label}</span>`).join("")
      : `<span class="empty-note">No roots selected.</span>`;

    let honestTrusted = 0;
    let trustedSybils = 0;
    let sybilMass = 0;
    for (const item of graph.nodes) {
      const isTrusted = state.trusted.has(item.id);
      if (item.role === "sybil") {
        sybilMass += state.flow.get(item.id) ?? 0;
        if (isTrusted) trustedSybils += 1;
      } else if (isTrusted) {
        honestTrusted += 1;
      }
    }

    const diff = diffForCurrent();
    let diffHtml;
    if (!diff) {
      diffHtml = `<p class="empty-note">Choose a different root to compare which nodes are trusted under each root set.</p>`;
    } else {
      const previousLabels = diff.previousRoots.map((item) => item.label);
      const previousText = previousLabels.length > 0 ? previousLabels.join(", ") : "no root";
      const gainedChips = diffChips(diff.gained, "+", "gained");
      const lostChips = diffChips(diff.lost, "−", "lost");
      if (diff.gained.length === 0 && diff.lost.length === 0) {
        diffHtml = `
          <p class="diff-copy">Compared with ${previousText}: <strong>the trusted set is unchanged</strong>. Individual flow masses can still differ.</p>
        `;
      } else {
        diffHtml = `
          <p class="diff-copy">Compared with ${previousText}: <strong>+${diff.gained.length}</strong> gained, <strong>−${diff.lost.length}</strong> lost.</p>
          <div class="diff-list">${gainedChips}${lostChips}</div>
        `;
      }
    }

    ui.inspector.innerHTML = `
      ${focusHtml}
      <section class="inspector-section">
        <span class="kicker">Root assessment</span>
        <div class="root-chips">${rootChips}</div>
        <div class="assessment-list">
          <div class="assessment-row"><span>Nodes trusted</span><strong>${state.trusted.size} / ${graph.nodes.length}</strong></div>
          <div class="assessment-row"><span>Honest trusted</span><strong>${honestTrusted} / ${graph.nodes.length - graph.sybilIds.length}</strong></div>
          <div class="assessment-row ${trustedSybils > 0 ? "warn" : ""}"><span>Sybils trusted</span><strong>${trustedSybils} / ${graph.sybilIds.length}</strong></div>
          <div class="assessment-row ${sybilMass > 0 ? "warn" : ""}"><span>Sybil mass share</span><strong>${formatPercent(sybilMass, 2)}</strong></div>
        </div>
        <p>${state.graph.attackTotal} attack endorsement${state.graph.attackTotal === 1 ? "" : "s"} in this graph. Shift-click any node to add it to the root set without leaving this assessment.</p>
      </section>
      <section class="inspector-section">
        <span class="kicker">Change from previous root set</span>
        ${diffHtml}
      </section>
    `;
  }

  function refreshAll() {
    renderStats();
    renderStatus();
    updateGraphState();
    renderInspector();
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

    const unchanged = next.size === state.roots.size && [...next].every((item) => state.roots.has(item));
    state.focus = id;
    if (unchanged) {
      renderInspector();
      return;
    }

    if (state.roots.size > 0) {
      state.previous = {
        roots: new Set(state.roots),
        trusted: new Set(state.trusted),
      };
    } else {
      state.previous = null;
    }
    state.roots = next;
    refreshTrust();
    refreshAll();
  }

  function applyCutoffFromControl() {
    const percentage = Number(ui.cutoff.value);
    state.cutoff = percentage / 100;
    ui.cutoffValue.textContent = `${percentage.toFixed(2)}%`;
  }

  function buildFromControls() {
    const settings = readSettings();
    writeSettings(settings);
    state.graph = generateGraph(settings);
    state.previous = null;
    state.hovered = null;
    const honestNodes = state.graph.nodes.filter((node) => node.role === "honest");
    const defaultRoot = honestNodes.find(
      (node) => node.cluster === state.graph.communityCount - 1,
    ) ?? honestNodes[0];
    state.roots = new Set(defaultRoot ? [defaultRoot.id] : []);
    state.focus = defaultRoot ? defaultRoot.id : null;
    state.multiRoot = ui.multi.checked;
    applyCutoffFromControl();
    refreshTrust();
    renderGraph();
    refreshAll();
  }

  ui.form.addEventListener("submit", (event) => event.preventDefault());

  for (const input of [ui.seed, ui.honest, ui.sybils, ui.attacks]) {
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

  ui.cutoff.addEventListener("input", () => {
    state.previous = null;
    applyCutoffFromControl();
    refreshTrust();
    refreshAll();
  });

  ui.multi.addEventListener("change", () => {
    state.multiRoot = ui.multi.checked;
    renderInspector();
  });

  buildFromControls();
})();

(() => {
  "use strict";

  const $ = (id) => document.getElementById(id);
  const MAX_STEP = 300;
  const TAU = Math.PI * 2;
  const intFmt = new Intl.NumberFormat("en-US");

  const DEFAULTS = {
    founders: 4,
    joinChance: 85,
    inviteChance: 75,
    defaultChance: 80,
    defaultFounders: 2,
    friendships: 10,
    churn: 30,
    revoke: 8,
    groupChance: 6,
    closedChance: 35,
    leakChance: 5,
    fofShare: 65,
    mutual: 75,
    alpha: 15,
    localPeers: 24,
    socialBoost: 4,
    sybilMult: 3,
    sybilEffort: 1,
    foolShare: 2,
  };

  const GROWTH_KEYS = new Set([
    "founders",
    "joinChance",
    "inviteChance",
    "defaultChance",
    "defaultFounders",
    "friendships",
    "churn",
    "revoke",
    "groupChance",
    "closedChance",
    "leakChance",
    "fofShare",
    "mutual",
  ]);

  const PRESETS = {
    balanced: { ...DEFAULTS },
    sealed: {
      ...DEFAULTS,
      joinChance: 75,
      groupChance: 12,
      closedChance: 92,
      leakChance: 0,
      inviteChance: 72,
      defaultChance: 72,
      fofShare: 85,
      friendships: 10,
      churn: 32,
      mutual: 82,
    },
    open: {
      ...DEFAULTS,
      groupChance: 3,
      closedChance: 0,
      leakChance: 0,
      inviteChance: 55,
      defaultChance: 65,
      fofShare: 45,
      friendships: 13,
      churn: 36,
      mutual: 62,
    },
    sybil: {
      ...DEFAULTS,
      sybilMult: 12,
      sybilEffort: 7,
      foolShare: 8,
      alpha: 8,
      localPeers: 28,
      socialBoost: 3,
    },
  };

  const PRESET_LABELS = {
    balanced: "Balanced growth",
    sealed: "Sealed communities",
    open: "Open web",
    sybil: "Sybil pressure",
    custom: "Custom mix",
  };

  const CONTROL_GROUPS = [
    {
      title: "Growth",
      controls: [
        { key: "founders", label: "Founders", min: 2, max: 8, step: 1, scope: "growth", title: "The founding set. Founders start fully mutually trusting." },
        { key: "joinChance", label: "Join chance / step", min: 0, max: 100, step: 1, unit: "%", scope: "growth", title: "Probability that at least one newcomer or group arrives this step." },
        { key: "inviteChance", label: "Invited joiners", min: 0, max: 100, step: 5, unit: "%", scope: "growth", title: "Share of non-burst arrivals that trust an existing member instead of joining alone." },
        { key: "defaultChance", label: "Keep protocol defaults", min: 0, max: 100, step: 5, unit: "%", scope: "growth", title: "Chance that a newcomer outside a closed group also trusts the hard-coded founders." },
        { key: "defaultFounders", label: "Default founders trusted", min: 0, max: 4, step: 1, scope: "growth", title: "How many founding identities a default-using newcomer trusts." },
        { key: "friendships", label: "Friend links / 10 steps", min: 0, max: 30, step: 1, scope: "growth", title: "Average number of new social trust links attempted every ten steps." },
        { key: "churn", label: "Short-lived newcomers", min: 0, max: 85, step: 5, unit: "%", scope: "growth", title: "Share of newcomers that leave after a short session." },
        { key: "revoke", label: "Later revoked links", min: 0, max: 40, step: 1, unit: "%", scope: "growth", title: "Share of new trust links that expire later." },
      ],
    },
    {
      title: "Groups",
      controls: [
        { key: "groupChance", label: "New group share of joins", min: 0, max: 40, step: 1, unit: "%", scope: "growth", title: "Share of join events that bring in a small group with its own starter." },
        { key: "closedChance", label: "New groups that are closed", min: 0, max: 100, step: 5, unit: "%", scope: "growth", title: "Closed groups trust only their own members unless their own outside-contact chance fires." },
        { key: "leakChance", label: "Closed-group outside contact", min: 0, max: 40, step: 1, unit: "%", scope: "growth", title: "Per friendship attempt by a closed-group member, the chance it reaches an outsider." },
        { key: "fofShare", label: "Friend-of-friend share", min: 0, max: 100, step: 5, unit: "%", scope: "growth", title: "Chance that a new open friendship is made through an existing contact." },
        { key: "mutual", label: "Mutual trust", min: 0, max: 100, step: 5, unit: "%", scope: "growth", title: "Chance that a new invite, group or friendship link is reciprocated." },
      ],
    },
    {
      title: "Trust scoring",
      controls: [
        { key: "alpha", label: "Pretrust weight α", min: 3, max: 50, step: 1, unit: "%", scope: "scoring", title: "EigenTrust restart weight: how strongly each iteration is pulled back to the observer's pretrust." },
        { key: "localPeers", label: "Service partners K", min: 8, max: 64, step: 1, scope: "scoring", title: "Number of service partners each honest node scores. Sybil share among partners follows population share." },
        { key: "socialBoost", label: "Social tie weight", min: 1, max: 10, step: 1, unit: "×", scope: "scoring", title: "How much more a node's explicit trust ties count than one service interaction." },
      ],
    },
    {
      title: "Sybil attack",
      controls: [
        { key: "sybilMult", label: "Sybils per honest node", min: 0, max: 20, step: 1, unit: "×", scope: "scoring", title: "Number of Sybil identities per online honest node. The cluster is drawn as one Swarm." },
        { key: "sybilEffort", label: "Service effort", min: 0.5, max: 10, step: 0.5, unit: "×", scope: "scoring", title: "How strongly Sybil service interactions register in honest local scores." },
        { key: "foolShare", label: "Honest nodes with Sybil contact", min: 0, max: 20, step: 0.5, unit: "%", scope: "scoring", title: "Share of non-founder honest nodes that have befriended a Sybil. They add direct pretrust and a social-score link to the cluster." },
      ],
    },
  ];

  const CONTROL_BY_KEY = new Map();
  for (const group of CONTROL_GROUPS) {
    for (const control of group.controls) CONTROL_BY_KEY.set(control.key, control);
  }

  const ui = {
    step: $("stat-step"),
    stepSub: $("stat-step-sub"),
    honest: $("stat-honest"),
    honestSub: $("stat-honest-sub"),
    sybils: $("stat-sybils"),
    sybilsSub: $("stat-sybils-sub"),
    share: $("stat-share"),
    shareSub: $("stat-share-sub"),
    median: $("stat-median"),
    medianSub: $("stat-median-sub"),
    controlSections: $("control-sections"),
    preset: $("preset"),
    presetNote: $("preset-note"),
    seedLabel: $("seed-label"),
    newSeed: $("new-seed"),
    stage: $("trust-stage"),
    canvas: $("trust-canvas"),
    tooltip: $("trust-tooltip"),
    viewReadout: $("view-readout"),
    viewTabs: [...document.querySelectorAll(".view-tab")],
    relayout: $("relayout"),
    play: $("play"),
    stepBack: $("step-back"),
    stepForward: $("step-forward"),
    scrubber: $("scrubber"),
    stepCounter: $("step-counter"),
    speed: $("speed"),
    ceilingBadge: $("ceiling-badge"),
    selectionCard: $("selection-card"),
    exposureShare: $("exposure-share"),
    exposureFill: $("exposure-fill"),
    exposureView: $("exposure-view"),
    metricFounders: $("metric-founders"),
    metricMedian: $("metric-median"),
    metricQ: $("metric-q"),
    metricPs: $("metric-ps"),
    boundNote: $("bound-note"),
    eventStep: $("event-step"),
    eventList: $("event-list"),
  };

  const state = {
    seed: 7,
    params: { ...DEFAULTS },
    sim: null,
    eventsByStep: new Map(),
    step: 0,
    viewMode: "founders",
    selectedId: null,
    selectedType: null,
    hover: null,
    analysis: null,
    shown: null,
    cache: new Map(),
    playing: false,
    timer: null,
    visualNodes: new Map(),
    edgeStates: new Map(),
    reducedMotion: window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false,
    pendingScrub: null,
    scrubRaf: 0,
    rebuildTimer: 0,
    scoringTimer: 0,
  };

  const view = {
    w: 0,
    h: 0,
    dpr: 1,
    regionX0: 22,
    regionX1: 400,
    centerX: 200,
    centerY: 250,
    alpha: 1,
    last: 0,
    time: 0,
    hasSybil: false,
    narrow: false,
  };

  const sybVis = {
    x: 0,
    y: 0,
    r: 30,
    alpha: 0,
    targetAlpha: 0,
    targetX: 0,
    targetY: 0,
    targetR: 30,
  };

  let ctx = null;
  let palette = null;

  // ---------- utilities ----------

  function clamp(value, min, max) {
    return Math.min(max, Math.max(min, value));
  }

  function randomSeed() {
    if (window.crypto?.getRandomValues) {
      const buffer = new Uint32Array(1);
      window.crypto.getRandomValues(buffer);
      return (buffer[0] % 9000) + 1000;
    }
    return (state.seed * 1664525 + 1013904223) % 100000;
  }

  function mulberry32(seed) {
    let a = seed | 0;
    return () => {
      a = (a + 0x6d2b79f5) | 0;
      let t = Math.imul(a ^ (a >>> 15), 1 | a);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }

  function mix32(value) {
    let x = value | 0;
    x = Math.imul(x ^ (x >>> 16), 0x7feb352d);
    x = Math.imul(x ^ (x >>> 15), 0x846ca68b);
    return (x ^ (x >>> 16)) >>> 0;
  }

  function noiseSeed(seed, step, id, salt = 0) {
    return mix32(
      (seed | 0) +
        Math.imul(step + 1, 0x9e3779b1) +
        Math.imul(id + 1, 0x85ebca6b) +
        Math.imul(salt + 1, 0xc2b2ae35),
    );
  }

  function gauss(rng) {
    return Math.sqrt(-2 * Math.log(rng() + 1e-12)) * Math.cos(TAU * rng());
  }

  function escapeHtml(value) {
    return String(value)
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;")
      .replaceAll("'", "&#039;");
  }

  function formatPct(value, digits = 1) {
    if (value > 0 && value < 0.001) return `${(value * 100).toFixed(2)}%`;
    return `${(value * 100).toFixed(digits)}%`;
  }

  function formatRatio(share) {
    if (!(share > 0)) return "0.00×";
    if (share >= 0.999) return ">999×";
    const ratio = share / (1 - share);
    if (ratio >= 100) return `${ratio.toFixed(0)}×`;
    return `${ratio.toFixed(2)}×`;
  }

  function formatRatioValue(ratio) {
    if (!Number.isFinite(ratio)) return "–";
    if (ratio >= 999) return ">999×";
    if (ratio >= 100) return `${ratio.toFixed(0)}×`;
    return `${ratio.toFixed(2)}×`;
  }

  function formatControl(control, value) {
    const decimals = control.step < 1 ? 1 : 0;
    const number = Number(value).toFixed(decimals);
    if (control.unit === "%") return `${number}%`;
    if (control.unit === "×") return `${number}×`;
    return number;
  }

  function valueFor(control, value) {
    return Number(Number(value).toFixed(control.step < 1 ? 1 : 0));
  }

  // ---------- growth simulation ----------

  function buildSimulation(seed, params) {
    const rnd = mulberry32(seed * 2654435761 + 17);
    const nodes = [];
    const edges = [];
    const events = [];
    const groups = [null];
    const everTrusted = new Set();
    let eventSeq = 0;

    const pushEvent = (step, type, text) => {
      events.push({ step, type, text, seq: eventSeq++ });
    };

    const isActive = (id, t) => {
      const node = nodes[id];
      return node != null && node.birth <= t && node.death > t;
    };

    const activeAt = (t) => {
      const ids = [];
      for (let id = 0; id < nodes.length; id++) {
        if (nodes[id].birth <= t && nodes[id].death > t) ids.push(id);
      }
      return ids;
    };

    const addOne = (src, dst, t, kind, persistent = false) => {
      if (src == null || dst == null || src === dst) return false;
      const key = `${src}>${dst}`;
      if (everTrusted.has(key)) return false;
      everTrusted.add(key);
      let off = MAX_STEP + 1;
      if (!persistent && rnd() * 100 < params.revoke) {
        off = Math.min(MAX_STEP + 1, t + 12 + Math.floor(rnd() * 140));
      }
      edges.push({ src, dst, created: t, off, kind });
      return true;
    };

    const addEdge = (src, dst, t, kind, mutualChance = 0, persistent = false) => {
      if (src == null || dst == null || src === dst) return false;
      const added = addOne(src, dst, t, kind, persistent);
      if (!added) return false;
      if (mutualChance > 0 && rnd() * 100 < mutualChance) addOne(dst, src, t, kind, persistent);
      return true;
    };

    const pickWeighted = (ids) => {
      if (!ids.length) return null;
      let total = 0;
      for (const id of ids) total += nodes[id].activity;
      let r = rnd() * total;
      for (const id of ids) {
        r -= nodes[id].activity;
        if (r <= 0) return id;
      }
      return ids[ids.length - 1];
    };

    const randomFrom = (ids) => (ids.length ? ids[Math.floor(rnd() * ids.length)] : null);

    const isClosedNode = (id) => {
      const group = nodes[id].group;
      return group > 0 && groups[group]?.closed;
    };

    const isOpenNode = (id) => !isClosedNode(id);

    const makeNode = (t, kind, groupId, parent = null) => {
      const founder = kind === "founder";
      const shortLived = !founder && rnd() * 100 < params.churn;
      let life;
      if (founder) life = MAX_STEP + 1000;
      else if (shortLived) life = 4 + Math.floor(4 + 16 * Math.pow(rnd(), 1.6));
      else life = 80 + Math.floor(180 * Math.pow(rnd(), 1.1));

      const id = nodes.length;
      const death = founder ? MAX_STEP + 1 : Math.min(MAX_STEP + 1, t + life);
      const label = founder ? `F${id + 1}` : `N${String(id + 1).padStart(3, "0")}`;
      const node = {
        id,
        label,
        kind,
        group: groupId,
        parent,
        birth: t,
        death,
        activity: Math.exp(0.85 * gauss(rnd)),
        quality: 0.55 + 0.45 * Math.pow(rnd(), 0.3),
        prone: rnd() * 100,
      };
      nodes.push(node);
      if (!founder && death <= MAX_STEP) {
        pushEvent(death, "leave", `${label} went offline`);
      }
      return id;
    };

    const defaultsFor = (id, t) => {
      const count = Math.min(params.defaultFounders, params.founders);
      if (count <= 0) return null;
      const pool = Array.from({ length: params.founders }, (_, i) => i);
      const chosen = [];
      for (let i = 0; i < count && pool.length; i++) {
        chosen.push(pool.splice(Math.floor(rnd() * pool.length), 1)[0]);
      }
      let first = null;
      for (const founderId of chosen) {
        if (first == null) first = founderId;
        addOne(id, founderId, t, "default");
      }
      return first;
    };

    const activeNeighbors = (id, t) => {
      const found = new Set();
      for (const edge of edges) {
        if (edge.created > t || edge.off <= t) continue;
        if (edge.src === id && isActive(edge.dst, t)) found.add(edge.dst);
        else if (edge.dst === id && isActive(edge.src, t)) found.add(edge.src);
      }
      return [...found];
    };

    // Founders.
    for (let i = 0; i < params.founders; i++) makeNode(0, "founder", 0, null);
    for (let i = 0; i < params.founders; i++) {
      for (let j = 0; j < params.founders; j++) {
        if (i !== j) addOne(i, j, 0, "founder", true);
      }
    }
    pushEvent(0, "founder", `${params.founders} founders start mutually trusting`);

    for (let t = 1; t <= MAX_STEP; t++) {
      if (rnd() * 100 < params.joinChance) {
        const active = activeAt(t);

        if (rnd() * 100 < params.groupChance) {
          const closed = rnd() * 100 < params.closedChance;
          const groupId = groups.length;
          const group = { id: groupId, closed, created: t, starter: null, members: [] };
          groups.push(group);

          const starter = makeNode(t, closed ? "closed" : "hub", groupId, null);
          group.starter = starter;
          group.members.push(starter);

          if (!closed) {
            if (rnd() * 100 < params.defaultChance) {
              nodes[starter].parent = defaultsFor(starter, t);
            } else {
              const pool = active.filter((id) => isOpenNode(id));
              const anchor = pickWeighted(pool);
              if (anchor != null) {
                addEdge(starter, anchor, t, "group-anchor", 0);
                nodes[starter].parent = anchor;
              }
            }
          }

          const memberIds = [starter];
          const count = 3 + Math.floor(rnd() * 6);
          for (let i = 0; i < count; i++) {
            const liveMembers = memberIds.filter((id) => isActive(id, t));
            const parent = randomFrom(liveMembers) ?? starter;
            const id = makeNode(t, closed ? "closed" : "invited", groupId, parent);
            addEdge(id, parent, t, "group", params.mutual);
            const others = memberIds.filter((other) => other !== id && isActive(other, t));
            for (let j = 0; j < 2 && others.length; j++) {
              const target = others[Math.floor(rnd() * others.length)];
              addEdge(id, target, t, "group", params.mutual);
            }
            memberIds.push(id);
            group.members.push(id);
          }

          pushEvent(
            t,
            "group",
            `${closed ? "Closed group" : "Group hub"} ${groupId} formed with ${count + 1} nodes`,
          );
        } else if (active.length > params.founders && rnd() * 100 < params.inviteChance) {
          const inviter = pickWeighted(active);
          const inviterGroupId = nodes[inviter].group;
          const inviterGroup = groups[inviterGroupId];

          if (inviterGroup?.closed) {
            const id = makeNode(t, "closed", inviterGroupId, inviter);
            addEdge(id, inviter, t, "invite", params.mutual);
            const pool = active.filter(
              (other) => other !== inviter && nodes[other].group === inviterGroupId && isActive(other, t),
            );
            for (let j = 0; j < 2 && pool.length; j++) {
              const target = pool[Math.floor(rnd() * pool.length)];
              addEdge(id, target, t, "group", params.mutual);
            }
            inviterGroup.members.push(id);
            pushEvent(t, "join", `${nodes[id].label} joined closed group ${inviterGroupId} via ${nodes[inviter].label}`);
          } else {
            const id = makeNode(t, "invited", inviterGroupId, inviter);
            addEdge(id, inviter, t, "invite", params.mutual);
            if (inviterGroupId > 0) {
              const pool = active.filter(
                (other) =>
                  other !== inviter &&
                  nodes[other].group === inviterGroupId &&
                  isActive(other, t) &&
                  !groups[inviterGroupId].closed,
              );
              if (pool.length) {
                const target = pool[Math.floor(rnd() * pool.length)];
                addEdge(id, target, t, "group", params.mutual);
              }
            }
            if (rnd() * 100 < params.defaultChance) {
              nodes[id].parent = defaultsFor(id, t) ?? inviter;
            }
            pushEvent(t, "join", `${nodes[id].label} was invited by ${nodes[inviter].label}`);
          }
        } else {
          const id = makeNode(t, "solo", 0, null);
          if (rnd() * 100 < params.defaultChance) {
            nodes[id].parent = defaultsFor(id, t);
            const sponsor = nodes[id].parent != null ? nodes[nodes[id].parent].label : "protocol defaults";
            pushEvent(t, "join", `${nodes[id].label} joined trusting ${sponsor}`);
          } else {
            const pool = active.filter((other) => isOpenNode(other));
            const anchor = pickWeighted(pool);
            if (anchor != null) {
              addEdge(id, anchor, t, "solo", 0);
              nodes[id].parent = anchor;
              pushEvent(t, "join", `${nodes[id].label} overrode defaults and trusted ${nodes[anchor].label}`);
            } else {
              pushEvent(t, "join", `${nodes[id].label} joined with no trust links`);
            }
          }
        }
      }

      const friendCount = Math.floor(params.friendships / 10 + rnd());
      for (let f = 0; f < friendCount; f++) {
        const active = activeAt(t);
        const a = pickWeighted(active);
        if (a == null) continue;
        const groupId = nodes[a].group;
        const closed = groupId > 0 && groups[groupId].closed;
        let b = null;
        let kind = "friend";
        let viaFof = false;

        if (closed) {
          if (rnd() * 100 < params.leakChance) {
            const pool = active.filter((other) => other !== a && isOpenNode(other));
            const outsider = pickWeighted(pool);
            if (outsider != null) {
              b = outsider;
              kind = "leak";
            }
          }
          if (b == null) {
            const pool = active.filter((other) => other !== a && nodes[other].group === groupId);
            b = pickWeighted(pool);
          }
        } else {
          if (rnd() * 100 < params.fofShare) {
            const neighbors = activeNeighbors(a, t);
            if (neighbors.length) {
              const middle = neighbors[Math.floor(rnd() * neighbors.length)];
              const seconds = activeNeighbors(middle, t).filter(
                (other) => other !== a && isOpenNode(other),
              );
              if (seconds.length) {
                b = seconds[Math.floor(rnd() * seconds.length)];
                viaFof = true;
              }
            }
          }
          if (b == null) {
            const pool = active.filter((other) => other !== a && isOpenNode(other));
            b = pickWeighted(pool);
          }
        }

        if (b == null) continue;
        const linked = addEdge(a, b, t, kind, params.mutual);
        if (!linked) continue;
        if (kind === "leak") {
          pushEvent(t, "leak", `${nodes[a].label} made outside contact with ${nodes[b].label}`);
        } else if (viaFof) {
          pushEvent(t, "friend", `${nodes[a].label} linked to ${nodes[b].label} via a shared contact`);
        } else {
          pushEvent(t, "friend", `${nodes[a].label} and ${nodes[b].label} linked`);
        }
      }
    }

    events.sort((a, b) => a.step - b.step || a.seq - b.seq);
    return { seed, params: { ...params }, nodes, edges, groups, events, maxStep: MAX_STEP };
  }

  // ---------- EigenTrust analysis ----------

  function worldAt(sim, t) {
    const active = sim.nodes.filter((node) => node.birth <= t && node.death > t);
    const activeIds = new Set(active.map((node) => node.id));
    const edges = sim.edges.filter(
      (edge) =>
        edge.created <= t &&
        edge.off > t &&
        activeIds.has(edge.src) &&
        activeIds.has(edge.dst),
    );
    const localOf = new Map(active.map((node, local) => [node.id, local]));
    return { active, edges, localOf, n: active.length, time: t };
  }

  function solveTrust(rows, pretrust, alpha) {
    const n = rows.length - 1;
    const iterations = Math.max(8, Math.ceil(Math.log(0.002) / Math.log(1 - alpha)));
    let trust = Float64Array.from(pretrust);
    for (let k = 0; k < iterations; k++) {
      const next = new Float64Array(n + 1);
      let lost = 0;
      for (let u = 0; u <= n; u++) {
        const [targets, weights] = rows[u];
        if (!targets.length) {
          lost += trust[u];
          continue;
        }
        const mass = (1 - alpha) * trust[u];
        for (let i = 0; i < targets.length; i++) next[targets[i]] += mass * weights[i];
      }
      const restart = alpha + (1 - alpha) * lost;
      for (let u = 0; u <= n; u++) next[u] += restart * pretrust[u];
      trust = next;
    }
    return trust;
  }

  function makePretrust(support, n, founderLocals) {
    const pretrust = new Float64Array(n + 1);
    const unique = [...new Set(support)].filter((v) => v >= 0 && v <= n);
    const use = unique.length ? unique : founderLocals;
    const weight = 1 / Math.max(1, use.length);
    for (const v of use) pretrust[v] = weight;
    return pretrust;
  }

  function boundaryShare(trust, sybilWeight, n) {
    let honestMass = 0;
    let flow = 0;
    for (let u = 0; u < n; u++) {
      honestMass += trust[u];
      flow += trust[u] * sybilWeight[u];
    }
    return honestMass > 0 ? flow / honestMass : 0;
  }

  function analyzeStep(sim, t, params) {
    const key = [
      t,
      params.alpha,
      params.localPeers,
      params.socialBoost,
      params.sybilMult,
      params.sybilEffort,
      params.foolShare,
      state.seed,
    ].join("|");
    const hit = state.cache.get(key);
    if (hit) return hit;

    const world = worldAt(sim, t);
    const { active, edges, localOf, n } = world;
    const alpha = params.alpha / 100;
    const founderLocals = [];
    for (let u = 0; u < n; u++) if (active[u].kind === "founder") founderLocals.push(u);

    const mult = Math.max(0, Math.round(params.sybilMult));
    const sybilExists = mult > 0;
    const sybilCount = Math.round(mult * n);
    const populationShare = sybilExists ? mult / (mult + 1) : 0;

    const outLocal = Array.from({ length: n }, () => []);
    for (const edge of edges) {
      const u = localOf.get(edge.src);
      const v = localOf.get(edge.dst);
      if (u != null && v != null) outLocal[u].push(v);
    }

    const fooled = new Set();
    const fooledGlobal = new Set();
    if (sybilExists && params.foolShare > 0) {
      for (let u = 0; u < n; u++) {
        if (active[u].kind !== "founder" && active[u].prone < params.foolShare) {
          fooled.add(u);
          fooledGlobal.add(active[u].id);
        }
      }
    }

    const rows = new Array(n + 1);
    const sybilWeight = new Float64Array(n);

    for (let u = 0; u < n; u++) {
      const rng = mulberry32(noiseSeed(state.seed, t, active[u].id, 11));
      const scoreMap = new Map();

      const addScore = (target, boost) => {
        const sybil = target === n;
        if (sybil && !sybilExists) return;
        const node = sybil ? null : active[target];
        const quality = sybil ? 0.97 : node.quality;
        const volume = (sybil ? params.sybilEffort : node.activity) * boost;
        const raw =
          volume *
          Math.exp(1.1 * gauss(rng)) *
          Math.max(0, 2 * (quality + 0.1 * gauss(rng)) - 1);
        if (raw > 0) scoreMap.set(target, (scoreMap.get(target) || 0) + raw);
      };

      for (let i = 0; i < params.localPeers; i++) {
        if (sybilExists && rng() < populationShare) addScore(n, 1);
        else addScore(Math.floor(rng() * n), 1);
      }

      for (const v of new Set(outLocal[u])) {
        if (v !== u) addScore(v, params.socialBoost);
      }
      if (fooled.has(u) && sybilExists) addScore(n, params.socialBoost);
      scoreMap.delete(u);

      let total = 0;
      for (const value of scoreMap.values()) total += value;
      if (total > 0) {
        const targets = [];
        const weights = [];
        for (const [target, value] of scoreMap) {
          targets.push(target);
          weights.push(value / total);
          if (target === n) sybilWeight[u] = value / total;
        }
        rows[u] = [targets, weights];
      } else {
        rows[u] = [[], []];
      }
    }
    rows[n] = [[n], [1]];

    const foundersPretrust = makePretrust(founderLocals, n, founderLocals);
    const founders = solveTrust(rows, foundersPretrust, alpha);
    const q = boundaryShare(founders, sybilWeight, n);

    const boundary = [];
    for (let u = 0; u < n; u++) {
      if (sybilWeight[u] > 0.015 && founders[u] > 0) {
        boundary.push({
          globalId: active[u].id,
          local: u,
          weight: sybilWeight[u],
          contribution: founders[u] * sybilWeight[u],
        });
      }
    }
    boundary.sort((a, b) => b.contribution - a.contribution);

    // Observer views. The sample is deterministic for a given seed and step.
    const sampleRng = mulberry32(noiseSeed(state.seed, t, 0, 29));
    const samplePool = Array.from({ length: n }, (_, i) => i);
    const sampleCount = Math.min(11, n);
    for (let i = 0; i < sampleCount; i++) {
      const j = i + Math.floor(sampleRng() * (n - i));
      [samplePool[i], samplePool[j]] = [samplePool[j], samplePool[i]];
    }
    const sample = samplePool.slice(0, sampleCount);
    const observers = sample.map((u) => {
      if (active[u].kind === "founder") return { local: u, vector: founders, share: founders[n], pS: 0 };
      const support = [...outLocal[u]];
      if (fooled.has(u) && sybilExists) support.push(n);
      const pretrust = makePretrust(support, n, founderLocals);
      const vector = solveTrust(rows, pretrust, alpha);
      return { local: u, vector, share: vector[n], pS: pretrust[n] };
    });
    observers.sort((a, b) => a.share - b.share);
    const medianObserver = observers[Math.floor((observers.length - 1) / 2)];

    const viewCache = new Map();
    viewCache.set(medianObserver.local, medianObserver);

    const viewFor = (globalId) => {
      const local = localOf.get(globalId);
      if (local == null) return null;
      if (active[local].kind === "founder") return { vector: founders, pS: 0, local, q };
      if (viewCache.has(local)) {
        const cached = viewCache.get(local);
        return { ...cached, q: boundaryShare(cached.vector, sybilWeight, n) };
      }
      const support = [...outLocal[local]];
      if (fooled.has(local) && sybilExists) support.push(n);
      const pretrust = makePretrust(support, n, founderLocals);
      const vector = solveTrust(rows, pretrust, alpha);
      const result = { vector, pS: pretrust[n], share: vector[n], local };
      viewCache.set(local, result);
      return { ...result, q: boundaryShare(vector, sybilWeight, n) };
    };

    const result = {
      world,
      rows,
      sybilWeight,
      founders,
      q,
      alpha,
      ceiling: (1 - alpha) / alpha,
      founderShare: founders[n],
      medianShare: medianObserver.share,
      medianVector: medianObserver.vector,
      medianPS: medianObserver.pS,
      medianQ: boundaryShare(medianObserver.vector, sybilWeight, n),
      medianCount: observers.length,
      medianLocal: medianObserver.local,
      sybilExists,
      sybilCount,
      mult,
      populationShare,
      fooled,
      fooledGlobal,
      fooledCount: fooled.size,
      boundary,
      viewFor,
    };

    state.cache.set(key, result);
    if (state.cache.size > 60) {
      const oldest = state.cache.keys().next().value;
      state.cache.delete(oldest);
    }
    return result;
  }

  // ---------- controls ----------

  function renderControls() {
    ui.controlSections.innerHTML = CONTROL_GROUPS.map(
      (group) => `
        <details open>
          <summary>${group.title}</summary>
          <div class="control-list">
            ${group.controls
              .map(
                (control) => `
                  <label class="range-control" title="${escapeHtml(control.title)}">
                    <span class="range-head">
                      <span class="range-title">${escapeHtml(control.label)}</span>
                      <output for="ctl-${control.key}"></output>
                    </span>
                    <input id="ctl-${control.key}" data-key="${control.key}" type="range"
                      min="${control.min}" max="${control.max}" step="${control.step}" value="${state.params[control.key]}">
                  </label>`,
              )
              .join("")}
          </div>
        </details>`,
    ).join("");

    for (const input of ui.controlSections.querySelectorAll("input[data-key]")) {
      input.addEventListener("input", () => {
        const key = input.dataset.key;
        const control = CONTROL_BY_KEY.get(key);
        state.params[key] = valueFor(control, input.value);
        syncControlOutputs();
        markCustomPreset();
        handleParamChange(key);
      });
    }
    syncControlOutputs();
  }

  function syncControlOutputs() {
    for (const control of CONTROL_BY_KEY.values()) {
      const input = $(`ctl-${control.key}`);
      const output = input?.closest(".range-control")?.querySelector("output");
      const value = state.params[control.key];
      if (input) input.value = String(value);
      if (output) output.textContent = formatControl(control, value);
    }
    ui.seedLabel.textContent = String(state.seed);
  }

  function markCustomPreset() {
    ui.preset.value = "custom";
    ui.presetNote.textContent = PRESET_LABELS.custom;
  }

  function applyPreset(name, { autoplay = true } = {}) {
    state.params = { ...(PRESETS[name] ?? DEFAULTS) };
    ui.preset.value = name;
    ui.presetNote.textContent = PRESET_LABELS[name] ?? PRESET_LABELS.custom;
    syncControlOutputs();
    clearTimeout(state.rebuildTimer);
    clearTimeout(state.scoringTimer);
    rebuildSimulation({ autoplay });
  }

  function handleParamChange(key) {
    if (GROWTH_KEYS.has(key)) {
      clearTimeout(state.rebuildTimer);
      state.rebuildTimer = setTimeout(() => {
        rebuildSimulation({ autoplay: true });
      }, 140);
    } else {
      clearTimeout(state.scoringTimer);
      state.scoringTimer = setTimeout(() => {
        state.cache.clear();
        applyStep(state.step, { reheat: false });
      }, 45);
    }
  }

  // ---------- step + panels ----------

  function rebuildSimulation({ autoplay = false } = {}) {
    const shouldPlay = autoplay || state.playing;
    stopPlayback();
    state.sim = buildSimulation(state.seed, state.params);
    state.cache.clear();
    state.eventsByStep = new Map();
    for (const event of state.sim.events) {
      if (!state.eventsByStep.has(event.step)) state.eventsByStep.set(event.step, []);
      state.eventsByStep.get(event.step).push(event);
    }
    state.visualNodes.clear();
    state.edgeStates.clear();
    state.selectedId = null;
    state.selectedType = null;
    state.hover = null;
    hideTooltip();
    state.viewMode = "founders";
    state.step = 0;
    ui.scrubber.max = String(MAX_STEP);
    sybVis.alpha = 0;
    sybVis.r = 24;
    applyStep(0, { reheat: true });
    if (shouldPlay && !state.reducedMotion) startPlayback();
    else updateTimelineUI();
  }

  function canUseSelectedView(analysis = state.analysis) {
    return (
      state.selectedType === "node" &&
      state.selectedId != null &&
      analysis?.world.localOf.has(state.selectedId) === true
    );
  }

  function shownFor(analysis) {
    if (state.viewMode === "median") {
      return {
        vector: analysis.medianVector,
        pS: analysis.medianPS,
        q: analysis.medianQ,
        label: "Median observer",
        pill: "Median",
      };
    }
    if (state.viewMode === "selected" && canUseSelectedView(analysis)) {
      const result = analysis.viewFor(state.selectedId);
      if (result) {
        return {
          vector: result.vector,
          pS: result.pS,
          q: result.q,
          label: `${state.sim.nodes[state.selectedId].label}’s view`,
          pill: state.sim.nodes[state.selectedId].label,
        };
      }
    }
    return {
      vector: analysis.founders,
      pS: 0,
      q: analysis.q,
      label: "Founders’ view",
      pill: "Founders",
    };
  }

  function applyStep(step, { reheat = false, fromScrub = false } = {}) {
    if (!state.sim) return;
    const nextStep = clamp(Math.round(step), 0, MAX_STEP);
    state.step = nextStep;
    const analysis = analyzeStep(state.sim, nextStep, state.params);
    state.analysis = analysis;

    if (state.viewMode === "selected" && !canUseSelectedView(analysis)) {
      state.viewMode = "founders";
    }
    if (state.selectedType === "sybil" && (!analysis.sybilExists || state.viewMode === "selected")) {
      if (!analysis.sybilExists) state.selectedType = null;
      state.viewMode = "founders";
    }

    const shown = shownFor(analysis);
    state.shown = shown;

    updateGeometry();
    syncGraphTargets(analysis, shown);
    if (reheat) view.alpha = 1;

    renderPanels(analysis, shown);
    updateTimelineUI();
    if (fromScrub) ui.scrubber.value = String(nextStep);
  }

  function updateGeometry() {
    const w = view.w;
    const h = view.h;
    if (!w || !h) return;
    const hasSybil = state.params.sybilMult > 0;
    const narrow = w < 620;
    view.hasSybil = hasSybil;
    view.narrow = narrow;
    view.regionX0 = 20;
    view.regionX1 = hasSybil && !narrow ? w * 0.715 : w - 20;
    view.centerX = (view.regionX0 + view.regionX1) / 2;
    view.centerY = narrow && hasSybil ? h * 0.46 : h * 0.5;

    sybVis.targetAlpha = hasSybil ? 1 : 0;
    sybVis.targetX = hasSybil ? (narrow ? w - 54 : w * 0.855) : w + 80;
    sybVis.targetY = hasSybil ? (narrow ? h - 66 : h * 0.5) : h * 0.5;
    const count = state.analysis?.sybilCount ?? 0;
    const rawRadius = 20 + 10 * Math.log10(count + 1);
    sybVis.targetR = hasSybil ? clamp(rawRadius, 24, narrow ? 38 : 60) : 24;
    if (sybVis.alpha < 0.02) {
      sybVis.x = sybVis.targetX;
      sybVis.y = sybVis.targetY;
      sybVis.r = sybVis.targetR;
    }
  }

  function renderPanels(analysis, shown) {
    const n = analysis.world.n;
    const ceiling = analysis.ceiling;
    const sybilShare = shown.vector[n] ?? 0;

    ui.step.textContent = String(state.step);
    ui.stepSub.textContent = `of ${MAX_STEP}`;
    ui.honest.textContent = intFmt.format(n);
    ui.honestSub.textContent = `${analysis.fooledCount} with Sybil contact`;
    ui.sybils.textContent = intFmt.format(analysis.sybilCount);
    ui.sybilsSub.textContent = `${analysis.mult}× honest count`;
    ui.share.textContent = formatPct(analysis.founderShare);
    ui.shareSub.textContent = `${formatRatio(analysis.founderShare)} honest · ceiling ${formatRatioValue(ceiling)}`;
    ui.median.textContent = formatPct(analysis.medianShare);
    ui.medianSub.textContent = `${formatRatio(analysis.medianShare)} honest · ${analysis.medianCount} sampled`;

    ui.ceilingBadge.textContent = `Ceiling ${formatRatioValue(ceiling)}`;
    ui.ceilingBadge.title = `Honest-only pretrust ceiling (1 − α) / α at α = ${(analysis.alpha * 100).toFixed(0)}%`;

    ui.exposureShare.textContent = formatPct(sybilShare);
    ui.exposureFill.style.width = `${clamp(sybilShare * 100, 0, 100)}%`;
    ui.exposureView.textContent = shown.pill;
    ui.metricFounders.textContent = formatRatio(analysis.founderShare);
    ui.metricMedian.textContent = formatRatio(analysis.medianShare);
    ui.metricQ.textContent = formatPct(shown.q);
    ui.metricPs.textContent = formatPct(shown.pS);

    if (shown.pS > 0) {
      ui.boundNote.textContent =
        `This view pretrusts the Sybil cluster directly (pS = ${formatPct(shown.pS)}), so the ` +
        `honest-only ceiling does not apply. Its Sybil ratio is ${formatRatio(sybilShare)}.`;
    } else {
      ui.boundNote.textContent =
        `This view pretrusts no Sybil. Ratio ≤ (1−α)/α × q = ${ceil(ceiling)} × ${shown.q.toFixed(2)} = ` +
        `${formatRatioValue(ceiling * shown.q)}; observed ${formatRatio(sybilShare)}.`;
    }

    renderSelection(analysis, shown);
    renderEvents();
    updateViewTabs();
  }

  function ceil(value) {
    return value >= 100 ? value.toFixed(0) : value.toFixed(2);
  }

  function renderSelection(analysis, shown) {
    const world = analysis.world;

    if (state.selectedType === "sybil") {
      const n = world.n;
      const share = shown.vector[n] ?? 0;
      const rank = rankOf(shown.vector, n, share);
      ui.selectionCard.classList.add("has-selection");
      ui.selectionCard.innerHTML = `
        <div class="selection-head">
          <span class="node-badge">Σ</span>
          <span class="role-tag sybil">Sybil cluster</span>
          <button type="button" class="selection-clear" data-action="clear" aria-label="Clear selection">×</button>
        </div>
        <div class="selection-trust">
          <span class="trust-value">${formatPct(share)}</span>
          <span class="trust-rank">#${rank} of ${n + 1}<br>${formatRatio(share)} honest trust</span>
        </div>
        <dl class="selection-grid">
          <div><dt>Identities</dt><dd>${intFmt.format(analysis.sybilCount)}</dd></div>
          <div><dt>Per honest node</dt><dd>${analysis.mult}×</dd></div>
          <div><dt>Boundary q</dt><dd>${formatPct(shown.q)}</dd></div>
          <div><dt>Direct contacts</dt><dd>${analysis.fooledCount} honest nodes</dd></div>
        </dl>
        <p class="selection-note">The cluster is internally self-trusting. Mass enters only through honest local scores or direct pretrust from a node with a Sybil contact.</p>`;
      return;
    }

    if (state.selectedType !== "node" || state.selectedId == null) {
      ui.selectionCard.classList.remove("has-selection");
      ui.selectionCard.innerHTML = `
        <div class="selection-empty">
          <strong>Select a node</strong>
          Click any circle to inspect its trust share, group, contacts and view. The Sybil cluster is clickable too.
        </div>`;
      return;
    }

    const node = state.sim.nodes[state.selectedId];
    if (!node) return;
    const local = world.localOf.get(node.id);
    const active = local != null;
    const role = roleInfo(node.kind);
    const share = active ? shown.vector[local] ?? 0 : 0;
    const rank = active ? rankOf(shown.vector, local, share) : 0;
    const outgoing = world.edges.filter((edge) => edge.src === node.id).length;
    const incoming = world.edges.filter((edge) => edge.dst === node.id).length;
    const group = node.group > 0 ? state.sim.groups[node.group] : null;
    const groupMembers = group
      ? group.members.filter((id) => world.localOf.has(id)).length
      : 0;
    const hasContact = active && analysis.fooledGlobal.has(node.id);
    const pS = active ? analysis.viewFor(node.id)?.pS ?? 0 : 0;
    const parent = node.parent != null ? state.sim.nodes[node.parent] : null;
    const status = active ? `online · step ${state.step}` : `left at step ${node.death}`;
    const groupText = group
      ? `${group.closed ? "Closed" : "Open"} group ${group.id} · ${groupMembers} online`
      : "No group";

    ui.selectionCard.classList.add("has-selection");
    ui.selectionCard.innerHTML = `
      <div class="selection-head">
        <span class="node-badge">${escapeHtml(node.label)}</span>
        <span class="role-tag ${escapeHtml(node.kind)}">${escapeHtml(role.name)}</span>
        ${hasContact ? '<span class="role-tag prone">Sybil contact</span>' : ""}
        <button type="button" class="selection-clear" data-action="clear" aria-label="Clear selection">×</button>
      </div>
      <div class="selection-trust">
        ${
          active
            ? `<span class="trust-value">${formatPct(share)}</span>
               <span class="trust-rank">#${rank} of ${world.n + 1}<br>${formatRatio(share)} honest trust</span>`
            : `<span class="trust-value">offline</span><span class="trust-rank">not in current graph</span>`
        }
      </div>
      <dl class="selection-grid">
        <div><dt>Joined</dt><dd>step ${node.birth}</dd></div>
        <div><dt>Status</dt><dd>${status}</dd></div>
        <div><dt>Group</dt><dd>${groupText}</dd></div>
        <div><dt>Sponsor</dt><dd>${parent ? escapeHtml(parent.label) : "—"}</dd></div>
        <div><dt>Trust out / in</dt><dd>${active ? `${outgoing} / ${incoming}` : "—"}</dd></div>
        <div><dt>Direct Sybil pS</dt><dd>${active ? formatPct(pS) : "—"}</dd></div>
      </dl>
      ${
        hasContact
          ? '<p class="selection-note">This node has a Sybil contact: it adds a local-score edge and direct pretrust to the cluster, which is exactly how the honest-only bound gets broken.</p>'
          : ""
      }
      <div class="selection-actions">
        <button type="button" class="mini-btn ${state.viewMode === "selected" ? "is-active" : ""}" data-action="use-view" ${active ? "" : "disabled"}>
          ${state.viewMode === "selected" ? "Showing this view" : "Size graph by this view"}
        </button>
      </div>`;
  }

  function rankOf(vector, local, share) {
    let rank = 1;
    for (let i = 0; i < vector.length; i++) {
      if (i !== local && vector[i] > share) rank++;
    }
    return rank;
  }

  function roleInfo(kind) {
    switch (kind) {
      case "founder":
        return { name: "Founder", colorVar: "--blue", fill: "rgba(45, 95, 139, 0.13)" };
      case "invited":
        return { name: "Invited", colorVar: "--green", fill: "rgba(47, 125, 79, 0.11)" };
      case "hub":
        return { name: "Group starter", colorVar: "--violet", fill: "rgba(104, 74, 161, 0.13)" };
      case "closed":
        return { name: "Closed group", colorVar: "--pink", fill: "rgba(189, 61, 103, 0.11)" };
      default:
        return { name: "Joined alone", colorVar: "--faint", fill: "rgba(116, 113, 104, 0.1)" };
    }
  }

  function renderEvents() {
    ui.eventStep.textContent = `step ${state.step}`;
    const events = [];
    for (let step = state.step; step >= Math.max(0, state.step - 3) && events.length < 8; step--) {
      const list = state.eventsByStep.get(step) ?? [];
      for (let i = list.length - 1; i >= 0 && events.length < 8; i--) events.push(list[i]);
    }
    if (!events.length) {
      ui.eventList.innerHTML = '<li class="empty-events">No events in this window. Move the timeline or press Play.</li>';
      return;
    }
    ui.eventList.innerHTML = events
      .map(
        (event) => `
          <li>
            <span class="event-time">t${event.step}</span>
            <i class="event-bullet ${escapeHtml(event.type)}" aria-hidden="true"></i>
            <span class="event-text">${escapeHtml(event.text)}</span>
          </li>`,
      )
      .join("");
  }

  function updateViewTabs() {
    const selectedAvailable = canUseSelectedView();
    for (const tab of ui.viewTabs) {
      const mode = tab.dataset.view;
      const active = mode === state.viewMode;
      tab.classList.toggle("is-active", active);
      tab.setAttribute("aria-pressed", String(active));
      tab.disabled = mode === "selected" && !selectedAvailable;
    }
    ui.viewReadout.textContent = state.shown?.label ?? "Founders’ view";
  }

  // ---------- graph visuals ----------

  function radiusTarget(share, analysis) {
    const densityScale = clamp(Math.sqrt(135 / Math.max(45, analysis.world.n)), 0.62, 1.06);
    return clamp((4 + 78 * Math.sqrt(Math.max(0, share))) * densityScale, 3.6, 34 * densityScale);
  }

  function ensureVisualNode(globalId, local, analysis, shown, now) {
    let visual = state.visualNodes.get(globalId);
    if (!visual) {
      const node = state.sim.nodes[globalId];
      const parentVisual = node.parent != null ? state.visualNodes.get(node.parent) : null;
      const angle = (globalId * 2.39996 + state.seed * 0.37) % TAU;
      const parentAlive = parentVisual && parentVisual.alpha > 0.08;
      const baseX = parentAlive ? parentVisual.x : view.centerX + Math.cos(angle * 3.1) * Math.min(70, view.w * 0.08);
      const baseY = parentAlive ? parentVisual.y : view.centerY + Math.sin(angle * 3.1) * Math.min(55, view.h * 0.08);
      const distance = parentAlive ? 20 + ((globalId * 13) % 13) : 10 + ((globalId * 29) % 48);
      visual = {
        id: globalId,
        x: baseX + Math.cos(angle) * distance,
        y: baseY + Math.sin(angle) * distance,
        vx: 0,
        vy: 0,
        r: 0.8,
        rTarget: 6,
        alpha: 0,
        targetAlpha: 1,
        bornAt: now,
        phase: angle,
      };
      state.visualNodes.set(globalId, visual);
    }
    visual.targetAlpha = 1;
    const share = local != null ? shown.vector[local] ?? 0 : 0;
    visual.rTarget = radiusTarget(share, analysis);
    return visual;
  }

  function syncGraphTargets(analysis, shown) {
    const now = performance.now();
    for (const visual of state.visualNodes.values()) visual.targetAlpha = 0;
    for (const [globalId, local] of analysis.world.localOf) {
      ensureVisualNode(globalId, local, analysis, shown, now);
    }

    const targets = new Map();
    for (const edge of analysis.world.edges) {
      const a = Math.min(edge.src, edge.dst);
      const b = Math.max(edge.src, edge.dst);
      const key = `${a}|${b}`;
      let target = targets.get(key);
      if (!target) {
        target = { a, b, ab: false, ba: false, abLeak: false, baLeak: false };
        targets.set(key, target);
      }
      if (edge.src === a) {
        target.ab = true;
        if (edge.kind === "leak") target.abLeak = true;
      } else {
        target.ba = true;
        if (edge.kind === "leak") target.baLeak = true;
      }
    }

    for (const edge of state.edgeStates.values()) edge.target = 0;
    for (const [key, target] of targets) {
      let visual = state.edgeStates.get(key);
      if (!visual) {
        visual = {
          a: target.a,
          b: target.b,
          alpha: 0,
          target: 1,
          ab: target.ab,
          ba: target.ba,
          abLeak: target.abLeak,
          baLeak: target.baLeak,
        };
        state.edgeStates.set(key, visual);
      }
      visual.target = 1;
      visual.ab = target.ab;
      visual.ba = target.ba;
      visual.abLeak = target.abLeak;
      visual.baLeak = target.baLeak;
    }
  }

  function scatterActiveNodes() {
    const active = state.analysis?.world;
    if (!active) return;
    let ordinal = 0;
    const radius = Math.min(view.regionX1 - view.regionX0, view.h) * 0.32;
    for (const [globalId, local] of active.localOf) {
      const visual = ensureVisualNode(globalId, local, state.analysis, state.shown, performance.now());
      const angle = ordinal * 2.39996 + state.seed * 0.17;
      const distance = radius * Math.sqrt((ordinal + 0.5) / Math.max(1, active.n));
      visual.x = view.centerX + Math.cos(angle) * distance;
      visual.y = view.centerY + Math.sin(angle) * distance;
      visual.vx = 0;
      visual.vy = 0;
      visual.alpha = 0.15;
      visual.targetAlpha = 1;
      ordinal++;
    }
    view.alpha = 1;
  }

  // ---------- timeline ----------

  function updateTimelineUI() {
    ui.scrubber.value = String(state.step);
    ui.stepCounter.textContent = `${state.step} / ${MAX_STEP}`;
    ui.stepBack.disabled = state.step <= 0;
    ui.stepForward.disabled = state.step >= MAX_STEP;
    if (state.playing) ui.play.textContent = "Pause";
    else if (state.step >= MAX_STEP) ui.play.textContent = "Replay";
    else ui.play.textContent = "Play";
  }

  function startPlayback() {
    if (state.playing || !state.sim) return;
    if (state.step >= MAX_STEP) {
      stopPlayback();
      applyStep(0, { reheat: true });
    }
    state.playing = true;
    restartTimer();
    updateTimelineUI();
  }

  function restartTimer() {
    if (state.timer) clearInterval(state.timer);
    if (!state.playing) return;
    const delay = Number(ui.speed.value) || 360;
    state.timer = setInterval(() => {
      if (!state.playing) return;
      if (state.step >= MAX_STEP) {
        stopPlayback();
        return;
      }
      applyStep(state.step + 1, { reheat: true });
      if (state.step >= MAX_STEP) stopPlayback();
    }, delay);
  }

  function stopPlayback(syncUI = true) {
    if (state.timer) clearInterval(state.timer);
    state.timer = null;
    state.playing = false;
    if (syncUI) updateTimelineUI();
  }

  function togglePlayback() {
    if (state.playing) stopPlayback();
    else startPlayback();
  }

  function stepBy(delta) {
    stopPlayback();
    applyStep(state.step + delta, { reheat: true });
  }

  // ---------- canvas rendering ----------

  function initCanvas() {
    palette = readPalette();
    ctx = ui.canvas.getContext("2d");
    resizeCanvas();
    if (window.ResizeObserver) {
      new ResizeObserver(() => resizeCanvas()).observe(ui.stage);
    } else {
      window.addEventListener("resize", resizeCanvas);
    }
  }

  function readPalette() {
    const styles = getComputedStyle(document.documentElement);
    const read = (name) => styles.getPropertyValue(name).trim();
    return {
      ink: read("--ink"),
      muted: read("--muted"),
      faint: read("--faint"),
      line: read("--line"),
      lineStrong: read("--line-strong"),
      surface: read("--surface"),
      surface2: read("--surface-2"),
      accent: read("--accent"),
      blue: read("--blue"),
      violet: read("--violet"),
      green: read("--green"),
      yellow: read("--yellow"),
      pink: read("--pink"),
      danger: read("--danger"),
      edge: "#9f9a8d",
    };
  }

  function resizeCanvas() {
    const rect = ui.stage.getBoundingClientRect();
    const w = Math.max(300, Math.round(rect.width));
    const h = Math.max(300, Math.round(rect.height));
    const dpr = Math.min(2.5, window.devicePixelRatio || 1);
    if (view.w && view.h && (view.w !== w || view.h !== h)) {
      const sx = w / view.w;
      const sy = h / view.h;
      for (const visual of state.visualNodes.values()) {
        visual.x *= sx;
        visual.y *= sy;
      }
      sybVis.x *= sx;
      sybVis.y *= sy;
    }
    view.w = w;
    view.h = h;
    view.dpr = dpr;
    ui.canvas.width = Math.round(w * dpr);
    ui.canvas.height = Math.round(h * dpr);
    if (ctx) ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    updateGeometry();
  }

  function tick(now) {
    window.requestAnimationFrame(tick);
    if (!ctx || !view.w || !view.h) return;
    const previous = view.last || now;
    const dt = clamp((now - previous) / 16.6667, 0.35, 2.4);
    view.last = now;
    view.time = now;
    const motion = state.reducedMotion ? 0.35 : 1;
    updateVisuals(dt * motion, now);
    stepPhysics(dt * motion);
    draw(now);
  }

  function updateVisuals(dt, now) {
    for (const [id, visual] of state.visualNodes) {
      visual.alpha += (visual.targetAlpha - visual.alpha) * Math.min(1, 0.16 * dt);
      visual.r += (visual.rTarget - visual.r) * Math.min(1, 0.14 * dt);
      if (visual.targetAlpha === 0 && visual.alpha < 0.025) state.visualNodes.delete(id);
    }
    for (const [key, edge] of state.edgeStates) {
      edge.alpha += (edge.target - edge.alpha) * Math.min(1, 0.16 * dt);
      if (edge.target === 0 && edge.alpha < 0.02) state.edgeStates.delete(key);
    }
    sybVis.alpha += (sybVis.targetAlpha - sybVis.alpha) * Math.min(1, 0.12 * dt);
    sybVis.r += (sybVis.targetR - sybVis.r) * Math.min(1, 0.1 * dt);
    sybVis.x += (sybVis.targetX - sybVis.x) * Math.min(1, 0.2 * dt);
    sybVis.y += (sybVis.targetY - sybVis.y) * Math.min(1, 0.2 * dt);
    view.alpha = Math.max(0.025, view.alpha * Math.pow(0.955, dt));
  }

  function stepPhysics(dt) {
    const nodes = [];
    for (const visual of state.visualNodes.values()) {
      if (visual.targetAlpha > 0.5) nodes.push(visual);
    }
    if (!nodes.length) return;

    const strength = view.alpha * dt;
    const cx = view.centerX;
    const cy = view.centerY;
    const x0 = view.regionX0;
    const x1 = view.regionX1;
    const y0 = 18;
    const y1 = view.h - 18;

    // Give sealed communities distinct, slowly rearranging neighbourhoods.
    const closedGroups = [];
    const seenGroups = new Set();
    for (const node of nodes) {
      const groupId = state.sim.nodes[node.id]?.group ?? 0;
      if (groupId > 0 && state.sim.groups[groupId]?.closed && !seenGroups.has(groupId)) {
        seenGroups.add(groupId);
        closedGroups.push(groupId);
      }
    }
    const anchors = new Map();
    const cxRegion = (x0 + x1) / 2;
    const cyRegion = (y0 + y1) / 2;
    const radiusX = (x1 - x0) * 0.33;
    const radiusY = (y1 - y0) * 0.31;
    for (let i = 0; i < closedGroups.length; i++) {
      const angle = (i / Math.max(1, closedGroups.length)) * TAU + state.seed * 0.31;
      anchors.set(closedGroups[i], {
        x: cxRegion + Math.cos(angle) * radiusX,
        y: cyRegion + Math.sin(angle) * radiusY,
      });
    }

    for (const node of nodes) {
      const groupId = state.sim.nodes[node.id]?.group ?? 0;
      const anchor = groupId > 0 && state.sim.groups[groupId]?.closed ? anchors.get(groupId) : null;
      const gravity = anchor ? 0.00016 : 0.00055;
      node.vx += -(node.x - cx) * gravity * strength;
      node.vy += -(node.y - cy) * gravity * strength;
      if (anchor) {
        node.vx += (anchor.x - node.x) * 0.0012 * strength;
        node.vy += (anchor.y - node.y) * 0.0012 * strength;
      }
    }

    for (let i = 0; i < nodes.length; i++) {
      const a = nodes[i];
      for (let j = i + 1; j < nodes.length; j++) {
        const b = nodes[j];
        const dx = b.x - a.x;
        const dy = b.y - a.y;
        const d2 = dx * dx + dy * dy + 0.01;
        if (d2 > 100000) continue;
        const d = Math.sqrt(d2);
        const ux = dx / d;
        const uy = dy / d;
        const minD = a.r + b.r + 9;
        if (d < minD) {
          const push = (minD - d) * 0.18 * Math.min(1, strength);
          a.x -= ux * push;
          a.y -= uy * push;
          b.x += ux * push;
          b.y += uy * push;
        }
        const repulsion = (1450 / (d2 + 240)) * strength;
        a.vx -= ux * repulsion;
        a.vy -= uy * repulsion;
        b.vx += ux * repulsion;
        b.vy += uy * repulsion;
      }
    }

    for (const edge of state.edgeStates.values()) {
      if (edge.target < 0.5) continue;
      const a = state.visualNodes.get(edge.a);
      const b = state.visualNodes.get(edge.b);
      if (!a || !b || a.targetAlpha < 0.5 || b.targetAlpha < 0.5) continue;
      const dx = b.x - a.x;
      const dy = b.y - a.y;
      const d = Math.hypot(dx, dy) || 0.01;
      if (d > 420) continue;
      const rest = 60;
      const force = clamp((d - rest) * 0.0033, -2, 2) * strength;
      const ux = dx / d;
      const uy = dy / d;
      a.vx += ux * force;
      a.vy += uy * force;
      b.vx -= ux * force;
      b.vy -= uy * force;
    }

    const damping = Math.pow(0.87, dt);
    for (const node of nodes) {
      node.vx *= damping;
      node.vy *= damping;
      node.x += node.vx * dt;
      node.y += node.vy * dt;
      const minX = x0 + node.r;
      const maxX = x1 - node.r;
      const minY = y0 + node.r;
      const maxY = y1 - node.r;
      if (node.x < minX) {
        node.x = minX;
        node.vx = Math.abs(node.vx) * 0.15;
      } else if (node.x > maxX) {
        node.x = maxX;
        node.vx = -Math.abs(node.vx) * 0.15;
      }
      if (node.y < minY) {
        node.y = minY;
        node.vy = Math.abs(node.vy) * 0.15;
      } else if (node.y > maxY) {
        node.y = maxY;
        node.vy = -Math.abs(node.vy) * 0.15;
      }
    }
  }

  function curveGeometry(visual, bendSign) {
    const dx = sybVis.x - visual.x;
    const dy = sybVis.y - visual.y;
    const distance = Math.hypot(dx, dy) || 1;
    const ux = dx / distance;
    const uy = dy / distance;
    const x1 = visual.x + ux * (visual.r + 3);
    const y1 = visual.y + uy * (visual.r + 3);
    const x2 = sybVis.x - ux * (sybVis.r + 3);
    const y2 = sybVis.y - uy * (sybVis.r + 3);
    const bend = bendSign * (16 + 24 * Math.min(1, distance / 340));
    return {
      x1,
      y1,
      x2,
      y2,
      cx: (x1 + x2) / 2 - uy * bend,
      cy: (y1 + y2) / 2 + ux * bend,
    };
  }

  function quadraticPoint(curve, t) {
    const inv = 1 - t;
    return {
      x: inv * inv * curve.x1 + 2 * inv * t * curve.cx + t * t * curve.x2,
      y: inv * inv * curve.y1 + 2 * inv * t * curve.cy + t * t * curve.y2,
    };
  }

  function draw(now) {
    const { w, h } = view;
    ctx.clearRect(0, 0, w, h);
    const analysis = state.analysis;
    if (!analysis) return;

    const focusId = state.hover?.type === "node" ? state.hover.id : state.selectedType === "node" ? state.selectedId : null;
    const focusSybil = state.hover?.type === "sybil" || state.selectedType === "sybil";

    ctx.save();
    drawBoundaryCurves(analysis, focusSybil ? null : focusId);
    drawEdges(focusId, focusSybil);
    ctx.restore();

    ctx.save();
    drawBoundaryParticles(analysis, now);
    ctx.restore();

    ctx.save();
    drawSybilCluster(now);
    ctx.restore();

    ctx.save();
    drawHonestNodes(now, focusSybil ? null : focusId);
    ctx.restore();
  }

  function drawBoundaryCurves(analysis, focusId) {
    if (sybVis.alpha < 0.05) return;
    ctx.save();
    ctx.lineCap = "round";

    const top = analysis.boundary.slice(0, 9);
    for (let i = 0; i < top.length; i++) {
      const item = top[i];
      const visual = state.visualNodes.get(item.globalId);
      if (!visual || visual.alpha < 0.05 || item.weight < 0.06) continue;
      const curve = curveGeometry(visual, item.globalId % 2 ? 1 : -1);
      const focused = focusId === item.globalId;
      ctx.globalAlpha = clamp((0.085 + item.weight * 0.4 + (focused ? 0.32 : 0)) * visual.alpha * sybVis.alpha, 0, 1);
      ctx.strokeStyle = palette.danger;
      ctx.lineWidth = focused ? 1.9 : 0.8 + item.weight * 1.5;
      ctx.setLineDash([4, 5]);
      ctx.beginPath();
      ctx.moveTo(curve.x1, curve.y1);
      ctx.quadraticCurveTo(curve.cx, curve.cy, curve.x2, curve.y2);
      ctx.stroke();
    }

    ctx.setLineDash([1.5, 4]);
    for (const globalId of analysis.fooledGlobal) {
      const visual = state.visualNodes.get(globalId);
      if (!visual || visual.alpha < 0.05) continue;
      const curve = curveGeometry(visual, globalId % 2 ? -1 : 1);
      ctx.globalAlpha = clamp(0.48 * visual.alpha * sybVis.alpha, 0, 1);
      ctx.strokeStyle = palette.pink;
      ctx.lineWidth = focusId === globalId ? 1.8 : 1.15;
      ctx.beginPath();
      ctx.moveTo(curve.x1, curve.y1);
      ctx.quadraticCurveTo(curve.cx, curve.cy, curve.x2, curve.y2);
      ctx.stroke();
    }
    ctx.restore();
  }

  function drawBoundaryParticles(analysis, now) {
    if (sybVis.alpha < 0.1) return;
    const top = analysis.boundary.slice(0, 6).filter((item) => item.weight > 0.08);
    ctx.save();
    for (let i = 0; i < top.length; i++) {
      const item = top[i];
      const visual = state.visualNodes.get(item.globalId);
      if (!visual || visual.alpha < 0.2) continue;
      const curve = curveGeometry(visual, item.globalId % 2 ? 1 : -1);
      const phase = (now * 0.00013 + i * 0.19 + (item.globalId % 7) * 0.07) % 1;
      const point = quadraticPoint(curve, phase);
      ctx.globalAlpha = 0.82 * Math.min(visual.alpha, sybVis.alpha);
      ctx.fillStyle = palette.danger;
      ctx.strokeStyle = palette.surface;
      ctx.lineWidth = 1.2;
      ctx.beginPath();
      ctx.arc(point.x, point.y, 2.2, 0, TAU);
      ctx.fill();
      ctx.stroke();
    }
    ctx.restore();
  }

  function drawEdges(focusId, focusSybil) {
    const hasFocus = focusId != null || focusSybil;
    const edgeCount = state.edgeStates.size;
    const edgeDensity = clamp(720 / Math.max(720, edgeCount), 0.32, 1);
    const showArrows = edgeCount < 760;
    for (const edge of state.edgeStates.values()) {
      if (edge.alpha < 0.02) continue;
      const a = state.visualNodes.get(edge.a);
      const b = state.visualNodes.get(edge.b);
      if (!a || !b || a.alpha < 0.02 || b.alpha < 0.02) continue;

      const connected = focusId != null && (edge.a === focusId || edge.b === focusId);
      const dimmed = hasFocus && !connected;
      const leak = edge.abLeak || edge.baLeak;
      let color = leak ? palette.pink : palette.edge;
      let lineWidth = 0.7 + 0.3 * edgeDensity;
      let alpha = 0.27 * edgeDensity;

      if (connected) {
        if (edge.a === focusId) {
          color = edge.ab ? palette.accent : palette.blue;
        } else {
          color = edge.ba ? palette.accent : palette.blue;
        }
        lineWidth = 1.55;
        alpha = 0.84;
      } else if (dimmed) {
        alpha = 0.07 * edgeDensity;
      } else if (leak) {
        color = palette.pink;
        alpha = 0.36 * edgeDensity;
      }

      const visibleAlpha = alpha * edge.alpha * Math.min(a.alpha, b.alpha) * 2.6;
      if (visibleAlpha < 0.012) continue;

      const dx = b.x - a.x;
      const dy = b.y - a.y;
      const distance = Math.hypot(dx, dy) || 1;
      const ux = dx / distance;
      const uy = dy / distance;

      ctx.save();
      ctx.globalAlpha = clamp(visibleAlpha, 0, 1);
      ctx.strokeStyle = color;
      ctx.fillStyle = color;
      ctx.lineWidth = lineWidth;
      ctx.beginPath();
      ctx.moveTo(a.x, a.y);
      ctx.lineTo(b.x, b.y);
      ctx.stroke();

      if ((showArrows || connected) && edge.alpha > 0.35 && distance > a.r + b.r + 8) {
        const size = connected ? 4.8 : 3.4;
        if (edge.ab) drawArrow(b.x - ux * (b.r + 2), b.y - uy * (b.r + 2), ux, uy, size);
        if (edge.ba) drawArrow(a.x + ux * (a.r + 2), a.y + uy * (a.r + 2), -ux, -uy, size);
      }
      ctx.restore();
    }
  }

  function drawArrow(x, y, ux, uy, size) {
    const px = -uy;
    const py = ux;
    ctx.beginPath();
    ctx.moveTo(x, y);
    ctx.lineTo(x - ux * size + px * size * 0.55, y - uy * size + py * size * 0.55);
    ctx.lineTo(x - ux * size - px * size * 0.55, y - uy * size - py * size * 0.55);
    ctx.closePath();
    ctx.fill();
  }

  function drawSybilCluster(now) {
    if (sybVis.alpha < 0.02) return;
    const alpha = sybVis.alpha;
    const x = sybVis.x;
    const y = sybVis.y;
    const r = sybVis.r;
    const hovered = state.hover?.type === "sybil";
    const selected = state.selectedType === "sybil";

    ctx.save();
    ctx.globalAlpha = 0.07 * alpha;
    ctx.fillStyle = palette.danger;
    ctx.beginPath();
    ctx.arc(x, y, r * 1.3, 0, TAU);
    ctx.fill();

    ctx.globalAlpha = 0.28 * alpha;
    ctx.strokeStyle = palette.danger;
    ctx.lineWidth = 1;
    ctx.setLineDash([3, 6]);
    ctx.beginPath();
    ctx.arc(x, y, r * 1.3, 0, TAU);
    ctx.stroke();
    ctx.setLineDash([]);

    ctx.globalAlpha = 0.1 * alpha;
    ctx.fillStyle = palette.danger;
    ctx.beginPath();
    ctx.arc(x, y, r, 0, TAU);
    ctx.fill();

    const dotCount = Math.min(44, Math.max(12, Math.round(9 + Math.log10((state.analysis?.sybilCount ?? 0) + 1) * 11)));
    const rotation = now * 0.000055;
    for (let i = 0; i < dotCount; i++) {
      const fraction = (i + 0.6) / dotCount;
      const radius = r * 0.84 * Math.sqrt(fraction);
      const angle = i * 2.39996 + rotation;
      ctx.globalAlpha = (0.42 + (i % 4) * 0.08) * alpha;
      ctx.fillStyle = palette.danger;
      ctx.beginPath();
      ctx.arc(x + Math.cos(angle) * radius, y + Math.sin(angle) * radius, 1.2 + (i % 3) * 0.25, 0, TAU);
      ctx.fill();
    }

    ctx.globalAlpha = 0.68 * alpha;
    ctx.strokeStyle = palette.danger;
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.arc(x, y, r, 0, TAU);
    ctx.stroke();

    if (hovered || selected) {
      ctx.globalAlpha = 0.95 * alpha;
      ctx.strokeStyle = selected ? palette.accent : palette.ink;
      ctx.lineWidth = selected ? 2.2 : 1.6;
      ctx.beginPath();
      ctx.arc(x, y, r + 5, 0, TAU);
      ctx.stroke();
    }

    const share = state.shown?.vector[state.analysis.world.n] ?? 0;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.lineJoin = "round";
    ctx.font = '700 9px "IBM Plex Mono", ui-monospace, monospace';
    ctx.globalAlpha = 0.9 * alpha;
    ctx.strokeStyle = "rgba(248, 246, 240, 0.92)";
    ctx.lineWidth = 3.5;
    const labelY = Math.min(view.h - 23, y + r + 16);
    const label = "SYBIL CLUSTER";
    ctx.strokeText(label, x, labelY);
    ctx.fillStyle = palette.danger;
    ctx.fillText(label, x, labelY);
    ctx.font = '500 8px "IBM Plex Mono", ui-monospace, monospace';
    ctx.globalAlpha = 0.8 * alpha;
    const sublabel = `${intFmt.format(state.analysis?.sybilCount ?? 0)} IDs · ${formatPct(share, 0)} trust`;
    ctx.strokeText(sublabel, x, labelY + 11);
    ctx.fillStyle = palette.muted;
    ctx.fillText(sublabel, x, labelY + 11);
    ctx.restore();
  }

  function drawHonestNodes(now, focusId) {
    const analysis = state.analysis;
    if (!analysis) return;
    const { localOf } = analysis.world;
    const selectedId = state.selectedType === "node" ? state.selectedId : null;

    for (const visual of state.visualNodes.values()) {
      if (visual.alpha < 0.015 || visual.r < 0.2) continue;
      const node = state.sim.nodes[visual.id];
      if (!node) continue;
      const role = roleInfo(node.kind);
      const stroke = palette[role.colorVar.replace("--", "")] || palette.muted;
      const local = localOf.get(visual.id);
      const active = local != null;
      const isSelected = selectedId === visual.id;
      const isHovered = state.hover?.type === "node" && state.hover.id === visual.id;
      const isFocused = focusId === visual.id;
      const x = visual.x;
      const y = visual.y;
      const r = visual.r;
      const alpha = visual.alpha;

      ctx.save();
      ctx.globalAlpha = alpha;

      const birthAge = now - visual.bornAt;
      if (birthAge >= 0 && birthAge < 700) {
        const progress = birthAge / 700;
        ctx.globalAlpha = (1 - progress) * 0.55 * alpha;
        ctx.strokeStyle = stroke;
        ctx.lineWidth = 1.35;
        ctx.beginPath();
        ctx.arc(x, y, r + 4 + progress * 15, 0, TAU);
        ctx.stroke();
        ctx.globalAlpha = alpha;
      }

      ctx.fillStyle = role.fill;
      ctx.beginPath();
      ctx.arc(x, y, r, 0, TAU);
      ctx.fill();

      ctx.globalAlpha = (isFocused ? 1 : 0.88) * alpha;
      ctx.strokeStyle = stroke;
      ctx.lineWidth = isFocused ? 1.9 : 1.35 + Math.min(0.5, r * 0.035);
      ctx.beginPath();
      ctx.arc(x, y, r, 0, TAU);
      ctx.stroke();

      if (active && node.group > 0 && state.sim.groups[node.group]?.starter === node.id) {
        ctx.globalAlpha = 0.42 * alpha;
        ctx.strokeStyle = stroke;
        ctx.lineWidth = 1;
        ctx.setLineDash([2, 3]);
        ctx.beginPath();
        ctx.arc(x, y, r + 2.6, 0, TAU);
        ctx.stroke();
        ctx.setLineDash([]);
      }

      if (active && analysis.fooledGlobal.has(visual.id)) {
        const dotR = clamp(r * 0.22, 2.1, 3.3);
        ctx.globalAlpha = alpha;
        ctx.fillStyle = palette.danger;
        ctx.strokeStyle = palette.surface;
        ctx.lineWidth = 1.2;
        ctx.beginPath();
        ctx.arc(x + r * 0.68, y - r * 0.68, dotR, 0, TAU);
        ctx.fill();
        ctx.stroke();
      }

      if (node.kind === "founder" && r >= 7.5) {
        ctx.globalAlpha = 0.95 * alpha;
        ctx.fillStyle = stroke;
        ctx.font = `700 ${Math.min(9.2, r * 0.62)}px "IBM Plex Mono", ui-monospace, monospace`;
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.fillText(node.label, x, y + 0.5);
      }

      if (isHovered || isSelected) {
        ctx.globalAlpha = alpha;
        ctx.strokeStyle = isSelected ? palette.accent : palette.ink;
        ctx.lineWidth = isSelected ? 2.3 : 1.6;
        ctx.beginPath();
        ctx.arc(x, y, r + (isSelected ? 5 : 3.8), 0, TAU);
        ctx.stroke();
      }

      ctx.restore();
    }

    const labelIds = new Set();
    if (focusId != null) labelIds.add(focusId);
    if (selectedId != null) labelIds.add(selectedId);
    for (const id of labelIds) {
      const visual = state.visualNodes.get(id);
      if (!visual || visual.alpha < 0.2) continue;
      const node = state.sim.nodes[id];
      if (!node) continue;
      drawNodeLabel(visual, node.label);
    }
  }

  function drawNodeLabel(visual, text) {
    const y = visual.y - visual.r - 15;
    ctx.save();
    ctx.font = '600 9px "IBM Plex Mono", ui-monospace, monospace';
    const width = ctx.measureText(text).width + 11;
    const x = visual.x - width / 2;
    ctx.globalAlpha = Math.min(1, visual.alpha);
    ctx.fillStyle = palette.surface;
    ctx.strokeStyle = palette.ink;
    ctx.lineWidth = 1;
    roundedRect(x, y - 8, width, 16, 3);
    ctx.fill();
    ctx.stroke();
    ctx.fillStyle = palette.ink;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText(text, visual.x, y + 0.5);
    ctx.restore();
  }

  function roundedRect(x, y, w, h, radius) {
    const r = Math.min(radius, h / 2, w / 2);
    ctx.beginPath();
    ctx.moveTo(x + r, y);
    ctx.lineTo(x + w - r, y);
    ctx.quadraticCurveTo(x + w, y, x + w, y + r);
    ctx.lineTo(x + w, y + h - r);
    ctx.quadraticCurveTo(x + w, y + h, x + w - r, y + h);
    ctx.lineTo(x + r, y + h);
    ctx.quadraticCurveTo(x, y + h, x, y + h - r);
    ctx.lineTo(x, y + r);
    ctx.quadraticCurveTo(x, y, x + r, y);
    ctx.closePath();
  }

  // ---------- pointer interaction ----------

  function canvasPoint(event) {
    const rect = ui.canvas.getBoundingClientRect();
    return { x: event.clientX - rect.left, y: event.clientY - rect.top };
  }

  function hitTest(x, y) {
    let best = null;
    let bestDistance = Infinity;
    for (const visual of state.visualNodes.values()) {
      if (visual.targetAlpha < 0.5 || visual.alpha < 0.45) continue;
      const d = Math.hypot(x - visual.x, y - visual.y);
      if (d <= visual.r + 5 && d - visual.r < bestDistance) {
        bestDistance = d - visual.r;
        best = { type: "node", id: visual.id };
      }
    }
    if (best) return best;
    if (sybVis.alpha > 0.45 && state.params.sybilMult > 0) {
      const d = Math.hypot(x - sybVis.x, y - sybVis.y);
      if (d <= sybVis.r + 7) return { type: "sybil", id: "sybil" };
    }
    return null;
  }

  function updateHover(event) {
    const point = canvasPoint(event);
    const hit = hitTest(point.x, point.y);
    state.hover = hit;
    ui.canvas.style.cursor = hit ? "pointer" : "default";
    if (!hit) {
      hideTooltip();
      return;
    }
    const analysis = state.analysis;
    if (!analysis) return;
    let html = "";
    if (hit.type === "sybil") {
      const share = state.shown.vector[analysis.world.n] ?? 0;
      html = `<strong>Sybil cluster</strong><span>${intFmt.format(analysis.sybilCount)} identities · ${analysis.mult}× honest count</span><span>${formatPct(share)} of trust · click to inspect</span>`;
    } else {
      const node = state.sim.nodes[hit.id];
      const local = analysis.world.localOf.get(hit.id);
      const share = local != null ? state.shown.vector[local] ?? 0 : 0;
      const role = roleInfo(node.kind);
      const contact = analysis.fooledGlobal.has(hit.id) ? " · Sybil contact" : "";
      html = `<strong>${escapeHtml(node.label)}</strong><span>${escapeHtml(role.name)}${contact}</span><span>${formatPct(share)} trust · ${formatRatio(share)} honest · click to inspect</span>`;
    }
    ui.tooltip.innerHTML = html;
    ui.tooltip.hidden = false;
    const maxX = Math.max(8, view.w - 238);
    const left = clamp(point.x + 14, 8, maxX);
    const top = clamp(point.y - 48, 8, Math.max(8, view.h - 80));
    ui.tooltip.style.left = `${left}px`;
    ui.tooltip.style.top = `${top}px`;
  }

  function hideTooltip() {
    ui.tooltip.hidden = true;
  }

  function handleCanvasClick(event) {
    const point = canvasPoint(event);
    const hit = hitTest(point.x, point.y);
    if (!hit) {
      clearSelection();
      return;
    }
    if (hit.type === "sybil") {
      state.selectedType = "sybil";
      state.selectedId = null;
      state.viewMode = state.viewMode === "selected" ? "founders" : state.viewMode;
    } else {
      state.selectedType = "node";
      state.selectedId = hit.id;
    }
    applyStep(state.step, { reheat: false });
  }

  function clearSelection() {
    if (state.selectedType == null) return;
    state.selectedType = null;
    state.selectedId = null;
    state.hover = null;
    hideTooltip();
    applyStep(state.step, { reheat: false });
  }

  function setViewMode(mode) {
    if (mode === "selected" && !canUseSelectedView()) return;
    state.viewMode = mode;
    applyStep(state.step, { reheat: false });
  }

  // ---------- bindings ----------

  function bindEvents() {
    ui.newSeed.addEventListener("click", () => {
      state.seed = randomSeed();
      ui.seedLabel.textContent = String(state.seed);
      ui.presetNote.textContent = PRESET_LABELS[ui.preset.value] ?? PRESET_LABELS.custom;
      clearTimeout(state.rebuildTimer);
      clearTimeout(state.scoringTimer);
      rebuildSimulation({ autoplay: true });
    });

    ui.preset.addEventListener("change", () => {
      const name = ui.preset.value;
      if (PRESETS[name]) applyPreset(name, { autoplay: true });
    });

    ui.play.addEventListener("click", togglePlayback);
    ui.stepBack.addEventListener("click", () => stepBy(-1));
    ui.stepForward.addEventListener("click", () => stepBy(1));

    ui.scrubber.addEventListener("input", () => {
      const requested = Number(ui.scrubber.value);
      stopPlayback(false);
      ui.play.textContent = state.step >= MAX_STEP ? "Replay" : "Play";
      ui.scrubber.value = String(requested);
      state.pendingScrub = requested;
      if (!state.scrubRaf) {
        state.scrubRaf = requestAnimationFrame(() => {
          state.scrubRaf = 0;
          if (state.pendingScrub != null) {
            applyStep(state.pendingScrub, { fromScrub: true });
            state.pendingScrub = null;
          }
        });
      }
    });

    ui.speed.addEventListener("change", () => {
      if (state.playing) restartTimer();
    });

    for (const tab of ui.viewTabs) {
      tab.addEventListener("click", () => setViewMode(tab.dataset.view));
    }

    ui.relayout.addEventListener("click", () => {
      scatterActiveNodes();
    });

    ui.selectionCard.addEventListener("click", (event) => {
      const button = event.target.closest("[data-action]");
      if (!button) return;
      if (button.dataset.action === "clear") clearSelection();
      else if (button.dataset.action === "use-view") {
        setViewMode(state.viewMode === "selected" ? "founders" : "selected");
      }
    });

    ui.canvas.addEventListener("pointermove", updateHover);
    ui.canvas.addEventListener("pointerleave", () => {
      state.hover = null;
      ui.canvas.style.cursor = "default";
      hideTooltip();
    });
    ui.canvas.addEventListener("click", handleCanvasClick);

    window.addEventListener("keydown", (event) => {
      const target = event.target;
      const tag = target?.tagName;
      if (tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA" || tag === "BUTTON") return;
      if (event.code === "Space") {
        event.preventDefault();
        togglePlayback();
      } else if (event.code === "ArrowLeft") {
        event.preventDefault();
        stepBy(-1);
      } else if (event.code === "ArrowRight") {
        event.preventDefault();
        stepBy(1);
      }
    });
  }

  // ---------- init ----------

  function init() {
    renderControls();
    bindEvents();
    ui.preset.value = "balanced";
    ui.presetNote.textContent = PRESET_LABELS.balanced;
    initCanvas();
    rebuildSimulation({ autoplay: !state.reducedMotion });
    if (state.reducedMotion) {
      applyStep(70, { reheat: true });
    }
    requestAnimationFrame(tick);
  }

  init();
})();

/* DEXBot2 operator panel frontend.
   Poll /api/overview, render bot list + price ladder + log tail.
   Script actions go through /api/actions/run; the confirmation gate lives in
   dexbot2-core — this UI only collects the operator's input and passes it on. */

"use strict";

const POLL_MS = 1500;

const el = (id) => document.getElementById(id);

const state = {
  snapshot: null,
  grids: [],
  actions: [],
  selectedBot: null, // bot name from bots.json
  prevSlots: new Map(), // botKey -> Map(slotKey -> {state,size,orderId})
  prevBoundary: new Map(), // botKey -> boundaryIdx
  centeredFor: null, // botKey we already centered the scroll for
  alertsOpen: false,
  pollFailures: 0,
};

/* Operator copy for the script catalog: what each script actually touches. */
const ACTION_COPY = {
  "Check Update Status": "Compares the local branch against origin. Read-only.",
  "Validate Bots Config": "Lints profiles/bots.json before a restart.",
  "Analyze Orders": "Summarizes the persisted grids in profiles/orders/.",
  "Analyze Repo": "Prints repo/branch state. Read-only.",
  "Create Bot Symlinks": "Rewrites per-bot symlinks under scripts/.",
  "Clear Logs": "Deletes profiles/logs/*.log for every bot.",
  "Clear Orders":
    "Deletes profiles/orders/*.json. Bots rebuild their grids from chain state on next start.",
  "Clear All": "clear-logs + clear-orders in one pass. Everything under profiles/logs and profiles/orders goes away.",
};

/* Replicates sanitizeKey from modules/account_orders.js */
function sanitizeKey(source) {
  const s = String(source || "")
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return s || "bot";
}

function gridForBot(botName) {
  const byName = state.grids.find((g) => g.name === botName);
  if (byName) return byName;
  const prefix = sanitizeKey(botName);
  return (
    state.grids.find(
      (g) =>
        g.bot_key === prefix ||
        (g.bot_key.startsWith(prefix) && g.bot_key.charAt(prefix.length) === "-")
    ) || null
  );
}

/* ---------- formatting ---------- */

function priceDecimals(grid) {
  // Enough decimals that adjacent geometric steps stay distinguishable.
  const prices = grid.slots.map((s) => s.price).filter((p) => p > 0);
  if (!prices.length) return 4;
  const p = Math.min(...prices);
  const incr = grid.increment_percent || 0.5;
  const step = (p * incr) / 100;
  if (!(step > 0)) return 4;
  return Math.max(2, Math.min(8, Math.ceil(-Math.log10(step)) + 1));
}

function fmtPrice(value, decimals) {
  return value.toFixed(decimals);
}

function fmtSize(value) {
  if (value >= 1000) return value.toLocaleString("en-US", { maximumFractionDigits: 0 });
  if (value >= 1) return value.toFixed(2);
  if (value === 0) return "0";
  return value.toFixed(6);
}

function clock(date) {
  return date.toTimeString().slice(0, 8);
}

/* ---------- status bar ---------- */

function renderStatus() {
  const s = state.snapshot;
  const runtime = el("status-runtime");
  if (!s) return;
  const parts = [];
  if (s.pm2_online) {
    parts.push(`pm2 online · ${s.pm2_processes} process${s.pm2_processes === 1 ? "" : "es"}`);
  } else {
    parts.push(`<span class="bad">pm2 offline — pm2 jlist failed; file-read mode</span>`);
  }
  const activeBots = s.bots.filter((b) => b.active).length;
  parts.push(`bots ${activeBots}/${s.bots.length} active`);
  if (s.alerts.length > 0) {
    parts.push(
      `<span class="warn alerts-toggle" id="alerts-toggle" title="show alert list">` +
        `${s.alerts.length} alert${s.alerts.length === 1 ? "" : "s"}</span>`
    );
  }
  runtime.innerHTML = parts.join(" · ");
  el("status-clock").textContent = `updated ${clock(new Date())}`;
  renderAlerts();
}

function renderAlerts() {
  const s = state.snapshot;
  const panel = el("alerts-panel");
  const alerts = s ? s.alerts : [];
  if (!state.alertsOpen || alerts.length === 0) {
    panel.hidden = true;
    panel.replaceChildren();
    return;
  }
  panel.hidden = false;
  panel.replaceChildren(
    ...alerts.map((text) => {
      const line = document.createElement("div");
      line.textContent = text;
      return line;
    })
  );
}

/* ---------- bot list ---------- */

function badgeClass(bot) {
  if (bot.runtime_status === "online") return bot.dry_run ? "dry" : "online";
  if (bot.runtime_status === "errored") return "errored";
  if (bot.runtime_status === "disabled") return "disabled";
  return "stopped"; // not-running, stopped, unknown
}

function renderBots() {
  const s = state.snapshot;
  const list = el("bot-list");
  const empty = el("bots-empty");
  if (!s || s.bots.length === 0) {
    list.replaceChildren();
    empty.hidden = false;
    return;
  }
  empty.hidden = true;

  if (!state.selectedBot || !s.bots.some((b) => b.name === state.selectedBot)) {
    const withGrid = s.bots.find((b) => gridForBot(b.name));
    state.selectedBot = (withGrid || s.bots[0]).name;
  }

  const rows = s.bots.map((bot) => {
    const li = document.createElement("li");
    li.className = "bot-row" + (bot.name === state.selectedBot ? " selected" : "");
    const rt = bot.dry_run && bot.runtime_status === "online" ? "dry-run" : bot.runtime_status;
    li.innerHTML = `
      <span class="badge ${badgeClass(bot)}"></span>
      <span class="name"></span>
      <span class="rt"></span>
      <span class="pair"></span>`;
    li.querySelector(".name").textContent = bot.name;
    li.querySelector(".rt").textContent = rt;
    li.querySelector(".pair").textContent = bot.pair;
    li.addEventListener("click", () => {
      state.selectedBot = bot.name;
      state.centeredFor = null; // re-center the ladder on the new bot
      renderBots();
      renderLadder();
      renderLog();
    });
    return li;
  });
  list.replaceChildren(...rows);
}

/* ---------- ladder ---------- */

function slotKey(slot) {
  return slot.id || `p${slot.price}`;
}

function renderLadder() {
  const ladder = el("ladder");
  const emptyMsg = el("ladder-empty");
  const title = el("ladder-title");
  const meta = el("ladder-meta");

  const botName = state.selectedBot;
  const grid = botName ? gridForBot(botName) : null;

  if (!grid) {
    ladder.replaceChildren();
    title.textContent = botName || "—";
    meta.textContent = "";
    emptyMsg.hidden = !botName;
    return;
  }
  emptyMsg.hidden = true;

  title.textContent = `${grid.name || grid.bot_key} · ${grid.pair || ""}`;
  const activeCount = grid.slots.filter((s) => s.state === "active").length;
  const partialCount = grid.slots.filter((s) => s.state === "partial").length;
  meta.textContent =
    `${grid.bot_key} · ${activeCount} active` +
    (partialCount ? ` · ${partialCount} partial` : "") +
    (grid.last_updated ? ` · committed ${grid.last_updated.slice(11, 19)}Z` : "");

  const decimals = priceDecimals(grid);
  const maxSize = Math.max(...grid.slots.map((s) => s.size), 0) || 1;

  const prev = state.prevSlots.get(grid.bot_key) || new Map();
  const next = new Map();

  const sells = grid.slots.filter((s) => s.side === "sell");
  const buys = grid.slots.filter((s) => s.side === "buy");
  const spreads = grid.slots.filter((s) => s.side === "spread");

  const frag = document.createDocumentFragment();

  const makeRung = (slot) => {
    const row = document.createElement("div");
    row.className = `rung side-${slot.side} state-${slot.state}`;
    const widthPct = Math.max(2, Math.round((slot.size / maxSize) * 100));
    row.innerHTML = `
      <span class="slot-id"></span>
      <span class="price"></span>
      <div class="bar"><i style="width:${widthPct}%"></i></div>
      <span class="size"></span>
      <span class="state-tag"></span>`;
    row.querySelector(".slot-id").textContent = slot.id || "";
    row.querySelector(".price").textContent = fmtPrice(slot.price, decimals);
    row.querySelector(".size").textContent = fmtSize(slot.size);
    row.querySelector(".state-tag").textContent =
      slot.state + (slot.order_id ? "" : slot.state === "virtual" ? "" : " ·no id");

    const key = slotKey(slot);
    next.set(key, { state: slot.state, size: slot.size, orderId: slot.order_id });
    const was = prev.get(key);
    if (was && (was.state !== slot.state || was.size !== slot.size || was.orderId !== slot.order_id)) {
      row.classList.add("flash");
    }
    return row;
  };

  sells.forEach((slot) => frag.appendChild(makeRung(slot)));

  // Spread band between the ask wall and the bid wall.
  const lowestSell = sells.length ? sells[sells.length - 1].price : null;
  const highestBuy = buys.length ? buys[0].price : null;
  const band = document.createElement("div");
  band.className = "spread-band";
  band.id = "spread-band";
  let midHtml = `<span class="mid-price">—</span><span class="mid-label">grid mid</span>`;
  let gapHtml = "";
  if (lowestSell && highestBuy && highestBuy > 0) {
    const mid = Math.sqrt(lowestSell * highestBuy);
    const actual = (lowestSell / highestBuy - 1) * 100;
    midHtml = `<span class="mid-price">${fmtPrice(mid, decimals)}</span><span class="mid-label">grid mid</span>`;
    const target = grid.target_spread_percent;
    const over = target != null && actual > target + 1e-9;
    gapHtml =
      `<span class="${over ? "over" : ""}">spread ${actual.toFixed(2)}%</span>` +
      (target != null ? `<br>target ${target.toFixed(2)}%` : "");
  }
  const boundary =
    grid.boundary_idx != null ? `boundaryIdx ${grid.boundary_idx}` : "";
  const spreadNote = spreads.length ? `<br>${spreads.length} spread slot${spreads.length === 1 ? "" : "s"}` : "";
  band.innerHTML = `
    <span class="boundary">${boundary}${spreadNote}</span>
    <span class="mid">${midHtml}</span>
    <span class="gap">${gapHtml}</span>`;
  frag.appendChild(band);

  buys.forEach((slot) => frag.appendChild(makeRung(slot)));

  // Boundary crawl: one-step slide when boundaryIdx moved since last poll.
  const prevBoundary = state.prevBoundary.get(grid.bot_key);
  ladder.classList.remove("crawl-up", "crawl-down");
  if (
    prevBoundary != null &&
    grid.boundary_idx != null &&
    prevBoundary !== grid.boundary_idx
  ) {
    void ladder.offsetWidth; // restart the animation
    ladder.classList.add(grid.boundary_idx > prevBoundary ? "crawl-up" : "crawl-down");
  }
  state.prevBoundary.set(grid.bot_key, grid.boundary_idx);
  state.prevSlots.set(grid.bot_key, next);

  const keepScroll = state.centeredFor === grid.bot_key;
  const scroller = el("ladder-scroll");
  const oldScroll = scroller.scrollTop;
  ladder.replaceChildren(frag);
  if (keepScroll) {
    scroller.scrollTop = oldScroll;
  } else {
    // First render for this bot: center the view on the spread band.
    const bandEl = el("spread-band");
    if (bandEl) {
      scroller.scrollTop = Math.max(
        0,
        bandEl.offsetTop - scroller.clientHeight / 2 + bandEl.offsetHeight / 2
      );
    }
    state.centeredFor = grid.bot_key;
  }
}

/* ---------- log tail ---------- */

function renderLog() {
  const s = state.snapshot;
  const bot = s ? s.bots.find((b) => b.name === state.selectedBot) : null;
  el("log-title").textContent = bot
    ? `Log tail · ${bot.log_path || "no log file matched in profiles/logs"}`
    : "Log tail";
  const pre = el("log-tail");
  if (!bot) {
    pre.textContent = "(no bot selected)";
    return;
  }
  if (!bot.log_tail.length) {
    pre.textContent = "(log tail empty — profiles/logs has no lines for this bot yet)";
    return;
  }
  const lines = bot.log_tail.map((line) => {
    const div = document.createElement("div");
    const upper = line.toUpperCase();
    if (upper.includes("ERROR") || upper.includes("FATAL")) div.className = "line-error";
    else if (upper.includes("WARN")) div.className = "line-warn";
    div.textContent = line;
    return div;
  });
  pre.replaceChildren(...lines);
  pre.scrollTop = pre.scrollHeight;
}

/* ---------- actions rail ---------- */

// Scripts emit ANSI color codes for terminals; the Output pane is a <pre>,
// so strip them to plain text.
function stripAnsi(text) {
  // eslint-disable-next-line no-control-regex
  return String(text).replace(/\x1b\[[0-9;]*m/g, "");
}

function appendOutput(text, ok) {
  text = stripAnsi(text);
  const out = el("action-output");
  if (!out.dataset.used) {
    out.textContent = "";
    out.dataset.used = "1";
  }
  const previous = Array.from(out.childNodes);
  const stamp = document.createElement("div");
  stamp.className = ok ? "ok-line" : "fail-line";
  stamp.textContent = `─ ${clock(new Date())} ─`;
  const body = document.createElement("div");
  body.textContent = text;
  out.replaceChildren(stamp, body, ...previous);
}

async function runAction(action, confirmation, button) {
  button.disabled = true;
  const label = button.textContent;
  button.textContent = "running…";
  try {
    const res = await fetch("/api/actions/run", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ name: action.name, confirmation }),
    });
    const data = await res.json();
    if (res.status === 428) {
      // dexbot2-core refused: confirmation did not cover the risk level.
      appendOutput(data.error, false);
      return false;
    }
    appendOutput(data.output ?? JSON.stringify(data), data.ok === true);
    return true;
  } catch (err) {
    appendOutput(`request failed: ${err}`, false);
    return false;
  } finally {
    button.disabled = false;
    button.textContent = label;
  }
}

function renderActions() {
  const list = el("action-list");
  const order = { safe: 0, confirm: 1, danger: 2 };
  const actions = [...state.actions].sort((a, b) => order[a.risk] - order[b.risk]);

  const items = actions.map((action) => {
    const li = document.createElement("li");
    li.className = `action risk-${action.risk}`;
    const script = action.args[0] || action.command;

    const head = document.createElement("div");
    head.className = "head";
    const btn = document.createElement("button");
    btn.className = "run";
    btn.textContent = action.name;
    const code = document.createElement("code");
    code.className = "script";
    code.textContent = script;
    const tag = document.createElement("span");
    tag.className = "risk-tag";
    tag.textContent = action.risk;
    head.append(btn, code, tag);
    li.appendChild(head);

    const desc = document.createElement("div");
    desc.className = "desc";
    desc.textContent = ACTION_COPY[action.name] || "";
    li.appendChild(desc);

    if (action.risk === "safe") {
      btn.addEventListener("click", () => runAction(action, "None", btn));
      return li;
    }

    // confirm / danger: arm panel, gate enforced again by the library.
    const panel = document.createElement("div");
    panel.className = "arm-panel";
    const note = document.createElement("p");
    const row = document.createElement("div");
    row.className = "arm-row";
    const go = document.createElement("button");
    go.className = "go";
    const cancel = document.createElement("button");
    cancel.className = "cancel";
    cancel.textContent = "cancel";

    if (action.risk === "confirm") {
      note.textContent = `Run ${script}?`;
      go.textContent = "run";
      row.append(go, cancel);
      go.addEventListener("click", async () => {
        if (await runAction(action, "Confirmed", go)) li.classList.remove("armed");
      });
    } else {
      note.textContent = `${ACTION_COPY[action.name] || script} Type DELETE to arm.`;
      const input = document.createElement("input");
      input.placeholder = "type DELETE";
      input.autocomplete = "off";
      input.spellcheck = false;
      go.textContent = "run";
      go.disabled = true;
      input.addEventListener("input", () => {
        go.disabled = input.value !== "DELETE";
      });
      input.addEventListener("keydown", (e) => {
        if (e.key === "Enter" && !go.disabled) go.click();
      });
      row.append(input, go, cancel);
      go.addEventListener("click", async () => {
        // Send what the operator typed — dexbot2-core validates the token.
        const ok = await runAction(action, { DangerToken: input.value }, go);
        if (ok) {
          li.classList.remove("armed");
          input.value = "";
          go.disabled = true;
        }
      });
      panel.appendChild(note);
      panel.appendChild(row);
      li.appendChild(panel);
      btn.addEventListener("click", () => {
        li.classList.toggle("armed");
        if (li.classList.contains("armed")) input.focus();
      });
      cancel.addEventListener("click", () => {
        li.classList.remove("armed");
        input.value = "";
        go.disabled = true;
      });
      return li;
    }

    panel.appendChild(note);
    panel.appendChild(row);
    li.appendChild(panel);
    btn.addEventListener("click", () => li.classList.toggle("armed"));
    cancel.addEventListener("click", () => li.classList.remove("armed"));
    return li;
  });

  list.replaceChildren(...items);
}

/* ---------- polling ---------- */

async function poll() {
  try {
    const res = await fetch("/api/overview");
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    state.snapshot = data.snapshot;
    state.grids = data.grids;
    state.pollFailures = 0;
    renderStatus();
    renderBots();
    renderLadder();
    renderLog();
  } catch (err) {
    state.pollFailures += 1;
    if (state.pollFailures >= 2) {
      el("status-runtime").innerHTML =
        `<span class="bad">connection lost — is dexbot2-webd still running?</span>`;
    }
  }
}

async function init() {
  // Delegated: the counter span is re-created on every poll render.
  el("status-runtime").addEventListener("click", (e) => {
    if (e.target.closest("#alerts-toggle")) {
      state.alertsOpen = !state.alertsOpen;
      renderAlerts();
    }
  });
  try {
    const res = await fetch("/api/actions");
    state.actions = await res.json();
    renderActions();
  } catch (err) {
    el("action-output").textContent = `failed to load action catalog: ${err}`;
  }
  await poll();
  setInterval(poll, POLL_MS);
}

init();

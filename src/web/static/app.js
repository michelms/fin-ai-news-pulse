/* Fin-AI News Pulse - dashboard client */

const state = {
  window: 3,
  theme: "ALL",
  region: "ALL",
  sentiment: "ALL",
  q: "",
  edition: "Morning Call",
  feed: [],
  clusters: [],
  themes: [],
  board: [],
  mood: {},
};

const $ = (sel) => document.querySelector(sel);
const esc = (s) =>
  String(s === null || s === undefined ? "" : s).replace(/[&<>"']/g, (c) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  })[c]);

function fmtNum(v) {
  if (v === null || v === undefined) return "n/d";
  const abs = Math.abs(v);
  let s;
  if (abs >= 1000) s = v.toFixed(0);
  else if (abs >= 100) s = v.toFixed(1);
  else s = v.toFixed(2);
  s = s.replace(/\B(?=(\d{3})+(?!\d))/g, ".");
  return s.replace(".", abs >= 1000 ? "." : ",");
}

function fmtPct(v) {
  if (v === null || v === undefined) return "n/d";
  return (v >= 0 ? "+" : "") + v.toFixed(2) + "%";
}

function toast(msg) {
  const el = document.createElement("div");
  el.className = "toast";
  el.textContent = msg;
  document.body.appendChild(el);
  setTimeout(() => el.remove(), 4200);
}

async function api(path, options = {}) {
  // Forward caller options (method, headers, body): dropping them turned
  // POST-only endpoints such as /editorial/generate and /news/refresh into
  // GET requests, which FastAPI answered with 405 Method Not Allowed.
  const res = await fetch(path, {
    ...options,
    headers: { Accept: "application/json", ...(options.headers || {}) },
  });
  if (!res.ok) throw new Error("HTTP " + res.status);
  return res.json();
}

/* ------------------------------------------------------------ rendering */
function renderBoard() {
  const el = $("#board");
  if (!state.board.length) {
    el.innerHTML = '<div class="quote unavailable"><div class="sym">MERCADO</div><div class="val">sem dados</div></div>';
    return;
  }
  el.innerHTML = state.board
    .map((q) => {
      // A rising VIX is risk-off, so it is coloured and ranked inverted.
      const inverted = q.kind === "vol";
      const raw = q.change_pct === null ? 0 : q.change_pct * (inverted ? -1 : 1);
      const dir = q.change_pct === null ? "flat" : raw > 0 ? "up" : raw < 0 ? "down" : "flat";
      const stale = q.status === "stale" ? " stale" : "";
      const unavail = q.status === "unavailable" ? " unavailable" : "";
      let spark = "";
      const hist = q.history || [];
      if (hist.length > 2) {
        const min = Math.min.apply(null, hist);
        const max = Math.max.apply(null, hist);
        const span = max - min || 1;
        const pts = hist
          .map((v, i) => {
            const x = (i / (hist.length - 1)) * 62;
            const y = 24 - ((v - min) / span) * 22;
            return x.toFixed(1) + "," + y.toFixed(1);
          })
          .join(" ");
        const stroke = dir === "up" ? "#2ecc71" : dir === "down" ? "#ff5f56" : "#6b7488";
        spark =
          '<svg class="spark" width="64" height="26" viewBox="0 0 64 26">' +
          '<polyline points="' + pts + '" fill="none" stroke="' + stroke + '" stroke-width="1.3"/></svg>';
      }
      const price = q.price === null ? "n/d" : fmtNum(q.price);
      return (
        '<div class="quote ' + dir + stale + unavail + '">' +
        '<div class="sym">' + esc(q.symbol) + "</div>" +
        '<div class="val">' + esc(price) + "</div>" +
        '<div class="chg">' + esc(fmtPct(q.change_pct)) + "</div>" + spark +
        "</div>"
      );
    })
    .join("");
}

function renderFilters() {
  const themes = state.themes || [];
  const counts = {};
  state.feed.forEach((a) => {
    counts[a.region] = (counts[a.region] || 0) + 1;
  });

  const mk = (group, items, key) => {
    const el = $("#f-" + group);
    el.innerHTML = items
      .map(
        (it) =>
          '<button class="filter' +
          (state[key] === it.value ? " active" : "") +
          '" data-group="' +
          group +
          '" data-value="' +
          esc(it.value) +
          '"><span>' +
          esc(it.label) +
          '</span><span class="n">' +
          (it.n === undefined ? "" : it.n) +
          "</span></button>"
      )
      .join("");
  };

  mk(
    "window",
    [
      { value: 3, label: "3 dias" },
      { value: 0, label: "Arquivo completo", n: "" },
    ],
    "window"
  );

  mk(
    "theme",
    [{ value: "ALL", label: "Todos os temas" }].concat(
      themes.map((t) => ({ value: t.theme, label: t.short || t.label, n: t.count }))
    ),
    "theme"
  );

  mk(
    "region",
    [
      { value: "ALL", label: "Todas as regiões" },
      { value: "BR", label: "Brasil", n: counts.BR || 0 },
      { value: "US", label: "Estados Unidos", n: counts.US || 0 },
      { value: "GLOBAL", label: "Global", n: counts.GLOBAL || 0 },
    ],
    "region"
  );

  mk(
    "sentiment",
    [
      { value: "ALL", label: "Todos" },
      { value: "Bullish", label: "Otimista" },
      { value: "Bearish", label: "Pessimista" },
      { value: "Neutral", label: "Neutro" },
    ],
    "sentiment"
  );
}

function storyCard(a, lead) {
  const sentClass =
    a.sentiment === "Bullish" ? "bull" : a.sentiment === "Bearish" ? "bear" : "neutral";
  const regionName = a.region === "BR" ? "Brasil" : a.region === "US" ? "EUA" : "Global";
  const tags = [];
  tags.push('<span class="tag region-' + a.region + '">' + regionName + "</span>");
  tags.push('<span class="tag">' + esc(a.theme_label) + "</span>");
  tags.push('<span class="tag ' + sentClass + '">' + esc(a.sentiment) + "</span>");
  (a.entities || []).slice(0, 4).forEach((e) => {
    tags.push('<span class="tag entity">' + esc(e) + "</span>");
  });
  if (a.corroboration_count > 1) {
    tags.push('<span class="tag corro">' + a.corroboration_count + " veículos</span>");
  }
  tags.push('<span class="tag">' + a.read_minutes + " min</span>");

  return (
    '<article class="story' +
    (lead ? " lead" : "") +
    '">' +
    '<div class="score"><div class="num">' +
    a.pulse_score.toFixed(0) +
    '</div><div class="lbl">pulse</div></div>' +
    "<div>" +
    '<h4><a href="' +
    esc(a.url) +
    '" target="_blank" rel="noopener">' +
    esc(a.title) +
    "</a></h4>" +
    '<div class="dek">' +
    esc(a.bullet_summary || a.executive_summary || "") +
    "</div>" +
    '<div class="tags">' +
    tags.join("") +
    "</div>" +
    "</div></article>"
  );
}

function renderFeed() {
  // The hero is the strongest story on screen, which is not always the newest
  // one - the feed list stays chronological, the headline does not.
  const lead = state.feed.slice().sort((a, b) => b.pulse_score - a.pulse_score)[0];
  const heroEl = $("#hero");
  if (lead) {
    heroEl.innerHTML =
      '<div class="hero">' +
      '<div class="kicker"> Manchete do dia · ' +
      esc(lead.source_name) +
      " · " +
      esc(lead.theme_label) +
      "</div>" +
      '<h2><a href="' + esc(lead.url) + '" target="_blank" rel="noopener">' + esc(lead.title) + "</a></h2>" +
      '<div class="dek">' + esc(lead.bullet_summary || lead.executive_summary || "") + "</div>" +
      '<div class="tags"><span class="tag">pulse ' + lead.pulse_score.toFixed(0) + "</span>" +
      '<span class="tag">impacto ' + lead.impact_score.toFixed(0) + "</span>" +
      (lead.corroboration_count > 1
        ? '<span class="tag corro">confirmado por ' + lead.corroboration_count + " veículos</span>"
        : "") +
      (lead.entities || []).slice(0, 5).map((e) => '<span class="tag entity">' + esc(e) + "</span>").join("") +
      "</div></div>";
  } else {
    heroEl.innerHTML = "";
  }

  const buckets = ["Today", "Yesterday", "2 Days Ago"];
  const names = { Today: "Notícias de hoje", Yesterday: "Ontem", "2 Days Ago": "Anteontem" };
  let html = "";
  let first = true;
  buckets.forEach((b) => {
    const items = state.feed.filter((a) => a.day_bucket === b);
    if (!items.length) return;
    html +=
      '<div class="day-head"><h3>' +
      names[b] +
      '</h3><span class="count">' +
      items.length +
      '</span><span class="rule"></span></div>';
    items.forEach((a) => {
      if (lead && a.article_id === lead.article_id) return;
      html += storyCard(a, first);
      first = false;
    });
    first = false;
  });
  if (!html) {
    html = '<div class="empty">Nenhuma história corresponde aos filtros atuais.</div>';
  }
  $("#feed").innerHTML = html;
}

function renderClusters() {
  const el = $("#clusters");
  const list = (state.clusters || []).filter((c) => c.corroboration > 1).slice(0, 8);
  if (!list.length) {
    el.innerHTML = '<div class="empty" style="padding:18px">Nenhuma história confirmada por múltiplos veículos ainda.</div>';
    return;
  }
  el.innerHTML = list
    .map(
      (c) =>
        '<div class="cluster"><div class="t">' +
        esc(c.title) +
        '</div><div class="src">' +
        c.corroboration +
        " veículos · " +
        esc(c.sources.join(", ")) +
        "</div></div>"
    )
    .join("");
}

function renderThemeHeat() {
  const el = $("#theme-heat");
  const list = (state.themes || []).slice(0, 9);
  if (!list.length) {
    el.innerHTML = '<div style="color:var(--text-faint);font-size:13px">Sem dados.</div>';
    return;
  }
  const max = Math.max.apply(
    null,
    list.map((t) => t.count)
  );
  el.innerHTML = list
    .map(
      (t) =>
        '<div style="margin-bottom:9px">' +
        '<div style="display:flex;justify-content:space-between;font-size:12.5px;margin-bottom:2px">' +
        '<span>' + esc(t.label) + "</span>" +
        '<span style="color:var(--text-faint)">' + t.count + " · " + t.pulse.toFixed(0) + "</span>" +
        "</div>" +
        '<div class="theme-bar"><i style="width:' + ((t.count / max) * 100).toFixed(0) + "%;background:" + esc(t.accent) + '"></i></div>' +
        "</div>"
    )
    .join("");
}

function mdToHtml(md) {
  if (!md) return "";
  const lines = String(md).split(/\r?\n/);
  let html = "";
  let i = 0;

  const inline = (s) =>
    esc(s)
      .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
      .replace(/(^|\s)_([^_]+)_/g, "$1<em>$2</em>")
      .replace(/`([^`]+)`/g, "<code>$1</code>")
      .replace(/\[([^\]]+)\]\(([^)]+)\)/g, '<a href="$2" target="_blank" rel="noopener">$1</a>');

  const cells = (r) => r.replace(/^\||\|$/g, "").split("|").map((c) => c.trim());

  while (i < lines.length) {
    const line = lines[i];
    if (/^\s*$/.test(line)) { i++; continue; }

    if (/^\|/.test(line)) {
      const rows = [];
      while (i < lines.length && /^\|/.test(lines[i])) { rows.push(lines[i]); i++; }
      const head = rows[0] ? cells(rows[0]) : [];
      const hasSep = rows[1] && /^\|[\s:|-]+\|?$/.test(rows[1]);
      const body = rows.slice(hasSep ? 2 : 1);
      html +=
        "<table><thead><tr>" +
        head.map((c) => "<th>" + inline(c) + "</th>").join("") +
        "</tr></thead><tbody>" +
        body
          .map((r) => "<tr>" + cells(r).map((c) => "<td>" + inline(c) + "</td>").join("") + "</tr>")
          .join("") +
        "</tbody></table>";
      continue;
    }

    const h = line.match(/^(#{1,4})\s+(.*)$/);
    if (h) {
      const lvl = Math.min(h[1].length, 3);
      html += "<h" + lvl + ">" + inline(h[2]) + "</h" + lvl + ">";
      i++;
      continue;
    }

    if (/^\s*[-*]\s+/.test(line)) {
      const items = [];
      while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
        items.push(lines[i].replace(/^\s*[-*]\s+/, ""));
        i++;
      }
      html += "<ul>" + items.map((t) => "<li>" + inline(t) + "</li>").join("") + "</ul>";
      continue;
    }

    if (/^\s*---+\s*$/.test(line)) { html += "<hr>"; i++; continue; }

    const para = [];
    while (
      i < lines.length &&
      !/^\s*$/.test(lines[i]) &&
      !/^(#{1,4})\s/.test(lines[i]) &&
      !/^\|/.test(lines[i]) &&
      !/^\s*[-*]\s+/.test(lines[i])
    ) {
      para.push(lines[i]);
      i++;
    }
    html += "<p>" + inline(para.join(" ")) + "</p>";
  }
  return html;
}

function renderColumn(md) {
  const el = $("#column");
  if (!md) {
    el.innerHTML = '<div style="color:var(--text-faint);font-size:13px">Nenhuma coluna gerada ainda. Use “Gerar coluna”.</div>';
    return;
  }
  el.innerHTML = mdToHtml(md);
}

/* -------------------------------------------------------------- actions */
function feedQuery() {
  const p = new URLSearchParams();
  if (state.theme !== "ALL") p.set("theme", state.theme);
  if (state.region !== "ALL") p.set("region", state.region);
  if (state.sentiment !== "ALL") p.set("sentiment", state.sentiment);
  if (state.q) p.set("q", state.q);
  p.set("window_days", String(state.window));
  p.set("limit", "120");
  return "/news/feed?" + p.toString();
}

async function loadFeed() {
  const el = $("#feed");
  el.innerHTML = '<div class="skeleton"></div><div class="skeleton"></div><div class="skeleton"></div><div class="skeleton"></div>';
  try {
    const feed = await api(feedQuery());
    state.feed = feed || [];
    const cl = await api("/news/clusters?window_days=" + state.window + "&limit=60");
    state.clusters = (cl && cl.clusters) || [];
    const th = await api("/news/themes?window_days=" + state.window);
    state.themes = (th && th.themes) || [];
    renderFeed();
    renderFilters();
    renderClusters();
    renderThemeHeat();
    $("#foot-stats").textContent =
      state.feed.length + " histórias em tela · " + state.themes.length + " temas";
  } catch (err) {
    el.innerHTML = '<div class="empty">Falha ao carregar o feed: ' + esc(err.message) + "</div>";
  }
}

async function loadBoard() {
  try {
    const data = await api("/market/board");
    state.board = (data && data.quotes) || [];
    state.mood = (data && data.mood) || {};
    renderBoard();
    const pill = $("#mood-pill");
    const tone = state.mood.tone || "—";
    pill.textContent = "Tom: " + tone;
    pill.className =
      "pill " + (tone === "Risk-On" ? "risk-on" : tone === "Risk-Off" ? "risk-off" : "");
  } catch (err) {
    $("#board").innerHTML = "";
  }
}

async function loadColumn() {
  try {
    const data = await api("/editorial/latest?edition_type=" + encodeURIComponent(state.edition));
    renderColumn(data.body_markdown);
  } catch (err) {
    renderColumn(null);
  }
}

async function generateColumn() {
  const btn = $("#btn-generate");
  btn.disabled = true;
  btn.textContent = "Gerando…";
  try {
    const data = await api("/editorial/generate?edition_type=" + encodeURIComponent(state.edition), {
      method: "POST",
    });
    renderColumn(data.body_markdown);
    toast(
      "Coluna " + state.edition + " gerada" + (data.provider !== "offline" ? " com " + data.provider : " no modo local")
    );
  } catch (err) {
    toast("Falha ao gerar a coluna: " + err.message);
  } finally {
    btn.disabled = false;
    btn.textContent = "Gerar coluna";
  }
}

/* ---------------------------------------------------------------- wiring */
document.addEventListener("click", async (ev) => {
  const filter = ev.target.closest(".filter");
  if (filter) {
    const group = filter.dataset.group;
    const value =
      group === "window" ? parseInt(filter.dataset.value, 10) : filter.dataset.value;
    state[group] = value;
    await loadFeed();
    return;
  }
  const editionBtn = ev.target.closest("[data-edition]");
  if (editionBtn) {
    state.edition = editionBtn.dataset.edition;
    document.querySelectorAll("[data-edition]").forEach((b) => b.classList.remove("primary"));
    editionBtn.classList.add("primary");
    await loadColumn();
  }
});

let searchTimer = null;
document.addEventListener("input", (ev) => {
  if (ev.target.id !== "search") return;
  clearTimeout(searchTimer);
  searchTimer = setTimeout(async () => {
    state.q = ev.target.value.trim();
    await loadFeed();
  }, 320);
});

document.addEventListener("DOMContentLoaded", () => {
  $("#btn-generate").addEventListener("click", generateColumn);
  $("#refresh-btn").addEventListener("click", async () => {
    const btn = $("#refresh-btn");
    btn.disabled = true;
    btn.textContent = "Atualizando…";
    try {
      const res = await api("/news/refresh", { method: "POST" });
      toast("Feeds atualizados: " + res.newly_inserted + " novas histórias de " + res.fetched);
      await loadFeed();
      await loadBoard();
    } catch (err) {
      toast("Falha na atualização: " + err.message);
    } finally {
      btn.disabled = false;
      btn.textContent = "Atualizar";
    }
  });

  fetch("/health")
    .then((r) => r.json())
    .then((h) => {
      const p = $("#provider-pill");
      p.textContent = "LLM: " + (h.llm_provider || "offline");
      p.className = "pill" + (h.llm_provider && h.llm_provider !== "none" ? " live" : "");
    })
    .catch(() => {});

  const tick = () => {
    const d = new Date();
    $("#clock-pill").textContent =
      d.toLocaleDateString("pt-BR", { day: "2-digit", month: "short" }) +
      " " +
      d.toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" });
  };
  tick();
  setInterval(tick, 30000);

  loadBoard();
  loadFeed();
  loadColumn();
});

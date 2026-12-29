"use strict";
const CLEAR_AFTER = 10000, GAP = 10000, OFFLINE_AFTER = 6000, HISTORY = 3600000;
const $ = id => document.getElementById(id);
const rows = new Map();
let lastSeen = 0, pointed = null;

const gb = bytes => (bytes / 2 ** 30).toFixed(1);

// Alerts once a value has stayed at its limit long enough, and clears only after
// it has stayed below for a while, so a value hovering at the limit alerts once.
function nextAlert(alert, value, limit, seconds, now) {
  const fresh = now - alert.at <= GAP;
  const high = value !== null && value >= limit;
  const since = fresh && high === alert.high ? alert.since : now;
  const held = now - since;
  const on = high ? alert.on || held >= seconds * 1000 : alert.on && held < CLEAR_AFTER;
  return { at: now, high, since, on };
}

// The page keeps each chart's readings itself; the server sends only the current ones.
function remember(history, now, values) {
  history.push([now, values]);
  while (history[0][0] < now - HISTORY || history[0][0] > now) history.shift();
}

// Lines in a 300 × 100 box, newest reading at the right. Missing readings leave a gap.
// One reading just before the chosen time is kept, so the line reaches the left edge.
const chartY = (value, max) => (100 - Math.min(value / max, 1) * 100).toFixed(1);
function segments(history, now, span, max, which) {
  const list = [];
  let before = -Infinity;
  for (const [time, values] of history) {
    if (values[which] === null) before = -Infinity;
    if (values[which] === null || time < now - span - GAP) continue;
    if (time - before > GAP) list.push([]);
    list.at(-1).push(`${(300 - (now - time) / span * 300).toFixed(1)} ${chartY(values[which], max)}`);
    before = time;
  }
  return list;
}

// The next 1, 2 or 5 × 10ⁿ MB/s. Never below 10, so an idle disk does not look busy.
function speedScale(fastest) {
  const power = 10 ** Math.floor(Math.log10(Math.max(fastest, 10)));
  return [1, 2, 5, 10].map(m => m * power).find(max => max >= fastest);
}

const percent = (name, value, limit, seconds, notify, detail) =>
  ({ name, value, limit, seconds, notify, detail, unit: "%", max: 100, text: v => `${v.toFixed(1)}%`, title: v => `${name} at ${v.toFixed(0)}%` });
const temperature = (name, value, limit, seconds) =>
  ({ name, value, limit, seconds, notify: true, unit: "°C", max: 120, text: v => `${v.toFixed(1)} °C`, title: v => `${name} at ${v.toFixed(0)} °C` });
const connection = (name, device) => ({
  name: `${name} connection`, value: device.drops, limit: 1, seconds: 0, notify: true, unit: "drops", max: 100, noChart: true,
  text: () => device.connected ? "Connected" : "Disconnected",
  title: v => `${name} dropped ${v} time${v > 1 ? "s" : ""} in 10 minutes`,
  detail: device.drops ? `${device.drops} drop${device.drops > 1 ? "s" : ""} in 10 min · last ${new Date(device.last).toLocaleTimeString()}` : "no drops in 10 min",
});

// Two devices with the same name become "Name" and "Name #2".
function named(devices) {
  const seen = {};
  return devices.map(d => {
    seen[d.name] = (seen[d.name] || 0) + 1;
    return [seen[d.name] > 1 ? `${d.name} #${seen[d.name]}` : d.name, d];
  });
}

function items(s) {
  const list = [
    percent("CPU", s.cpu, 90, 5, true),
    percent("RAM", s.ram[0] / s.ram[1] * 100, 90, 5, true, `${gb(s.ram[0])} / ${gb(s.ram[1])} GB`),
  ];
  for (const d of s.disks) {
    const speeds = ([read, write]) => `read ${read.toFixed(1)} · write ${write.toFixed(1)} MB/s`;
    const values = [d.read / 1e6, d.write / 1e6, d.busy];
    list.push({ ...percent(`Disk ${d.id}`, d.busy, 95, 30, true, speeds(values)), lines: { names: ["read", "write"], values, text: v => `busy ${v[2].toFixed(1)}% · ${speeds(v)}` } });
    list.push(temperature(`Disk ${d.id} temperature`, d.temp, 80, 30));
  }
  for (const [name, g] of named(s.gpus)) {
    list.push(percent(`${name} load`, g.load, 95, 30, false));
    list.push(percent(`${name} VRAM`, g.vram[0] / g.vram[1] * 100, 96, 5, true, `${gb(g.vram[0])} / ${gb(g.vram[1])} GB`));
    list.push(temperature(`${name} temperature`, g.temp, 85, 10));
  }
  if (s.devices) for (const [name, d] of named(s.devices)) list.push(connection(name, d));
  else list.push({ ...connection("Device", { drops: null }), name: "Device connections", detail: "Windows gave no plug events" });
  return list;
}

function savedSettings(name) {
  try { return JSON.parse(localStorage.getItem(name)) || {}; } catch { return {}; }
}

function addRow(item) {
  const tr = document.createElement("tr");
  const cells = Array.from({ length: 6 }, () => tr.insertCell());
  cells[0].textContent = item.name;
  const saved = savedSettings(item.name);
  const field = (cell, type, key, max) => {
    const input = document.createElement("input");
    input.type = type;
    input.ariaLabel = `${item.name}: ${key}`;
    if (type === "checkbox") input.checked = saved[key] ?? item[key];
    else Object.assign(input, { min: key === "limit" ? 1 : 0, max, value: saved[key] ?? item[key] });
    cell.append(input);
    return input;
  };
  if (!item.noChart) {
    const lines = (item.lines?.names || [""]).map((_, i) => `<path class="line s${i + 1}"/>`).join("");
    cells[2].innerHTML = `<div class="chart">${item.lines ? '<div class="scale left"><span>100%</span><span>0</span></div>' : ""}<svg viewBox="0 0 300 100" preserveAspectRatio="none"><path class="grid" d="M0 0H300M0 50H300M0 100H300"/><path class="area${item.lines ? " busy" : ""}"/><path class="at"/>${lines}<path class="cursor"/></svg><div class="scale"><span></span><span>0</span></div></div>`;
  }
  const detail = document.createElement("div");
  detail.className = "detail";
  cells[2].append(detail);
  const row = {
    tr, use: cells[1], detail, chart: cells[2].querySelector("svg"), scale: cells[2].querySelector(".scale:last-child span"), item, history: [],
    limit: field(cells[3], "number", "limit", item.max),
    seconds: field(cells[4], "number", "seconds", 3600),
    notify: field(cells[5], "checkbox", "notify"),
    alert: { at: 0, high: false, since: 0, on: false },
  };
  cells[3].prepend("Alert at ");
  cells[3].append(` ${item.unit}`);
  cells[4].prepend("for ");
  cells[4].append(" s");
  const label = document.createElement("label");
  label.append(row.notify, " Notify");
  cells[5].append(label);
  tr.onchange = () => {
    if (!row.limit.value || !row.limit.checkValidity()) row.limit.value = item.limit;
    if (!row.seconds.value || !row.seconds.checkValidity()) row.seconds.value = item.seconds;
    localStorage.setItem(item.name, JSON.stringify({ limit: +row.limit.value, seconds: +row.seconds.value, notify: row.notify.checked }));
    draw(row);
  };
  if (row.chart) {
    row.chart.onpointermove = e => { pointed = { row, x: e.clientX }; showTip(); };
    row.chart.onpointerleave = () => { pointed = null; showTip(); };
  }
  rows.set(item.name, row);
  return row;
}

function draw(row) {
  if (!row.chart) return;
  const { item, history, chart } = row, span = view.minutes * 60000;
  const path = (name, d) => chart.querySelector(name).setAttribute("d", d);
  const shown = history.filter(([time]) => time >= lastSeen - span);
  const max = item.lines ? speedScale(Math.max(0, ...shown.flatMap(([, [read, write]]) => [read, write]))) : item.max;
  row.scale.textContent = item.lines ? `${max} MB/s` : item.unit === "%" ? `${max}%` : `${max} ${item.unit}`;
  path(".at", `M0 ${chartY(+row.limit.value, item.max)}H300`);
  // The area is the value the alert is about. A disk's speed lines have a scale of their own.
  const areas = segments(history, lastSeen, span, item.max, item.lines ? item.lines.names.length : 0);
  path(".area", areas.map(p => `M${p[0].split(" ")[0]} 100L${p.join("L")}V100Z`).join(""));
  for (const i of (item.lines?.names || [""]).keys()) {
    const parts = segments(history, lastSeen, span, max, i);
    path(`.s${i + 1}`, parts.map(p => `M${p.join("L")}`).join(""));
  }
  if (pointed?.row === row) showTip();
}

// The reading nearest to the pointer, with its time.
function showTip() {
  const tip = $("tip");
  for (const cursor of document.querySelectorAll(".cursor[d]")) cursor.removeAttribute("d");
  tip.hidden = true;
  if (!pointed) return;
  const { row, x } = pointed, { item } = row, box = row.chart.getBoundingClientRect(), span = view.minutes * 60000;
  const time = lastSeen - (box.right - x) / box.width * span;
  const readings = row.history.filter(([at, values]) => at >= lastSeen - span && !values.includes(null));
  if (!readings.length) return;
  const [at, values] = readings.reduce((a, b) => Math.abs(b[0] - time) < Math.abs(a[0] - time) ? b : a);
  row.chart.querySelector(".cursor").setAttribute("d", `M${300 - (lastSeen - at) / span * 300} 0V100`);
  const clock = new Date(at).toLocaleTimeString();
  tip.textContent = `${item.lines ? item.lines.text(values) : item.text(values[0])} · ${clock} · alert at ${row.limit.value} ${item.unit}`;
  tip.hidden = false;
  tip.style.left = `${Math.max(8, Math.min(x, document.documentElement.clientWidth - tip.offsetWidth - 8))}px`;
  tip.style.top = `${Math.max(0, box.top - tip.offsetHeight - 6)}px`;
}

// Names the lines of a chart next to a short stroke of their colour.
function showDetail(row, item) {
  row.detail.textContent = item.detail || "";
  if (!item.lines) return;
  const parts = item.lines.names.map((name, i) => {
    const part = document.createElement("span");
    part.className = `key s${i + 1}`;
    part.textContent = `${name} ${item.lines.values[i].toFixed(1)}`;
    return part;
  });
  const busy = document.createElement("span");
  busy.className = "key busy";
  busy.textContent = "busy";
  row.detail.replaceChildren(...parts, "MB/s", busy);
}

function show(sample) {
  const now = Date.now();
  lastSeen = now;
  const list = items(sample);
  for (const item of list) {
    const row = rows.get(item.name) || addRow(item);
    if (!row.tr.isConnected) $("rows").append(row.tr);
    row.use.textContent = item.value === null ? "n/a" : item.text(item.value);
    showDetail(row, item);
    row.item = item;
    remember(row.history, now, item.lines?.values || [item.value]);
    draw(row);
    const was = row.alert.on;
    row.alert = nextAlert(row.alert, item.value, +row.limit.value, +row.seconds.value, now);
    row.tr.className = row.alert.on ? "alert" : "";
    if (row.alert.on && !was && row.notify.checked) notify(item);
  }
  const names = new Set(list.map(i => i.name));
  for (const [name, row] of rows) if (!names.has(name)) row.tr.remove();
  setStatus(true);
}

function notify(item) {
  if (window.isSecureContext && Notification.permission === "granted")
    new Notification(item.title(item.value), { body: item.detail || "Over its limit" });
}

function setStatus(online) {
  document.body.className = online ? "" : "offline";
  const time = lastSeen ? new Date(lastSeen).toLocaleTimeString() : "never";
  $("status").textContent = online ? `Live · updated ${time}` : `OFFLINE · last update ${time}`;
  const alerting = [...rows.values()].some(r => r.tr.isConnected && r.alert.on);
  document.title = !online ? "OFFLINE · PC monitor" : alerting ? "(!) PC monitor" : "PC monitor";
}

function setUpNotifications() {
  if (!window.isSecureContext) {
    $("hint").textContent = `Notifications are blocked on plain http pages. In Chrome on this computer, open chrome://flags/#unsafely-treat-insecure-origin-as-secure, add ${location.origin}, choose Enabled and relaunch.`;
    return;
  }
  const refresh = () => {
    $("allow").hidden = Notification.permission !== "default";
    $("hint").textContent = { granted: "Notifications are on.", denied: "Notifications are blocked in this browser's site settings.", default: "" }[Notification.permission];
  };
  $("allow").onclick = () => Notification.requestPermission().then(refresh);
  refresh();
}

// Both settings change only what this browser draws.
const VIEW = { minutes: 1, columns: 3 };
const view = { ...VIEW, ...savedSettings("view") };
function applyView() {
  for (const key in VIEW) $(key).value = view[key];
  $("rows").style.setProperty("--columns", view.columns);
  for (const row of rows.values()) draw(row);
}
for (const key in VIEW) $(key).onchange = () => {
  view[key] = $(key).value && $(key).checkValidity() ? +$(key).value : VIEW[key];
  localStorage.setItem("view", JSON.stringify(view));
  applyView();
};
applyView();

setUpNotifications();
let stream, opened;
connect();
setInterval(() => {
  const now = Date.now();
  if (now - lastSeen <= OFFLINE_AFTER) return;
  setStatus(false);
  if (now - opened > OFFLINE_AFTER) connect();
}, 1000);

// The browser reconnects by itself only when it notices the break. After sleep or a
// Wi-Fi drop the old connection can stay silent for minutes, so it is replaced.
function connect() {
  stream?.close();
  opened = Date.now();
  stream = new EventSource("/stream");
  stream.onmessage = e => show(JSON.parse(e.data));
  stream.onerror = () => setStatus(false);
}

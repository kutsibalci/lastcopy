"use strict";
const { invoke } = window.__TAURI__.core;
const $ = id => document.getElementById(id);

let lang = navigator.language.toLowerCase().startsWith("tr") ? "tr" : "en";
try { lang = localStorage.getItem("lang") || lang; } catch {}
let t = TEXT[lang];
let state = null;      // last answer of `home`
let running = null;    // source being scanned
let queue = [];        // sources waiting for a scan
let view = null;       // open tab
let simple = true;     // the first page, without the other tools
let news = "";         // what the last backup did
let choices = [];      // what the compare and backup lists offer
let target = null;     // chosen backup folder
let hideJunk = true;   // leave out files made by programs
try { hideJunk = localStorage.getItem("hideJunk") !== "no"; } catch {}

const num = n => new Intl.NumberFormat(lang).format(n);
function size(b) {
  const units = ["byte", "kilobyte", "megabyte", "gigabyte", "terabyte"];
  let i = 0;
  while (b >= 1000 && i < 4) { b /= 1000; i++; }
  return new Intl.NumberFormat(lang, { style: "unit", unit: units[i], maximumFractionDigits: i ? 1 : 0 }).format(b);
}
function ago(sec) {
  const s = Math.max(0, Date.now() / 1000 - sec);
  const f = new Intl.RelativeTimeFormat(lang, { numeric: "auto" });
  if (s < 3600) return f.format(-Math.floor(s / 60), "minute");
  if (s < 86400) return f.format(-Math.floor(s / 3600), "hour");
  return f.format(-Math.floor(s / 86400), "day");
}
function el(tag, props = {}, ...kids) {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...kids);
  return e;
}

/** Every disk keeps one colour, so it is recognised across the app. */
function colour(disk) {
  let map = {};
  try { map = JSON.parse(localStorage.getItem("colours")) || {}; } catch {}
  const disks = [...new Set(state.sources.map(s => s.disk))];
  if (disks.some(d => map[d] == null)) {
    map = Object.fromEntries(disks.filter(d => map[d] != null).map(d => [d, map[d]]));
    for (const d of disks) {
      if (map[d] != null) continue;
      const used = Object.values(map);
      const free = [0, 1, 2, 3, 4, 5, 6, 7].find(c => !used.includes(c));
      map[d] = free ?? disks.indexOf(d) % 8;
    }
    try { localStorage.setItem("colours", JSON.stringify(map)); } catch {}
  }
  return "c" + map[disk];
}
/** Gives a disk the next colour, for people who match it to the real thing. */
function nextColour(disk) {
  const now = Number(colour(disk).slice(1));
  try {
    const map = JSON.parse(localStorage.getItem("colours")) || {};
    map[disk] = (now + 1) % 8;
    localStorage.setItem("colours", JSON.stringify(map));
  } catch {}
  refresh().catch(fail);
}
const icon = path => `<svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="${path}"/></svg>`;
const FOLDER = icon("M3 6h6l2 2h10v11H3z");
const REFRESH = icon("M20 11a8 8 0 1 0-2 6M20 5v6h-6");
const CHEVRON = icon("M8 10l4 4 4-4");
const openDisks = new Set();
const DISK_ICON = '<svg viewBox="0 0 30 30" aria-hidden="true"><rect x="3" y="5" width="24" height="20" rx="4" /><circle cx="21.5" cy="19.5" r="2" fill="#fff"/><path d="M8 19.5h7" stroke="#fff" stroke-width="2" stroke-linecap="round"/></svg>';

/** Shows a dialog; resolves to true when the main button is used. */
function ask({ title, body, yes, no }) {
  const d = $("dialog");
  $("dTitle").textContent = title;
  $("dBody").replaceChildren(...body);
  $("dNo").textContent = no || "";
  $("dNo").hidden = !no;
  $("dYes").textContent = yes || "";
  $("dYes").hidden = !yes;
  d.returnValue = "";
  d.showModal();
  d.scrollTop = 0;
  const input = $("dBody").querySelector("input");
  (input || $(yes ? "dYes" : "dNo")).focus();
  input?.select();
  return new Promise(done => { d.onclose = () => done(d.returnValue === "yes"); });
}
const para = (text, className = "") => el("p", { textContent: text, className });
const explain = e => (t["e_" + e.code] || t.e_other)(e.name, e.text || String(e));
const fail = e => ask({ title: t.errTitle, body: [para(explain(e))], yes: t.ok });

function reason(r) {
  if (r.startsWith("disks ")) return t.onlyDisks(num(r.slice(6)));
  return { "stored online only": t.cloud, "changed while being read": t.changed,
           "file name is not valid Unicode": t.unicode,
           "other version in backup": t.otherVersion,
           "same place": t.samePlace, "content changed by itself, may be damaged": t.damagedRow }[r] || r;
}

/** Shows a few files; the rest on request. */
function table(data, first = 8) {
  const box = el("div", { className: "rows" });
  const line = r => {
    const src = state.sources.find(s => s.name === r.source);
    const cut = Math.max(r.path.lastIndexOf("/"), r.path.lastIndexOf("\\")) + 1;
    const where = [r.path.slice(0, cut), r.reason && reason(r.reason)].filter(Boolean).join(" – ");
    const chip = src ? [el("span", { className: "chip " + colour(src.disk), textContent: src.disk, title: src.disk })] : [];
    const open = el("button", { className: "quiet only-icon", innerHTML: FOLDER, title: t.open, type: "button" });
    open.setAttribute("aria-label", `${t.open}: ${r.path}`);
    open.onclick = () => invoke("reveal", { source: r.source, path: r.path }).catch(e => {
      if ($("dialog").open) $("dialog").close();
      fail(e);
    });
    return el("div", { className: "row" },
      el("div", { className: "file" },
        el("span", { textContent: r.path.slice(cut) || src?.root || "" }),
        el("small", { title: r.path }, ...chip, el("span", { textContent: where }))),
      el("span", { className: "size", textContent: r.size == null ? "" : size(r.size) }),
      open);
  };
  const beyond = data.total > data.rows.length ? [para(t.more(num(data.total - data.rows.length)), "note")] : [];
  box.append(...data.rows.slice(0, first).map(line));
  if (data.rows.length > first) {
    const more = el("button", { className: "quiet more", type: "button", textContent: t.showAll(num(data.total - first)) });
    more.onclick = () => more.replaceWith(...data.rows.slice(first).map(line), ...beyond);
    box.append(more);
  } else box.append(...beyond);
  return box;
}

function drawDisks() {
  const disks = new Map();
  for (const s of state.sources) disks.set(s.disk, [...(disks.get(s.disk) || []), s]);
  $("disks").replaceChildren(...[...disks].map(([disk, sources]) => {
    const card = el("section", { className: "disk " + colour(disk) });
    const isOpen = openDisks.has(disk);
    const toggle = el("button", { className: "quiet name" });
    const undone = sources.find(s => !s.complete);
    const when = undone ? undone.last_scan || undone.name === running ? t.unfinished : t.never : ago(Math.min(...sources.map(s => s.last_scan)));
    toggle.append(el("span", {}, el("h3", { textContent: disk }), el("small", { textContent: when })), el("i", { innerHTML: CHEVRON }));
    toggle.setAttribute("aria-expanded", isOpen);
    toggle.onclick = () => { isOpen ? openDisks.delete(disk) : openDisks.add(disk); drawDisks(); };
    const scan = el("button", { className: "quiet only-icon", innerHTML: REFRESH, title: undone ? t.scan : t.rescan,
      disabled: sources.some(s => s.name === running || queue.includes(s.name)) });
    scan.setAttribute("aria-label", `${scan.title}: ${disk}`);
    scan.onclick = () => enqueue(sources.map(s => s.name));
    const paint = el("button", { className: "paint", innerHTML: DISK_ICON, title: t.paint });
    paint.setAttribute("aria-label", `${t.paint}: ${disk}`);
    paint.onclick = () => nextColour(disk);
    card.append(el("div", { className: "top" }, paint, toggle, scan));
    if (!isOpen) return card;

    const body = el("div", { className: "body" });
    for (const s of sources) {
      const drop = el("button", { className: "quiet x", textContent: "×", title: t.forget, disabled: !!running });
      drop.setAttribute("aria-label", `${t.forget}: ${s.root}`);
      drop.onclick = async () => {
        if (!await ask({ title: t.forgetTitle, body: [para(t.forgetBody(s.root))], yes: t.forget, no: t.cancel })) return;
        await invoke("forget", { name: s.name }).catch(fail);
        refresh();
      };
      body.append(el("div", { className: "source" }, el("span", { textContent: s.personal ? t.noPrograms(s.root) : s.root, title: s.root }), drop));
    }
    const place = el("button", { textContent: sources[0].place ? t.placeSet(sources[0].place) : t.placeNone });
    place.onclick = () => askPlace(disk, sources[0].place);
    const wipe = el("button", { textContent: t.wipe, disabled: !!running });
    wipe.onclick = () => verdict(disk);
    body.append(el("div", { className: "buttons" }, wipe, place));
    card.append(body);
    return card;
  }));
  return disks;
}

async function askPlace(disk, now) {
  const input = el("input", { value: now || "", id: "place", maxLength: 40 });
  input.setAttribute("list", "placeList");
  const known = new Set([...state.sources.map(s => s.place).filter(Boolean), ...t.places2]);
  const list = el("datalist", { id: "placeList" }, ...[...known].map(value => el("option", { value })));
  const label = el("label", { htmlFor: "place", textContent: t.placeLabel });
  if (!await ask({ title: t.placeTitle(disk), body: [label, input, list, para(t.placeHelp, "note")], yes: t.saveIt, no: t.cancel })) return;
  await invoke("set_place", { disk, place: input.value }).catch(fail);
  refresh();
}

/** This computer: every folder on the disks that the one-click check added. */
function mine() {
  const disks = new Set(state.sources.filter(s => s.personal).map(s => s.disk));
  return state.sources.filter(s => disks.has(s.disk));
}

/** One question, one answer, one button. */
async function drawHome() {
  const here = mine();
  const ready = here.length > 0 && here.every(s => s.complete);
  const d = ready ? await invoke("loss") : null;
  const lost = d ? d.kinds.reduce((n, k) => n + k.files.total, 0) : 0;
  const bytes = d ? d.kinds.reduce((n, k) => n + k.bytes, 0) : 0;
  const others = state.sources.filter(s => !here.includes(s) && s.last_scan);
  $("home").hidden = !!running;
  $("home").className = !ready ? "" : lost ? "risk" : "safe";
  $("homeHead").textContent = !ready ? t.question : !d.total ? t.nothingHere : lost ? t.lose(num(lost), lost === 1) : t.allSafe;
  const seen = [...new Set(others.map(s => s.disk))];
  $("homeNote").textContent = !ready ? t.questionNote
    : news || (!d.total ? "" : lost ? others.length ? t.loseNote(size(bytes)) : t.noDiskYet(size(bytes)) : t.allSafeNote(seen.join(", ")));
  $("lost").replaceChildren(...(d ? d.kinds : []).map(k => {
    const row = el("details", {}, el("summary", {},
      el("span", { className: "name", textContent: t.count[k.kind](num(k.files.total), k.files.total === 1) }),
      el("span", { className: "size", textContent: size(k.bytes) })));
    row.ontoggle = () => { if (row.open && row.children.length === 1) row.append(table(k.files)); };
    return row;
  }));
  $("save").hidden = !lost;
  $("check").textContent = ready ? t.checkAgain : t.check;
  $("check").className = ready ? "" : "main";
  const more = [];
  if (!ready) more.push(para(t.promise, "note"));
  else {
    more.push(para(t.lastCheck(ago(Math.min(...here.map(s => s.last_scan)))), "note"));
    if (d.repeated_bytes >= 1e6) {
      const open = el("button", { className: "quiet", textContent: t.see });
      open.onclick = () => openTools("same");
      more.push(el("p", { className: "note" }, t.extraCopies(size(d.repeated_bytes)) + " ", open));
    }
    const bad = await Promise.all([...new Set(here.map(s => s.disk))].map(disk => invoke("issues", { disk })));
    const rows = bad.flatMap(b => b.rows);
    const total = bad.reduce((n, b) => n + b.total, 0);
    if (total) {
      const row = el("details", {}, el("summary", {}, el("span", { className: "name", textContent: t.unread(num(total)) })));
      row.ontoggle = () => { if (row.open && row.children.length === 1) row.append(table({ total, rows })); };
      more.push(row);
    }
  }
  $("homeMore").replaceChildren(...more);
}

function openTools(tab) {
  simple = false;
  if (tab) view = tab;
  return refresh().catch(fail);
}

/** Looks for this computer's files, without asking for folders. */
async function check() {
  if (running) return;
  news = "";
  try {
    const names = await invoke("add_computer", { label: t.thisPc });
    await refresh();
    await scanAll([...new Set([...names, ...mine().map(s => s.name)])]);
  } catch (e) { fail(e); }
}

/** Lets the user choose a connected disk. Null when they give up. */
async function chooseDrive() {
  let picked = null;
  const list = el("div", { className: "drives" });
  const close = value => { picked = value; $("dialog").close("yes"); };
  let shown = "";
  const draw = async () => {
    const all = await invoke("drives");
    if (JSON.stringify(all) === shown) return;
    shown = JSON.stringify(all);
    list.replaceChildren(...all.map(d => {
      const b = el("button", { type: "button", className: "drive" },
        el("strong", { textContent: d.label ? `${d.label} (${d.path})` : d.path }),
        el("small", { textContent: d.free == null ? "" : t.planFree(size(d.free)) }));
      b.onclick = () => close({ drive: d });
      return b;
    }));
    if (!all.length) list.replaceChildren(para(t.plugDisk));
  };
  await draw();
  // A disk that is plugged in now appears by itself.
  const timer = setInterval(() => draw().catch(() => {}), 2500);
  const other = el("button", { type: "button", className: "quiet", textContent: t.otherFolder });
  other.onclick = () => close({ folder: true });
  await ask({ title: t.whichDisk, body: [list, el("div", {}, other)], no: t.cancel });
  clearInterval(timer);
  if (!picked) return null;
  return picked.drive ? invoke("use_drive", { path: picked.drive.path }) : invoke("pick_target");
}

/** Copies what no other disk holds to a disk that the user chooses. */
async function saveToDisk() {
  if (running) return;
  try {
    const to = await chooseDrive();
    if (!to) return;
    const sources = mine().map(s => s.name);
    const args = { sources, target: to.path, mode: "missing" };
    if ((await invoke("plan", args)).same_disk) {
      return await ask({ title: t.errTitle, body: [para(t.planSame)], yes: t.ok });
    }
    // The disk is read first: what is on it already needs no copy.
    if (!to.covered_by) {
      const taken = new Set(state.sources.map(s => s.disk));
      const name = to.label || to.path;
      let disk = to.known_disk || name;
      for (let n = 2; !to.known_disk && taken.has(disk); n++) disk = `${name} ${n}`;
      to.covered_by = await invoke("add", { path: to.path, disk });
    }
    await refresh();
    const hourAgo = Date.now() / 1000 - 3600;
    const old = mine().filter(s => !(s.last_scan > hourAgo)).map(s => s.name);
    if (!await scanAll([...old, to.covered_by])) return;
    const disk = state.sources.find(s => s.name === to.covered_by).disk;
    const p = await invoke("plan", args);
    if (!p.files) return;
    if (p.free != null && p.free < p.bytes) {
      return await ask({ title: t.errTitle, body: [para(t.planSpace), para(`${t.need(size(p.bytes))} ${t.planFree(size(p.free))}`, "note")], yes: t.ok });
    }
    const body = [para(`${disk}, ${size(p.bytes)}`), para(t.backupLead, "note")];
    if (await ask({ title: t.copyThese(num(p.files), p.files === 1), body, yes: t.copyNow, no: t.cancel })) await copyMissing(args, disk, to.covered_by);
  } catch (e) { fail(e); }
}

async function copyMissing(args, disk, place) {
  begin("backup", t.copyingTo(disk));
  let done, problem;
  try { done = await invoke("backup", { ...args, disk }); } catch (e) { problem = e; }
  end();
  if (problem) {
    await refresh();
    if (problem.code !== "cancelled") fail(problem);
    return;
  }
  // Reading the copies back is what makes them count.
  if (!await scanAll([place])) return;
  news = done.copied ? t.copied(num(done.copied), disk, done.copied === 1) : "";
  await refresh();
  if (done.failed.total) await ask({ title: t.failed(num(done.failed.total)), body: [table(done.failed)], yes: t.ok });
}

async function refresh() {
  state = await invoke("home", { all: !hideJunk });
  const disks = drawDisks();
  const any = state.sources.length > 0;
  $("tools").hidden = !any;
  if (!any) simple = true;
  document.body.classList.toggle("simple", simple);
  $("pc").hidden = state.sources.some(s => s.personal);
  if (simple) {
    await drawHome();
    return drawPending();
  }
  view ??= state.rules ? "protect" : "single";
  drawChoices(disks);
  drawSummary(disks);
  await drawView();
  await drawPending();
}

function drawSummary(disks) {
  const scanned = state.single + state.safe > 0;
  $("headline").textContent = !scanned ? t.nothing : state.single ? t.single(num(state.single), state.single === 1) : t.noneSingle;
  $("headline").className = scanned && !state.single ? "big good" : state.single ? "big bad" : "big";
  const files = state.single + state.safe;
  $("split").hidden = $("legend").hidden = !scanned;
  // Even one file at risk stays visible.
  $("splitSingle").style.width = state.single ? `max(6px, ${state.single / files * 100}%)` : "0";
  $("splitSingle").hidden = !state.single;
  $("legendOne").textContent = t.legendOne(num(state.single), size(state.single_bytes));
  $("legendTwo").textContent = t.legendTwo(num(state.safe), size(state.safe_bytes));
  $("detail").textContent = state.unreadable ? t.detailBad(num(state.unreadable)) : "";
  $("hint").textContent = t.oneDisk;
  $("hint").hidden = disks.size !== 1;

  const before = $("filter").value;
  const options = [["", t.allDisks], ...[...disks.keys()].map(d => ["d:" + d, d])];
  if (state.unreadable) options.push(["bad", t.unreadable]);
  $("filter").replaceChildren(...options.map(([value, text]) => el("option", { value, textContent: text })));
  $("filter").value = options.some(o => o[0] === before) ? before : "";
}

/** Fills the lists with every disk and, on shared disks, every folder. */
function drawChoices(disks) {
  choices = [];
  for (const [disk, sources] of disks) {
    choices.push({ label: disk, names: sources.map(s => s.name) });
    if (sources.length > 1) for (const s of sources) choices.push({ label: `${disk} › ${s.root}`, names: [s.name] });
  }
  for (const [id, first] of [["cmpA", 0], ["cmpB", 1], ["bakFrom", 0], ["hltFrom", 0]]) {
    const before = $(id).value;
    $(id).replaceChildren(...choices.map(c => el("option", { value: c.label, textContent: c.label })));
    $(id).value = choices.some(c => c.label === before) ? before : choices[Math.min(first, choices.length - 1)].label;
  }
}
const chosen = id => choices.find(c => c.label === $(id).value);

async function drawView() {
  for (const v of document.querySelectorAll(".view")) v.hidden = v.id !== "view-" + view;
  for (const b of $("tabs").children) b.setAttribute("aria-current", b.dataset.view === view ? "page" : "false");
  $("tabHealth").textContent = t.tabHealth(state.damaged);
  if (view === "protect") await drawRules();
  if (view === "health" && !running) await drawDamage();
  if (view === "single") await drawList();
  if (view === "same") await drawGroups();
  $("cmpGo").disabled = $("bakGo").disabled = $("bakPick").disabled = $("hltGo").disabled = !!running;
  $("bakTo").textContent = target ? target.path : t.noTarget;
}

async function drawRules() {
  const rules = await invoke("protection");
  const seen = rules.filter(r => r.total);
  // One file can fall short of several rules, so report the worst rule.
  const worst = Math.max(0, ...rules.map(r => r.unmet.total));
  $("proHead").textContent = !rules.length ? t.proStart : worst ? t.proBad(num(worst)) : seen.length ? t.proGood : t.proEmpty;
  $("proHead").className = "big " + (worst ? "bad" : seen.length ? "good" : "plain");
  const month = Date.now() / 1000 - 30 * 86400;
  const old = new Map(state.sources.filter(s => s.last_scan && s.last_scan < month).map(s => [s.disk, s.last_scan]));
  $("proNote").textContent = rules.length ? [...old].map(([d, w]) => t.oldDisk(d, ago(w))).join(" ") : t.proStartNote;
  $("rules").replaceChildren(...rules.map(r => {
    const drop = el("button", { className: "quiet", textContent: t.dropRule });
    drop.onclick = () => invoke("remove_rule", { id: r.id }).then(refresh).catch(fail);
    const bad = r.unmet.total;
    const card = el("section", { className: "rule" },
      el("div", { className: "line" }, el("h3", { textContent: t.rule(t.kinds[r.kind], r.copies, r.apart) }), drop),
      para(!r.total ? t.proEmpty : bad ? t.ruleBad(num(bad), num(r.total), size(r.unmet_bytes)) : t.ruleGood(num(r.total)), !r.total ? "note" : bad ? "bad" : "good"));
    if (r.total) {
      const done = el("span");
      done.style.width = `${(r.total - bad) / r.total * 100}%`;
      card.append(el("div", { className: "meter" }, done));
    }
    if (bad) {
      const go = el("button", { textContent: t.toBackup });
      go.onclick = () => show("backup");
      const more = el("details", {}, el("summary", {}, el("span", { className: "name", textContent: t.showMissing })));
      more.ontoggle = () => { if (more.open && more.children.length === 1) more.append(table(r.unmet)); };
      card.append(el("div", {}, go), more);
    }
    return card;
  }));
  const kind = $("ruleKind").value || "photo";
  $("ruleKind").replaceChildren(...Object.entries(t.kinds).map(([value, text]) => el("option", { value, textContent: text })));
  $("ruleKind").value = kind;
  [...$("ruleCopies").options].forEach((o, i) => { o.value = i + 2; o.textContent = t.onDisks(i + 2); });
}

async function drawDamage(checked) {
  const all = await invoke("damaged");
  const parts = [];
  if (all.length) parts.push(big(t.healthBad(num(all.length)), "bad"), para(t.healthBadNote));
  else if (checked) parts.push(big(t.healthGood, "good"));
  for (const d of all) {
    const ok = el("button", { className: "quiet", textContent: t.intended });
    ok.onclick = () => invoke("accept_change", { source: d.source, path: d.path }).then(refresh).catch(fail);
    // A good copy in the same folder means it was restored already.
    const folder = p => p.slice(0, Math.max(p.lastIndexOf("/"), p.lastIndexOf("\\")) + 1);
    const beside = d.healthy.rows.find(h => h.source === d.source && folder(h.path) === folder(d.path));
    const fix = el("button", { textContent: t.restore, disabled: !!running });
    fix.onclick = () => restore(d);
    const action = beside ? [para(t.restored(beside.path.slice(folder(beside.path).length)))] : d.healthy.total ? [fix] : [];
    parts.push(el("section", { className: "rule" },
      table({ total: 1, rows: [{ source: d.source, path: d.path, size: d.size, reason: null }] }),
      para(d.healthy.total ? t.healthy(num(d.healthy.total)) : t.noHealthy, d.healthy.total ? "good" : "bad"),
      ...(d.healthy.total ? [table(d.healthy)] : []), ...(beside ? action : []), el("div", { className: "buttons" }, ...(beside ? [] : action), ok)));
  }
  $("hltOut").replaceChildren(...parts);
}

async function restore(d) {
  $("hltOut").replaceChildren();
  begin("restore", t.restoring);
  let problem = null;
  try { await invoke("restore", { source: d.source, path: d.path, label: t.restoreLabel }); } catch (e) { problem = e; }
  end();
  if (!problem) await scanOne(d.source);
  await refresh();
  if (problem && problem.code !== "cancelled") fail(problem);
}

async function checkHealth() {
  const names = chosen("hltFrom").names;
  const first = state.sources.some(s => names.includes(s.name) && !s.last_scan);
  $("hltOut").replaceChildren();
  if (!await scanAll(names, true)) return;
  await drawDamage(true);
  if (first) $("hltOut").append(para(t.healthNew, "note"));
  const bad = await invoke("issues", { disk: state.sources.find(s => s.name === names[0]).disk });
  $("hltOut").append(...section(t.listBad, bad));
}

async function drawGroups() {
  const search = $("search").value;
  const g = await invoke("groups", { search, all: !hideJunk });
  if (search !== $("search").value) return; // a newer search is on its way
  drawJunk("same", search.trim() ? 0 : g.hidden);
  $("sameHead").textContent = search.trim() ? t.found(num(g.total)) : g.total ? t.same(num(g.total), g.total === 1) : t.sameNone;
  $("sameNote").textContent = !search.trim() && g.total ? t.sameNote(size(g.repeated_bytes)) : "";
  const box = g.groups.map(x => {
    const path = x.places.rows[0].path;
    const name = path.slice(Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1);
    const d = el("details", {}, el("summary", {},
      el("span", { className: "name", textContent: name }),
      el("small", { textContent: t.places(num(x.places.total), num(x.disks)) }),
      el("span", { className: "size", textContent: size(x.size) })));
    d.ontoggle = () => { if (d.open && d.children.length === 1) d.append(table(x.places)); };
    return d;
  });
  if (g.total > g.groups.length) box.push(para(t.more(num(g.total - g.groups.length)), "note"));
  $("groups").replaceChildren(...box);
}

/** The switch for files made by programs, only where there are any. */
function drawJunk(tab, count) {
  const box = $("view-" + tab).querySelector(".junk");
  box.hidden = !count;
  box.title = t.junkNote;
  box.querySelector("input").checked = hideJunk;
  box.querySelector("span").textContent = t.hideJunk(num(count));
}

const big = (text, className) => el("p", { className: "big " + className, textContent: text });
const section = (title, rows) => rows.total ? [el("h2", { textContent: title }), table(rows)] : [];

async function compare() {
  const [a, b] = [chosen("cmpA"), chosen("cmpB")];
  const out = $("cmpOut");
  if (choices.length < 2) return out.replaceChildren(para(t.needTwo));
  if (a.names.some(n => b.names.includes(n))) return out.replaceChildren(para(t.pickOther));
  out.replaceChildren();
  if ($("cmpScan").checked && !await scanAll([...a.names, ...b.names])) return;
  let c;
  try { c = await invoke("compare", { original: a.names, backup: b.names }); } catch (e) { return fail(e); }
  if (c.unfinished) return out.replaceChildren(para(t.unfinishedBoth));
  const parts = [c.missing.total ? big(t.cmpNo(num(c.missing.total), size(c.missing_bytes)), "bad")
    : c.complete ? big(t.cmpYes, "good") : big(t.cmpUnsure, "plain")];
  parts.push(para(`${t.matched(num(c.matched), size(c.matched_bytes))} ${t.seen(ago(c.oldest_scan))}`, "note"));
  if (c.missing.total) {
    const go = el("button", { textContent: t.toBackup });
    go.onclick = () => { $("bakFrom").value = a.label; show("backup"); };
    parts.push(el("div", {}, go), table(c.missing));
  }
  parts.push(...section(t.badHere(num(c.issues.total)), c.issues));
  if (c.extra.total) parts.push(el("details", {}, el("summary", {}, el("span", { className: "name", textContent: t.extra(num(c.extra.total)) })), table(c.extra)));
  out.replaceChildren(...parts);
}

async function pickTarget() {
  try {
    const p = await invoke("pick_target");
    if (p) { target = p; $("bakOut").replaceChildren(); }
  } catch (e) { fail(e); }
  drawView();
}

const backupArgs = () => ({ sources: chosen("bakFrom").names, target: target.path,
  mode: document.querySelector("[name=how]:checked").value });

/** Unfinished work, with a button that wakes up when the disk is there. */
let pendingTimer = 0;
async function drawPending() {
  clearTimeout(pendingTimer);
  const box = $("pending");
  if (running) { box.hidden = true; return; }
  const p = await invoke("pending");
  if (running) return;
  const diskOf = name => state.sources.find(s => s.name === name)?.disk || name;
  const line = (text, connected, go, drop) => {
    const resume = el("button", { textContent: t.resume, disabled: !connected });
    resume.onclick = go;
    const row = el("div", { className: "line" }, el("span", { textContent: text }),
      el("div", { className: "buttons" }, ...(connected ? [] : [para(t.plugIn, "note")]), resume));
    if (drop) {
      const no = el("button", { className: "quiet", textContent: t.discard });
      no.onclick = drop;
      row.lastChild.append(no);
    }
    return row;
  };
  const rows = [
    ...p.backups.map(b => line(t.halfBackup([...new Set(b.sources.map(diskOf))].join(", "), b.disk), b.connected,
      () => resumeBackup(b), () => invoke("drop_job", { id: b.id }).then(drawPending).catch(fail))),
    // A new source that was never scanned shows up here too.
    ...p.scans.filter(s => !queue.includes(s.name)).map(s => line(t.halfScan(diskOf(s.name)), s.connected, () => enqueue([s.name]))),
  ];
  box.replaceChildren(...rows);
  box.hidden = !rows.length;
  if (rows.length) pendingTimer = setTimeout(() => drawPending().catch(() => {}), 4000);
}

async function resumeBackup(b) {
  try {
    target = await invoke("job_target", { id: b.id });
  } catch (e) { return fail(e); }
  target.known_disk = b.disk;
  if (b.mode === "missing") {
    try {
      const place = target.covered_by || await invoke("add", { path: target.path, disk: b.disk });
      await refresh();
      return await copyMissing({ sources: b.sources, target: target.path, mode: b.mode }, b.disk, place);
    } catch (e) { return fail(e); }
  }
  simple = false;
  await refresh();
  const pick = choices.find(c => c.names.length === b.sources.length && c.names.every(n => b.sources.includes(n)));
  if (pick) $("bakFrom").value = pick.label;
  document.querySelector(`[name=how][value=${b.mode}]`).checked = true;
  await show("backup");
  await prepare({ sources: b.sources, target: target.path, mode: b.mode });
}

async function prepare(resumed) {
  const out = $("bakOut");
  out.replaceChildren();
  if (!target) await pickTarget();
  if (!target) return;
  const args = resumed || backupArgs();
  let p;
  try {
    await invoke("plan", args).catch(e => { if (e.code !== "not_scanned") throw e; });
    if (!await scanAll(args.sources)) return;
    p = await invoke("plan", args);
  } catch (e) { return fail(e); }
  // The user already agreed to this backup, so go on unless something is wrong.
  if (resumed && !p.issues.total && (p.free == null || p.free >= p.bytes)) return runBackup(args);
  const full = p.free != null && p.free < p.bytes;
  const facts = [p.free != null && t.planFree(size(p.free)), p.present && t.planPresent(num(p.present)), p.repeats && t.planRepeats(num(p.repeats))];
  const parts = [big(p.files ? t.planHead(num(p.files), size(p.bytes)) : t.planNone, "plain"), para(facts.filter(Boolean).join(" "), "note")];
  if (full) parts.push(para(t.planSpace, "bad"));
  if (p.same_disk) parts.push(para(t.planSame, "bad"));
  if (p.files) parts.push(para(t.versions, "note"));
  if (!full) {
    const go = el("button", { className: "main", textContent: t.start, id: "bakStart" });
    go.onclick = () => runBackup(args);
    if (p.files || args.mode === "exact") parts.push(el("div", {}, go));
  }
  parts.push(...section(t.planBad(num(p.issues.total)), p.issues));
  out.replaceChildren(...parts);
}

async function runBackup(args) {
  const out = $("bakOut");
  // The backup becomes a known place, so its files count as copies.
  let disk = target.known_disk;
  if (target.covered_by) disk = state.sources.find(s => s.name === target.covered_by)?.disk || disk;
  else if (!disk) {
    disk = await nameDisk(target);
    if (!disk) return;
  }
  out.replaceChildren();
  let done;
  begin("backup", t.copying);
  try { done = await invoke("backup", { ...args, disk }); } catch (e) { end(); await refresh(); if (e.code !== "cancelled") fail(e); return; }
  end();
  try {
    if (!target.covered_by) target.covered_by = await invoke("add", { path: target.path, disk });
    await refresh();
    if (!await scanAll([target.covered_by])) return;
    // Files left out may be elsewhere on the same disk, so check all of it.
    const home = state.sources.find(s => s.name === target.covered_by).disk;
    const places = state.sources.filter(s => s.disk === home && !args.sources.includes(s.name));
    const c = await invoke("compare", { original: args.sources, backup: places.map(s => s.name) });
    const ok = c.complete && !done.failed.total;
    out.replaceChildren(big(ok ? t.doneYes : t.doneNo, ok ? "good" : "bad"),
      para(t.doneText(num(done.copied), size(done.bytes))),
      ...section(t.failed(num(done.failed.total)), done.failed),
      ...section(t.cmpNo(num(c.missing.total), size(c.missing_bytes)), c.missing),
      ...section(t.badHere(num(c.issues.total)), c.issues));
  } catch (e) { fail(e); }
}

function show(next) {
  view = next;
  return drawView().catch(fail);
}

async function drawList() {
  const f = $("filter").value;
  const bad = f === "bad";
  $("listTitle").textContent = bad ? t.listBad : t.listSingle;
  const data = await invoke(bad ? "issues" : "single", { disk: f.startsWith("d:") ? f.slice(2) : null, all: !hideJunk });
  drawJunk("single", bad ? 0 : state.hidden);
  $("list").replaceChildren(data.total ? table(data) : para(t.empty, "note"));
}

async function verdict(disk) {
  let v;
  try { v = await invoke("can_wipe", { disk }); } catch (e) { return fail(e); }
  const body = [];
  if (v.unfinished) body.push(para(t.needScan));
  if (v.only_here.total) body.push(para(t.onlyHere(num(v.only_here.total))), table(v.only_here));
  if (v.issues.total) body.push(para(t.badHere(num(v.issues.total))), table(v.issues));
  body.push(para(t.checked), el("ul", {}, ...v.roots.map(r => el("li", { textContent: r }))));
  if (v.copied && !v.whole) body.push(para(t.outside));
  if (v.copied && v.oldest_evidence) body.push(para(t.evidence(ago(v.oldest_evidence))));
  const title = !v.copied ? t.no(disk) : v.whole ? t.yes(disk) : t.partly(disk);
  const shown = ask({ title, body, yes: t.close });
  $("dTitle").className = !v.copied ? "bad" : v.whole ? "good" : "";
  await shown;
  $("dTitle").className = "";
}

/** Asks what to call a new disk. Null when the user gives up. */
async function nameDisk(p) {
  const letter = p.path.match(/^[A-Z]:/i)?.[0].toUpperCase();
  const local = !p.whole && (!letter || letter === "C:");
  const guess = local ? t.thisPc : p.label || p.path;
  const taken = new Set(state.sources.map(s => s.disk));
  let value = guess;
  for (let n = 2; taken.has(value); n++) value = `${guess} ${n}`;
  const input = el("input", { value, id: "diskName", required: true, maxLength: 60 });
  const label = el("label", { htmlFor: "diskName", textContent: t.nameLabel });
  const body = [para(p.path, "path"), label, input, para(t.nameHelp, "note")];
  if (!await ask({ title: t.nameTitle, body, yes: t.ok, no: t.cancel })) return null;
  return input.value.trim() || value;
}

async function add() {
  try {
    const p = await invoke("pick");
    const disk = p && (p.known_disk || await nameDisk(p));
    if (!disk) return;
    const name = await invoke("add", { path: p.path, disk });
    await refresh();
    enqueue([name]);
  } catch (e) { fail(e); }
}

function enqueue(names) {
  queue.push(...names.filter(n => n !== running && !queue.includes(n)));
  drawDisks();
  if (!running) work();
}

function begin(name, title) {
  running = name;
  $("scanTitle").textContent = title;
  $("scanText").textContent = $("scanLeft").textContent = "";
  track = [];
  $("bar").removeAttribute("value");
  $("scan").hidden = false;
  $("pending").hidden = $("home").hidden = true;
  drawDisks();
  $("cmpGo").disabled = $("bakGo").disabled = $("bakPick").disabled = $("hltGo").disabled = true;
}
function end() {
  running = null;
  $("scan").hidden = true;
}

/** Scans one source. True when it finished. */
async function scanOne(name, full = false) {
  const src = state.sources.find(s => s.name === name);
  if (!src) return false;
  begin(name, !simple ? t.scanning(src.root) : mine().includes(src) ? t.checkingPc : t.checkingDisk(src.disk));
  let problem = null;
  try { await invoke("scan", { name, accept: false, full }); } catch (e) { problem = e; }
  if (problem && ["wrong_disk", "mostly_gone"].includes(problem.code)) {
    const body = [para(src.root, "path"), para(explain(problem))];
    problem = { code: "cancelled" };
    if (await ask({ title: t.wrongTitle, body, yes: t.goOn, no: t.cancel })) {
      problem = null;
      try { await invoke("scan", { name, accept: true, full }); } catch (e) { problem = e; }
    }
  }
  if (problem?.code === "cancelled") queue = [];
  else if (problem) await fail(problem);
  end();
  return !problem;
}

/** Scans several sources, stopping at the first that fails. */
async function scanAll(names, full = false) {
  let ok = !running;
  for (const n of names) ok = ok && await scanOne(n, full);
  await refresh();
  if (!running && queue.length) work();
  return ok;
}

async function work() {
  while (queue.length) {
    await scanOne(queue.shift());
    await refresh();
  }
}

function setLang(next) {
  lang = next;
  t = TEXT[lang];
  try { localStorage.setItem("lang", lang); } catch {}
  document.documentElement.lang = lang;
  for (const e of document.querySelectorAll("[data-t]")) e.textContent = t[e.dataset.t];
  $("cmpOut").replaceChildren();
  $("bakOut").replaceChildren();
  $("search").placeholder = t.search;
  $("search").setAttribute("aria-label", t.search);
  $("filter").setAttribute("aria-label", t.show);
  for (const b of [$("lang"), $("lang2")]) {
    b.textContent = t.other;
    b.lang = lang === "tr" ? "en" : "tr";
  }
  news = "";
  return refresh().catch(fail);
}

/** Time left, from the speed of the last half minute. Opening a file costs time
    as well, so each one counts as some extra bytes. */
const PER_FILE = 500000;
let track = [];
function timeLeft(p) {
  const done = p.bytes_done + p.files_done * PER_FILE;
  const all = p.bytes_total + p.files_total * PER_FILE;
  const now = Date.now();
  track.push([now, done]);
  while (track.length > 2 && now - track[0][0] > 30000) track.shift();
  const [since, before] = track[0];
  if (now - since < 5000 || done <= before) return "";
  const minutes = (all - done) / (done - before) * (now - since) / 60000;
  if (minutes < 1) return t.lessThanMinute;
  const unit = (value, name) => new Intl.NumberFormat(lang, { style: "unit", unit: name, unitDisplay: "long" }).format(value);
  // To the minute within an hour, then to five minutes.
  const whole = minutes < 59.5 ? Math.round(minutes) : Math.round(minutes / 5) * 5;
  const hours = Math.floor(whole / 60);
  const text = [hours && unit(hours, "hour"), whole % 60 && unit(whole % 60, "minute")].filter(Boolean).join(" ");
  return t.timeLeft(text);
}

window.__TAURI__.event.listen("scan", ({ payload: p }) => {
  if (p.source !== running) return;
  if (p.listing) {
    $("scanText").textContent = t.listing(num(p.files_total));
  } else {
    $("bar").max = Math.max(1, p.bytes_total);
    $("bar").value = p.bytes_done;
    const left = timeLeft(p);
    $("scanLeft").textContent = left;
    $("scanText").textContent = t.reading(num(p.files_done), num(p.files_total), size(p.bytes_done), size(p.bytes_total));
  }
});
$("add").onclick = add;
$("pc").onclick = $("check").onclick = check;
$("save").onclick = saveToDisk;
$("tools").onclick = () => openTools();
$("back").onclick = () => { simple = true; news = ""; refresh().catch(fail); };
for (const box of document.querySelectorAll(".junk input")) box.onchange = () => {
  hideJunk = box.checked;
  try { localStorage.setItem("hideJunk", hideJunk ? "yes" : "no"); } catch {}
  refresh().catch(fail);
};
$("dNo").onclick = () => $("dialog").close("no");
$("stop").onclick = () => invoke("stop");
$("filter").onchange = () => drawList().catch(fail);
$("search").oninput = () => drawGroups().catch(fail);
for (const b of $("tabs").children) b.onclick = () => show(b.dataset.view);
$("ruleForm").onsubmit = e => {
  e.preventDefault();
  invoke("set_rule", { kind: $("ruleKind").value, copies: Number($("ruleCopies").value), apart: $("ruleApart").checked })
    .then(refresh).catch(fail);
};
$("hltGo").onclick = () => checkHealth().catch(fail);
$("cmpGo").onclick = compare;
$("bakPick").onclick = pickTarget;
$("bakGo").onclick = () => prepare();
$("bakFrom").onchange = () => $("bakOut").replaceChildren();
for (const h of document.querySelectorAll("[name=how]")) h.onchange = () => $("bakOut").replaceChildren();
$("lang").onclick = $("lang2").onclick = () => setLang(lang === "tr" ? "en" : "tr");
setLang(lang);

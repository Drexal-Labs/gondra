"use strict";
const $ = (id) => document.getElementById(id);
const el = (tag, text, cls) => {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (cls) node.className = cls;
  return node;
};
const button = (label, action, cls) => {
  const b = el("button", label, cls);
  b.type = "button";
  b.addEventListener("click", action);
  return b;
};
const token = new URLSearchParams(location.hash.slice(1)).get("session");
if (token) {
  sessionStorage.setItem("gondra.session", token);
  history.replaceState(null, "", location.pathname);
}
const state = {
  catalog: null,
  table: null,
  view: "records",
  screen: "records",
  offset: 0,
  sort: null,
  desc: false,
  record: null,
  generation: 0,
};
async function api(request) {
  const response = await fetch("/api", {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization:
        "Bearer " + (sessionStorage.getItem("gondra.session") || ""),
    },
    body: JSON.stringify(request),
  });
  const result = await response.json();
  if (!response.ok) throw new Error(result.error || "Request failed");
  return result;
}
function showError(id, message) {
  $(id).hidden = !message;
  $(id).textContent = message || "";
}
function active(nodes, value, attribute) {
  for (const node of nodes)
    node.dataset[attribute] === value
      ? node.setAttribute("aria-current", "page")
      : node.removeAttribute("aria-current");
}
function makeGrid(headers, rows) {
  const grid = el("table"),
    head = grid.createTHead().insertRow(),
    body = grid.createTBody();
  for (const header of headers) {
    const th = el("th");
    th.scope = "col";
    th.append(header);
    head.append(th);
  }
  for (const cells of rows) {
    const row = body.insertRow();
    for (const value of cells) {
      const td = row.insertCell();
      td.append(value === null || value === undefined ? "—" : value);
    }
  }
  return grid;
}
function empty(text) {
  return el("p", text, "empty");
}
function renderTables() {
  const list = $("tables");
  list.replaceChildren();
  for (const t of state.catalog?.tables || []) {
    if (!t.name.toLowerCase().includes($("tablesearch").value.toLowerCase()))
      continue;
    const b = button(t.name, () => select(t.name));
    if (state.table?.name === t.name) b.setAttribute("aria-current", "page");
    list.append(b);
  }
}
function select(name) {
  state.table = state.catalog.tables.find((t) => t.name === name) || null;
  state.screen = "records";
  state.offset = 0;
  state.sort = null;
  state.desc = false;
  $("search").value = "";
  $("filtervalue").value = "";
  $("nullfilter").checked = false;
  $("filter").replaceChildren(new Option("Filter by field", ""));
  for (const c of state.table?.columns || [])
    $("filter").add(new Option(c.name, c.name));
  $("filtervalue").hidden = true;
  $("nullfilterwrap").hidden = true;
  renderTables();
  render();
}
function subsection(title, fields, items) {
  const section = el("section", undefined, "section");
  section.append(el("h2", title));
  section.append(items.length ? makeGrid(fields, items) : el("p", "None"));
  return section;
}
function schemaView() {
  const table = state.table,
    data = state.catalog,
    fragment = document.createDocumentFragment();
  fragment.append(
    subsection(
      "Columns",
      ["Field", "PostgreSQL type", "Nullability", "Key"],
      table.columns.map((c) => [
        c.name,
        c.kind,
        c.nullable ? "Optional" : "Required",
        c.primary ? "Primary" : "—",
      ]),
    ),
  );
  for (const [title, rows] of [
    ["Indexes", data.indexes],
    ["Constraints", data.constraints],
  ]) {
    fragment.append(
      subsection(
        title,
        ["Name", "Definition"],
        rows
          .filter((r) => r.table === table.name)
          .map((r) => [r.name, r.definition]),
      ),
    );
  }
  return fragment;
}
function relationships() {
  const section = el("section", undefined, "section"),
    name = state.table.name;
  const links = state.catalog.links.filter(
    (r) => r.table === name || r.target === name,
  );
  if (!links.length)
    return empty("This table has no foreign-key relationships.");
  section.append(el("h2", "Foreign keys"));
  for (const r of links) {
    const row = el("div", undefined, "relation");
    row.append(
      button(r.table, () => select(r.table)),
      el("code", r.fields.join(", ")),
      el("span", "→"),
      button(r.target, () => select(r.target)),
      el("code", r.references.join(", ")),
    );
    section.append(row);
  }
  return section;
}
function schemaMap() {
  const map = el("div", undefined, "map"),
    cards = new Map(),
    edges = el("canvas");
  edges.setAttribute("aria-hidden", "true");
  map.append(edges);
  for (const table of state.catalog.tables) {
    const card = el("section", undefined, "mapcard"),
      fields = new Map();
    card.append(
      button(
        table.name,
        () => {
          state.view = "schema";
          select(table.name);
        },
        "maptitle",
      ),
    );
    for (const col of table.columns) {
      const row = el("div", undefined, "mapfield");
      row.append(
        el("strong", col.name),
        el("small", col.primary ? "PK · " + col.kind : col.kind),
      );
      fields.set(col.name, row);
      card.append(row);
    }
    cards.set(table.name, fields);
    map.append(card);
  }
  for (const link of state.catalog.links) {
    const dest = cards.get(link.table)?.get(link.fields[0]);
    if (dest)
      dest.append(
        button(
          "→ " + link.target + "." + link.references.join(", "),
          () => {
            state.view = "schema";
            select(link.target);
          },
          "maplink",
        ),
      );
  }
  const paint = () => {
    if (!map.isConnected) return;
    const box = map.getBoundingClientRect(),
      scale = devicePixelRatio || 1;
    edges.width = Math.ceil(box.width * scale);
    edges.height = Math.ceil(box.height * scale);
    const ctx = edges.getContext("2d");
    ctx.scale(scale, scale);
    ctx.strokeStyle = "#939dd2";
    ctx.lineWidth = 1.5;
    for (const link of state.catalog.links) {
      const left = cards.get(link.table)?.get(link.fields[0]),
        right = cards.get(link.target)?.get(link.references[0]);
      if (!left || !right) continue;
      const a = left.getBoundingClientRect(),
        b = right.getBoundingClientRect();
      const forward = a.left < b.left,
        x = (forward ? a.right : a.left) - box.left,
        y = a.top + a.height / 2 - box.top;
      const xx = (forward ? b.left : b.right) - box.left,
        yy = b.top + b.height / 2 - box.top,
        mid = (x + xx) / 2;
      ctx.beginPath();
      ctx.moveTo(x, y);
      ctx.bezierCurveTo(mid, y, mid, yy, xx, yy);
      ctx.stroke();
    }
  };
  requestAnimationFrame(paint);
  return state.catalog.tables.length
    ? map
    : empty("There are no tables to display.");
}
function recordsView(data) {
  if (!data.rows.length)
    return empty(
      state.offset ? "No records on this page." : "No records match this view.",
    );
  const cols = state.table.columns,
    headings = cols.map((c) =>
      button(
        c.name + (state.sort === c.name ? (state.desc ? " ↓" : " ↑") : ""),
        () => {
          state.desc = state.sort === c.name && !state.desc;
          state.sort = c.name;
          state.offset = 0;
          render();
        },
      ),
    );
  headings.push("Record");
  const rows = data.rows.map((row) => [
    ...cols.map((c) => {
      const value = row.values[c.name],
        span = el("span", value === null ? "NULL" : value);
      span.title = value ?? "NULL";
      return span;
    }),
    button("Inspect", () => openRecord(row), "record"),
  ]);
  const grid = makeGrid(headings, rows);
  for (const [i, row] of [...grid.tBodies[0].rows].entries()) {
    for (const td of [...row.cells].slice(0, -1)) td.className = "value";
    const first = row.cells[0],
      label = first.textContent;
    first.replaceChildren(
      button(label, () => openRecord(data.rows[i]), "cell-link"),
    );
  }
  return grid;
}
async function render() {
  const generation = ++state.generation;
  const local = state.screen === "records",
    tab = state.view,
    t = state.table;
  active(document.querySelectorAll("[data-screen]"), state.screen, "screen");
  active(document.querySelectorAll("[data-view]"), tab, "view");
  $("tabs").hidden = !local || !t;
  $("tools").hidden = !local || tab !== "records" || !t;
  $("pages").hidden = true;
  $("path").textContent = state.catalog
    ? [state.catalog.database, state.catalog.namespace]
        .filter(Boolean)
        .join(" / ")
    : "";
  $("title").textContent = local
    ? t?.name || "Tables"
    : state.screen === "migrations"
      ? "Migrations"
      : state.screen === "diagram"
        ? "Schema map"
        : "Query activity";
  showError("error", "");
  $("content").setAttribute("aria-busy", "true");
  try {
    let result;
    if (state.screen === "diagram") {
      result = schemaMap();
    } else if (!local) {
      const data = await api({ op: state.screen });
      if (generation !== state.generation) return;
      if (state.screen === "migrations")
        result = data.length
          ? makeGrid(
              ["Migration", "Applied", "Checksum"],
              data.map((r) => [r.name, r.applied, r.checksum]),
            )
          : empty("No Gondra migrations have been applied here.");
      else
        result = data.length
          ? makeGrid(
              ["Session", "State", "Operation", "Elapsed", "Waiting on"],
              data.map((r) => [
                String(r.pid),
                r.state,
                r.operation,
                r.seconds === null ? "—" : r.seconds.toFixed(2) + " s",
                r.wait,
              ]),
            )
          : empty("No other PostgreSQL sessions are visible.");
    } else if (!t)
      result = empty("The current PostgreSQL schema has no visible tables.");
    else if (tab === "schema") result = schemaView();
    else if (tab === "relations") result = relationships();
    else {
      const req = {
        op: "rows",
        table: t.name,
        search: $("search").value,
        sort: state.sort,
        desc: state.desc,
        offset: state.offset,
        limit: 40,
      };
      if ($("filter").value) {
        req.filter = $("filter").value;
        req.value = $("nullfilter").checked ? null : $("filtervalue").value;
      }
      const data = await api(req);
      if (generation !== state.generation) return;
      result = recordsView(data);
      $("pages").hidden = false;
      $("range").textContent = data.rows.length
        ? "Records " +
          (data.offset + 1) +
          "–" +
          (data.offset + data.rows.length)
        : "0 records";
      $("prev").disabled = !data.offset;
      $("next").disabled = !data.more;
    }
    $("content").replaceChildren(result);
  } catch (e) {
    if (generation === state.generation) {
      showError("error", e.message);
      $("content").replaceChildren();
    }
  } finally {
    if (generation === state.generation)
      $("content").removeAttribute("aria-busy");
  }
}
function openRecord(row) {
  const t = state.table,
    editable = state.catalog.writable && t.columns.some((c) => c.primary);
  state.record = { row, t, inputs: new Map() };
  $("editTitle").textContent = t.name + " record";
  $("fields").replaceChildren();
  $("confirmbox").hidden = true;
  $("actions").hidden = !editable;
  showError("mutationError", "");
  for (const [index, col] of t.columns.entries()) {
    const node = el("div", undefined, "field"),
      name = el("label", col.name),
      input = el("textarea"),
      isNull = el("input");
    input.id = "field-" + index;
    name.htmlFor = input.id;
    name.append(el("small", col.kind + (col.primary ? " · primary key" : "")));
    const allowed = editable && col.writable && !col.primary;
    input.value = row.values[col.name] ?? "";
    input.rows = 2;
    input.readOnly = !allowed;
    isNull.type = "checkbox";
    isNull.checked = row.values[col.name] === null;
    isNull.disabled = !allowed;
    node.append(name, input);
    if (col.nullable) {
      const label = el("label");
      label.append(isNull, " NULL");
      node.append(label);
      input.disabled = isNull.checked;
      isNull.onchange = () => {
        input.disabled = isNull.checked;
      };
    }
    state.record.inputs.set(col.name, { input, isNull, allowed });
    $("fields").append(node);
  }
  $("confirm").value = "";
  $("confirmbox").querySelector("label").textContent =
    "Type " + t.name + " to delete this record.";
  $("editor").showModal();
}
async function change(op) {
  const { row, t, inputs } = state.record,
    key = Object.create(null),
    changes = Object.create(null);
  for (const c of t.columns) {
    if (c.primary) key[c.name] = row.values[c.name];
  }
  for (const [name, item] of inputs) {
    const value = item.isNull.checked ? null : item.input.value;
    if (item.allowed && value !== row.values[name]) changes[name] = value;
  }
  if (op === "update" && !Object.keys(changes).length) {
    showError("mutationError", "There are no changes to save.");
    return;
  }
  const actions = [$("save"), $("delete"), $("confirmdelete")];
  actions.forEach((b) => (b.disabled = true));
  try {
    await api({
      op,
      table: t.name,
      key,
      version: row.version,
      changes,
      confirm: $("confirm").value,
    });
    $("editor").close();
    await render();
  } catch (e) {
    showError("mutationError", e.message);
  } finally {
    actions.forEach((b) => (b.disabled = false));
  }
}
async function boot() {
  try {
    state.catalog = await api({ op: "catalog" });
    $("database").textContent = state.catalog.database;
    $("namespace").textContent = state.catalog.namespace;
    $("mode").textContent = state.catalog.writable
      ? "Editing enabled"
      : "Read-only session";
    select(state.catalog.tables[0]?.name);
  } catch (e) {
    showError("error", e.message);
    $("mode").textContent = "Disconnected";
    $("tabs").hidden = true;
    $("tools").hidden = true;
  }
}
document.querySelectorAll("[data-screen]").forEach(
  (b) =>
    (b.onclick = () => {
      state.screen = b.dataset.screen;
      render();
    }),
);
document.querySelectorAll("[data-view]").forEach(
  (b) =>
    (b.onclick = () => {
      state.view = b.dataset.view;
      render();
    }),
);
$("tablesearch").oninput = renderTables;
let timer;
function search() {
  clearTimeout(timer);
  timer = setTimeout(() => {
    state.offset = 0;
    render();
  }, 160);
}
$("search").oninput = search;
$("filtervalue").oninput = search;
$("nullfilter").onchange = () => {
  $("filtervalue").disabled = $("nullfilter").checked;
  search();
};
$("filter").onchange = () => {
  $("filtervalue").hidden = !$("filter").value;
  $("nullfilterwrap").hidden = !$("filter").value;
  search();
};
$("prev").onclick = () => {
  state.offset = Math.max(0, state.offset - 40);
  render();
};
$("next").onclick = () => {
  state.offset += 40;
  render();
};
$("refresh").onclick = async () => {
  if (!state.catalog) return boot();
  try {
    const name = state.table?.name;
    state.catalog = await api({ op: "catalog" });
    state.table =
      state.catalog.tables.find((t) => t.name === name) ||
      state.catalog.tables[0] ||
      null;
    renderTables();
    await render();
  } catch (e) {
    showError("error", e.message);
  }
};
$("delete").onclick = () => {
  $("confirmbox").hidden = false;
  $("confirm").focus();
};
$("save").onclick = () => change("update");
$("confirmdelete").onclick = () => change("delete");
boot();

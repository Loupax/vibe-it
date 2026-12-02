// The list page of `aide view`. Everything in mails.json comes from mails,
// which are untrusted: it is put on the page only as text (textContent and
// option labels), never as HTML.
"use strict";

let mails = [];
let descending = true;
const filters = ["sender", "label", "handler", "outcome", "text", "group"];
const $ = (id) => document.getElementById(id);

function element(tag, text, className) {
  const made = document.createElement(tag);
  if (text !== undefined) made.textContent = text;
  if (className) made.className = className;
  return made;
}

// [value, count] pairs, the most frequent first.
function counted(values) {
  const counts = new Map();
  for (const value of values) counts.set(value, (counts.get(value) || 0) + 1);
  return [...counts].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
}

function fill(select, values) {
  for (const [value, count] of counted(values)) {
    const option = element("option", `${value} (${count})`);
    option.value = value;
    select.append(option);
  }
}

const sender = (mail) => mail.address || "(unknown)";
const labels = (mail) => (mail.labels.length ? mail.labels : ["(none)"]);
const handler = (mail) => mail.processed_by || "(not processed)";

function matches(mail) {
  const wanted = (id) => $(id).value;
  if (wanted("sender") && sender(mail) !== wanted("sender")) return false;
  if (wanted("label") && !labels(mail).includes(wanted("label"))) return false;
  if (wanted("handler") && handler(mail) !== wanted("handler")) return false;
  if (wanted("outcome") && !mail.tags.includes(wanted("outcome"))) return false;
  const words = $("text").value.toLowerCase().split(/\s+/).filter(Boolean);
  return words.every((word) => mail.search.includes(word));
}

function outcomeClass(mail) {
  if (mail.tags.includes("failed")) return "failed";
  if (mail.tags.includes("total differs") || mail.tags.includes("items unknown")) return "gap";
  if (mail.tags.includes("read")) return "read";
  return "";
}

function row(mail) {
  const tr = element("tr");
  tr.append(element("td", (mail.sent || "").replace("T", " ").slice(0, 16), "date"));
  tr.append(element("td", mail.from || ""));
  const subject = element("td");
  const link = element("a", mail.subject || "(no subject)");
  link.href = "mail/" + encodeURIComponent(mail.id);
  subject.append(link);
  tr.append(subject);
  tr.append(element("td", mail.labels.join(", ")));
  tr.append(element("td", mail.labelled_by || ""));
  tr.append(element("td", mail.processed_by || ""));
  tr.append(element("td", mail.stage));
  tr.append(element("td", mail.outcome, "outcome " + outcomeClass(mail)));
  if (mail.problems.length) {
    tr.className = "problem";
    tr.title = mail.problems.join("\n");
  }
  return tr;
}

function byDate(a, b) {
  return descending ? b.time - a.time : a.time - b.time;
}

function show() {
  const shown = mails.filter(matches).sort(byDate);
  const body = $("mails").tBodies[0];
  const rows = [];
  const group = $("group").value;
  let groups = 0;
  if (!group) {
    for (const mail of shown) rows.push(row(mail));
  } else {
    const grouped = new Map();
    for (const mail of shown) {
      // "" holds the mails without a subject or an order number.
      let keys = [mail.subject_key];
      if (group === "order") keys = mail.orders.length ? mail.orders : [""];
      for (const key of keys) {
        if (!grouped.has(key)) grouped.set(key, []);
        grouped.get(key).push(mail);
      }
    }
    let list = [...grouped];
    if ($("repeated").checked) list = list.filter(([, members]) => members.length > 1);
    // The biggest groups first; mails without a subject or order number last.
    const none = (key) => (key === "" ? 1 : 0);
    list.sort(
      (a, b) =>
        none(a[0]) - none(b[0]) || b[1].length - a[1].length || byDate(a[1][0], b[1][0]),
    );
    groups = list.length;
    for (const [key, members] of list) {
      const heading = element("tr", undefined, "group");
      const name = key || (group === "order" ? "(no order number)" : "(no subject)");
      const cell = element("td", `${name}: ${members.length} mail${members.length === 1 ? "" : "s"}`);
      cell.colSpan = 8;
      heading.append(cell);
      rows.push(heading);
      for (const mail of members) rows.push(row(mail));
    }
  }
  body.replaceChildren(...rows);
  let summary = `${shown.length} of ${mails.length} mails`;
  if (group) summary += ` in ${groups} groups`;
  $("summary").textContent = summary;
  $("sort").textContent = descending ? "Date ↓" : "Date ↑";
}

// The filters live in the address (#...), so Back from a mail keeps them.
function save() {
  const state = new URLSearchParams();
  for (const id of filters) if ($(id).value) state.set(id, $(id).value);
  if ($("repeated").checked) state.set("repeated", "1");
  if (!descending) state.set("order", "up");
  history.replaceState(null, "", "#" + state.toString());
}

function restore() {
  const state = new URLSearchParams(location.hash.slice(1));
  for (const id of filters) {
    const value = state.get(id);
    if (value === null) continue;
    // A select keeps only a value it has.
    $(id).value = value;
  }
  $("repeated").checked = state.get("repeated") === "1";
  descending = state.get("order") !== "up";
}

function changed() {
  save();
  show();
}

async function load() {
  const response = await fetch("mails.json", { cache: "no-store" });
  if (!response.ok) {
    $("summary").textContent = `Cannot load the mails: ${response.status}`;
    return;
  }
  mails = await response.json();
  for (const mail of mails) mail.time = Date.parse(mail.sent || "") || 0;
  fill($("sender"), mails.map(sender));
  fill($("label"), mails.flatMap(labels));
  fill($("handler"), mails.map(handler));
  fill($("outcome"), mails.flatMap((mail) => mail.tags));
  restore();
  show();
}

document.addEventListener("DOMContentLoaded", () => {
  $("filters").addEventListener("submit", (event) => event.preventDefault());
  $("filters").addEventListener("input", changed);
  $("filters").addEventListener("change", changed);
  $("sort").addEventListener("click", () => {
    descending = !descending;
    changed();
  });
  $("clear").addEventListener("click", () => {
    $("filters").reset();
    changed();
  });
  load().catch((error) => {
    $("summary").textContent = `Cannot load the mails: ${error}`;
  });
});

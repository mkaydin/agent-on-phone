// data-report.js — pure local analysis of an uploaded text file to help the on-device LLM
// write a summary report without RAG, embeddings or retrieval.
//
// Input: the raw file text and an optional facts character cap.
// Output: { ok, kind: "json"|"table"|"text", report_lines, facts, excerpt, chars, lines, words }.
//
// `report_lines` is a short list of simple factual statements (exact totals, averages, min/max,
// names, key lines). The LLM turns these into a report; keeping each line short makes tiny
// models (like the 135M model on the Galaxy A11) much more faithful than dense raw tables.

const MAX_FACTS_DEFAULT = 1000;

function num(v) {
  if (typeof v === "number") return Number.isFinite(v) ? v : null;
  if (typeof v !== "string") return null;
  const s = v.trim().replace(/[$€£,%\s]/g, "");
  if (!/^[-+]?\d+(?:\.\d+)?$/.test(s)) return null;
  const n = Number(s);
  return Number.isFinite(n) ? n : null;
}

function fmt(n) {
  if (!Number.isFinite(n)) return "?";
  return (Math.round(n * 100) / 100).toLocaleString("en-US", { maximumFractionDigits: 2 });
}

function stats(nums) {
  let sum = 0, min = Infinity, max = -Infinity;
  for (const n of nums) { sum += n; if (n < min) min = n; if (n > max) max = n; }
  return { n: nums.length, sum, avg: sum / nums.length, min, max };
}

function splitCsvLine(line, delim) {
  const out = [];
  let cur = "", inQ = false;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (ch === '"') {
      if (inQ && line[i + 1] === '"') { cur += '"'; i++; } else inQ = !inQ;
    } else if (ch === delim && !inQ) {
      out.push(cur.trim()); cur = "";
    } else cur += ch;
  }
  out.push(cur.trim());
  return out;
}

function labelFor(cols, rows) {
  const preferred = cols.find(c => /^(name|region|country|city|store|product|category|title|quarter|month|date|id|label)$/i.test(c));
  if (preferred) return preferred;
  for (const c of cols) {
    const vals = rows.map(r => r[c]).filter(v => v !== undefined && v !== null && v !== "");
    if (vals.length && vals.every(v => typeof v !== "number" && num(v) === null)) return c;
  }
  return null;
}

/** Simple factual sentences for a table of records (CSV/TSV/JSON array of objects). */
function recordLines(cols, rows, label) {
  const lines = [`${label} table with ${rows.length} rows and ${cols.length} columns: ${cols.join(", ")}.`];
  const labelCol = labelFor(cols, rows);
  for (const c of cols) {
    const vals = rows.map(r => r[c]).filter(v => v !== undefined && v !== null && v !== "");
    if (!vals.length) continue;
    const nums = vals.map(num).filter(n => n !== null);
    if (!(nums.length > 0 && nums.length >= Math.max(1, Math.ceil(vals.length * 0.7)))) continue;
    const st = stats(nums);
    const capC = c.charAt(0).toUpperCase() + c.slice(1);
    lines.push(`${capC}: total ${fmt(st.sum)}, average ${fmt(st.avg)}.`);
    if (labelCol && labelCol !== c) {
      const pairs = rows.map(r => ({ label: r[labelCol], n: num(r[c]) })).filter(x => x.n !== null && x.label !== undefined && x.label !== null && x.label !== "");
      if (pairs.length > 1) {
        const mx = pairs.reduce((a, b) => (b.n > a.n ? b : a));
        const mn = pairs.reduce((a, b) => (b.n < a.n ? b : a));
        if (String(mx.label) !== String(mn.label)) lines.push(`${mx.label} has the highest ${c} (${fmt(mx.n)}); ${mn.label} has the lowest (${fmt(mn.n)}).`);
      }
    } else {
      lines.push(`Lowest ${c} is ${fmt(st.min)}; highest is ${fmt(st.max)}.`);
    }
  }
  if (labelCol) {
    const vals = [...new Set(rows.map(r => r[labelCol]).filter(v => v !== undefined && v !== null && v !== "").map(String))];
    if (vals.length) lines.push(`The ${labelCol} values are: ${vals.slice(0, 12).join(", ")}${vals.length > 12 ? ", …" : ""}.`);
  }
  let extra = 0;
  for (const c of cols) {
    if (c === labelCol || extra >= 2) continue;
    const vals = rows.map(r => r[c]).filter(v => v !== undefined && v !== null && v !== "");
    if (!vals.length || typeof vals[0] === "object") continue;
    if (vals.some(v => num(v) !== null)) continue;
    const freq = new Map();
    for (const v of vals) { const k = String(v); freq.set(k, (freq.get(k) || 0) + 1); }
    const top = [...freq.entries()].sort((a, b) => b[1] - a[1]).slice(0, 4).map(([k, n]) => (n > 1 ? `${k} (${n})` : k)).join(", ");
    lines.push(`${c}: ${freq.size} unique values; top: ${top}.`);
    extra++;
  }
  return lines;
}

function jsonLines(root) {
  const lines = [];
  if (Array.isArray(root)) {
    if (root.length === 0) return ["The JSON file contains an empty array."];
    if (root.every(x => x && typeof x === "object" && !Array.isArray(x))) {
      const cols = [...new Set(root.slice(0, 100).flatMap(r => Object.keys(r)))];
      return recordLines(cols, root, "JSON");
    }
    const nums = root.map(num).filter(n => n !== null);
    if (nums.length === root.length && nums.length > 0) {
      const st = stats(nums);
      return [`The file is a JSON array of ${root.length} numbers: total ${fmt(st.sum)}, average ${fmt(st.avg)}, lowest ${fmt(st.min)}, highest ${fmt(st.max)}.`];
    }
    return [`The file is a JSON array with ${root.length} items: ${JSON.stringify(root.slice(0, 8)).slice(0, 240)}`];
  }
  if (root && typeof root === "object") {
    const keys = Object.keys(root);
    const arrKey = keys.find(k => Array.isArray(root[k]) && root[k].length > 0 && root[k].every(x => x && typeof x === "object" && !Array.isArray(x)));
    if (arrKey) {
      for (const k of keys) {
        if (k === arrKey) continue;
        const v = root[k];
        if (v === null || typeof v !== "object") lines.push(`${k} is ${v}.`);
        else if (Array.isArray(v) && v.every(x => x === null || typeof x !== "object")) lines.push(`${k} is [${v.slice(0, 8).join(", ")}].`);
      }
      const cols = [...new Set(root[arrKey].slice(0, 100).flatMap(r => Object.keys(r)))];
      return lines.concat(recordLines(cols, root[arrKey], "JSON"));
    }
    for (const k of keys.slice(0, 14)) {
      const v = root[k];
      if (v === null || typeof v !== "object") { lines.push(`${k} is ${v}.`); continue; }
      if (Array.isArray(v)) {
        const nums = v.map(num).filter(n => n !== null);
        if (nums.length === v.length && nums.length > 0) {
          const st = stats(nums);
          lines.push(`${k} has ${v.length} numbers: total ${fmt(st.sum)}, average ${fmt(st.avg)}, lowest ${fmt(st.min)}, highest ${fmt(st.max)}.`);
        } else if (v.every(x => x === null || typeof x !== "object")) {
          lines.push(`${k} is [${v.slice(0, 8).join(", ")}] (${v.length} items).`);
        } else {
          lines.push(`${k} is an array of ${v.length} objects.`);
        }
        continue;
      }
      for (const [k2, v2] of Object.entries(v).slice(0, 10)) {
        if (v2 === null || typeof v2 !== "object") lines.push(`${k}.${k2} is ${v2}.`);
        else if (Array.isArray(v2)) {
          const nums2 = v2.map(num).filter(n => n !== null);
          if (nums2.length === v2.length && nums2.length > 0) {
            const st = stats(nums2);
            lines.push(`${k}.${k2} has ${v2.length} numbers: total ${fmt(st.sum)}, average ${fmt(st.avg)}, lowest ${fmt(st.min)}, highest ${fmt(st.max)}.`);
          } else lines.push(`${k}.${k2} has ${v2.length} items.`);
        } else lines.push(`${k}.${k2} is an object.`);
      }
    }
    return lines;
  }
  return [`The JSON file contains the value ${String(root)}.`];
}

function tryCsv(text) {
  const lines = text.split("\n").map(l => l.trim()).filter(Boolean);
  if (lines.length < 2) return null;
  let best = null;
  for (const delim of [",", "\t", ";", "|"]) {
    const counts = lines.slice(0, 15).map(l => splitCsvLine(l, delim).length);
    if (counts[0] < 2) continue;
    const same = counts.filter(c => c === counts[0]).length;
    const need = Math.max(2, Math.ceil(Math.min(lines.length, 15) * 0.7));
    if (same >= need && (!best || counts[0] > best.cols)) best = { delim, cols: counts[0] };
  }
  if (!best) return null;
  const header = splitCsvLine(lines[0], best.delim);
  if (header.length < 2 || header.length > 30) return null;
  const rows = [];
  for (let i = 1; i < lines.length; i++) {
    const f = splitCsvLine(lines[i], best.delim);
    if (f.length < 2) continue;
    const r = {};
    for (let j = 0; j < header.length; j++) r[header[j] || `col${j + 1}`] = f[j] ?? "";
    rows.push(r);
  }
  if (!rows.length) return null;
  const sample = splitCsvLine(lines[Math.min(1, lines.length - 1)], best.delim);
  const hasNumbers = header.some((_, j) => rows.filter(r => num(r[header[j]]) !== null).length >= Math.max(1, rows.length * 0.5));
  const shortFields = sample.every(v => v.length <= 40) && lines.slice(0, 5).every(l => l.length <= 180);
  if (!hasNumbers && !shortFields) return null;
  return {
    lines: recordLines(header, rows, "CSV"),
    excerpt: lines.slice(0, 5).join("\n").slice(0, 500),
  };
}

function textLines(text, basic) {
  const all = text.split("\n").map(l => l.trim());
  const nonEmpty = all.filter(Boolean);
  const take = [];
  for (const l of nonEmpty) {
    const clean = l.replace(/^[-*•]\s*/, "").slice(0, 140);
    if (clean && !take.includes(clean)) take.push(clean);
    if (take.length >= 9) break;
  }
  const first = basic.lines && take.length < nonEmpty.length
    ? `The file is a text document with ${basic.lines} lines and ${basic.words} words (showing the first ${take.length} non-empty lines).`
    : `The file is a text document with ${basic.lines} lines and ${basic.words} words.`;
  return [first, ...take];
}

function capLines(lines, maxChars) {
  const out = [];
  let used = 0;
  for (const raw of lines) {
    let line = String(raw || "").trim();
    if (!line) continue;
    line = line.length > 180 ? line.slice(0, 177).trimEnd() + "…" : line;
    if (out.length > 0 && used + line.length + 1 > maxChars) break;
    if (out.length === 0 && line.length > maxChars) line = line.slice(0, Math.max(40, maxChars - 1)).trimEnd() + "…";
    out.push(line);
    used += line.length + 1;
  }
  return out;
}

export function analyzeData(text, maxFactsChars = MAX_FACTS_DEFAULT) {
  const raw = String(text ?? "").replace(/\r\n?/g, "\n");
  const trimmed = raw.trim();
  const words = trimmed ? (trimmed.match(/\S+/g) || []).length : 0;
  const basic = { chars: raw.length, lines: raw ? raw.split("\n").length : 0, words };
  const cap = Math.max(120, Math.floor(Number(maxFactsChars) || MAX_FACTS_DEFAULT));
  const finish = (kind, lines, excerpt) => {
    const report_lines = capLines(lines, cap);
    return { ok: true, kind, report_lines, facts: report_lines.join(" "), excerpt: excerpt || "", ...basic };
  };
  if (!trimmed) return finish("text", ["The file is empty."], "");

  // 1) JSON
  if (/^[\[{"]/.test(trimmed) || /^[-+]?\d/.test(trimmed)) {
    try {
      const parsed = JSON.parse(trimmed);
      if (parsed !== null && typeof parsed === "object") {
        return finish("json", jsonLines(parsed), JSON.stringify(parsed).slice(0, 900));
      }
    } catch (_) { /* not JSON */ }
  }

  // 2) CSV / TSV
  const csv = tryCsv(trimmed);
  if (csv) return finish("table", csv.lines, csv.excerpt);

  // 3) Plain text / markdown / logs
  return finish("text", textLines(trimmed, basic), trimmed.slice(0, 900));
}

// Preview of Split's part names. The real names are made in Rust
// (tools/split.rs `part_names`); this mirrors it closely enough to preview.

const BAD = /[<>:"/\\|?*\u0000-\u001f]/g;

export function sanitize(name: string): string {
  let s = name.replace(BAD, "_").trim().replace(/[. ]+$/, "");
  if ([...s].length > 120) s = [...s].slice(0, 120).join("").replace(/[. ]+$/, "");
  if (/^(con|prn|aux|nul|com[1-9]|lpt[1-9])$/i.test(s.split(".")[0])) s += "_";
  if (s.startsWith(".")) s = "_" + s.slice(1);
  return s || "part";
}

export function partName(template: string, stem: string, n: number, count: number, start: number, end: number, title = "") {
  const width = Math.max(2, String(count).length);
  return (
    sanitize(
      template
        .split("{name}").join(stem)
        .split("{n}").join(String(n).padStart(width, "0"))
        .split("{start}").join(String(start))
        .split("{end}").join(String(end))
        .split("{title}").join(title.trim() || stem),
    ) + ".pdf"
  );
}

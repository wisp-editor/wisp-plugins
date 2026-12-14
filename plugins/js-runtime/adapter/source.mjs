import { SourceMap } from "node:module";
import { fileURLToPath } from "node:url";
import { isAbsolute } from "node:path";

// Bun and Deno transpile each TS file separately. Use the runtime's file
// URL for the path. Never read an external map or trust a path inside it.
export function script({ url, sourceMapURL }) {
  const path = url.startsWith("file:") ? fileURLToPath(url) : url;
  if (!isAbsolute(path)) return;
  const lines = new Map();
  let map;
  if (
    sourceMapURL &&
    sourceMapURL.length < 8 * 1024 * 1024 &&
    /^data:application\/json(?:;charset=[^;,]+)?;base64,/.test(sourceMapURL)
  ) {
    try {
      const payload = JSON.parse(
        Buffer.from(sourceMapURL.split(",")[1], "base64"),
      );
      if (payload.sources.length === 1) {
        map = new SourceMap(payload);
        // The first segment in a generated line can refer to the previous
        // original line. Prefer the last mapped segment on that line.
        const count = payload.mappings.split(";").length;
        for (let line = 0; line < count; line++) {
          const entry = map.findEntry(line, 0x7fffffff);
          if (entry.generatedLine === line && !lines.has(entry.originalLine))
            lines.set(entry.originalLine, line);
        }
      }
    } catch {
      map = undefined;
      lines.clear();
    }
  }
  return {
    path,
    url,
    generated(line) {
      return lines.get(line) ?? line;
    },
    original(line, column) {
      const entry = map?.findEntry(line, column);
      if (entry?.generatedLine === line && entry.originalLine != null)
        return {
          line: entry.originalLine + 1,
          column: entry.originalColumn + 1,
        };
      return { line: line + 1, column: column + 1 };
    },
  };
}

/**
 * The launcher's argv line parser (phase B8.2).
 *
 * The launcher and the custom row accept a **whole argv on one line**. The parser is quote-aware so
 * a path with spaces survives, and it never invokes a shell: the values are the argv the terminal
 * daemon execs verbatim (the old launcher's "no shell" rule). It is deliberately small — no
 * variable expansion, no globbing, no operators: `;` is an ordinary character inside a value, and
 * an unclosed quote is a caller error rather than a guess.
 */

/** Why an argv line could not be parsed. */
export interface ArgvParseError {
  ok: false;
  message: string;
}

/** A parsed argv line. */
export interface ArgvParseOk {
  ok: true;
  values: string[];
}

/** Parse one quoted argv line. */
export function parseArgvLine(line: string): ArgvParseOk | ArgvParseError {
  const values: string[] = [];
  let current = "";
  let started = false;
  let quote: '"' | "'" | null = null;
  for (let index = 0; index < line.length; index += 1) {
    const character = line[index] ?? "";
    if (quote !== null) {
      if (character === quote) {
        quote = null;
      } else if (character === "\\" && quote === '"' && line[index + 1] === '"') {
        current += '"';
        index += 1;
      } else {
        current += character;
      }
      continue;
    }
    if (character === '"' || character === "'") {
      quote = character;
      started = true;
      continue;
    }
    if (/\s/.test(character)) {
      if (started || current.length > 0) {
        values.push(current);
        current = "";
        started = false;
      }
      continue;
    }
    current += character;
  }
  if (quote !== null) {
    return { ok: false, message: `unclosed ${quote} quote in the argv line` };
  }
  if (started || current.length > 0) values.push(current);
  return { ok: true, values };
}

/**
 * Render an argv array as the single command line the shell-backed `terminal_attach` path takes.
 * Each value is quoted only when it needs it (whitespace, quotes, or a leading/trailing space), so a
 * plain `lazygit` stays `lazygit` and `C:\Program Files\Claude\claude.exe` keeps its space.
 *
 * The engine's argv-verbatim create route is the lossless path; the shell command line is what the
 * step-9 Tauri command takes, so the launcher uses this and says so in its hint.
 */
export function argvToCommand(values: readonly string[]): string {
  return values
    .map((value) => {
      if (value.length === 0) return '""';
      if (/^[A-Za-z0-9_./:\\@+=,-]+$/.test(value)) return value;
      return `"${value.replace(/"/g, '\\"')}"`;
    })
    .join(" ");
}

/** The command line for a launcher row: the argv when it has one, else the shell. */
export function launchCommand(values: readonly string[]): string | null {
  if (values.length === 0) return null;
  return argvToCommand(values);
}

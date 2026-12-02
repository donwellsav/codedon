/**
 * The raw Tauri Channel byte sink for one terminal pane.
 *
 * The shell sends `InvokeResponseBody::Raw(bytes)`; Tauri's JS `Channel` delivers it as an
 * `ArrayBuffer` (WebView2) or a `Uint8Array`-backed payload, **never** as a JSON number array. This
 * module normalises whatever arrives into a `Uint8Array` and hands it to xterm's `write`, and counts
 * the bytes so the throughput harness can read a real number from the pane.
 *
 * It deliberately has no xterm dependency so it is testable in Node.
 */

/** The subset of xterm's `Terminal` this module needs. */
export interface ByteSink {
  write(data: Uint8Array): void;
}

/** What a Tauri Channel's `onmessage` can receive for a raw body. */
export type RawMessage = ArrayBuffer | ArrayBufferView | Uint8Array | number[];

/** Normalise a raw Channel payload to bytes. Throws on a JSON-encoded body (the old trap). */
export function toBytes(message: RawMessage): Uint8Array {
  if (message instanceof Uint8Array) return message;
  if (message instanceof ArrayBuffer) return new Uint8Array(message);
  if (ArrayBuffer.isView(message)) {
    return new Uint8Array(message.buffer, message.byteOffset, message.byteLength);
  }
  if (Array.isArray(message)) {
    // A JSON number array is what `Channel<Vec<u8>>` produces. Accept it for robustness but flag
    // it: the shell's `terminal_attach` is typed to the raw body, and this path must stay cold.
    return Uint8Array.from(message);
  }
  throw new Error("terminal byte channel delivered a non-binary message");
}

/** Counters the diagnostics line shows (and the throughput harness samples). */
export interface SinkStats {
  chunks: number;
  bytes: number;
  lastChunkBytes: number;
  /** Chunks that arrived as a JSON number array (should stay 0 in production). */
  jsonChunks: number;
}

/** A pane's sink: normalise, count, write. */
export class TerminalByteSink {
  private readonly stats: SinkStats = { chunks: 0, bytes: 0, lastChunkBytes: 0, jsonChunks: 0 };
  private readonly target: ByteSink;

  constructor(target: ByteSink) {
    this.target = target;
  }

  /** Feed one Channel message. Returns the byte length delivered. */
  push(message: RawMessage): number {
    if (Array.isArray(message)) this.stats.jsonChunks += 1;
    const bytes = toBytes(message);
    this.stats.chunks += 1;
    this.stats.bytes += bytes.byteLength;
    this.stats.lastChunkBytes = bytes.byteLength;
    this.target.write(bytes);
    return bytes.byteLength;
  }

  /** A snapshot of the counters (copied; callers may not mutate them). */
  snapshot(): SinkStats {
    return { ...this.stats };
  }
}

/** Bytes per second over a wall-clock window, for the diagnostics line. */
export function bytesPerSecond(stats: SinkStats, elapsedMs: number): number {
  if (elapsedMs <= 0) return 0;
  return (stats.bytes / elapsedMs) * 1000;
}

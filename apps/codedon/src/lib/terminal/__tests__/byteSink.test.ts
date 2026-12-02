import { describe, expect, it } from "vitest";

import { TerminalByteSink, bytesPerSecond, toBytes } from "../byteSink";

class Collector {
  public readonly writes: Uint8Array[] = [];
  write(data: Uint8Array): void {
    this.writes.push(data);
  }
  get total(): number {
    return this.writes.reduce((sum, chunk) => sum + chunk.byteLength, 0);
  }
}

describe("raw terminal byte channel", () => {
  it("passes an ArrayBuffer straight to the renderer", () => {
    const bytes = new Uint8Array([27, 91, 50, 74]);
    const collector = new Collector();
    const sink = new TerminalByteSink(collector);
    expect(sink.push(bytes.buffer)).toBe(4);
    expect(collector.total).toBe(4);
    expect(Array.from(collector.writes[0])).toEqual([27, 91, 50, 74]);
  });

  it("handles a Uint8Array view with a byte offset", () => {
    const buffer = new Uint8Array([0, 0, 1, 2, 3]).buffer;
    const view = new Uint8Array(buffer, 2, 2);
    expect(Array.from(toBytes(view))).toEqual([1, 2]);
  });

  it("accepts the ArrayBufferView family", () => {
    const buffer = new ArrayBuffer(4);
    const view = new DataView(buffer, 1, 2);
    expect(toBytes(view).byteLength).toBe(2);
  });

  it("counts bytes and chunks for the throughput diagnostics", () => {
    const collector = new Collector();
    const sink = new TerminalByteSink(collector);
    sink.push(new Uint8Array(1024));
    sink.push(new Uint8Array(2048));
    expect(sink.snapshot()).toEqual({
      chunks: 2,
      bytes: 3072,
      lastChunkBytes: 2048,
      jsonChunks: 0,
    });
    expect(bytesPerSecond(sink.snapshot(), 1000)).toBeCloseTo(3072, 3);
    expect(bytesPerSecond(sink.snapshot(), 0)).toBe(0);
  });

  it("flags a JSON number array delivery (the Channel<Vec<u8>> trap)", () => {
    const collector = new Collector();
    const sink = new TerminalByteSink(collector);
    sink.push([27, 91, 50, 74]);
    expect(sink.snapshot().jsonChunks).toBe(1);
    expect(collector.total).toBe(4);
  });

  it("refuses a non-binary message", () => {
    expect(() => toBytes("not bytes" as unknown as ArrayBuffer)).toThrow();
  });
});

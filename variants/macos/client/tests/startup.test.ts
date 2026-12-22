import assert from "node:assert/strict";
import test from "node:test";

test("macOS Worker 加载模块时不能与主线程同时初始化 WebKit 解码器", async (t) => {
  let probes = 0;
  for (const key of ["Worker", "VideoFrame", "EncodedVideoChunk", "VideoDecoder"]) {
    const previous = Object.getOwnPropertyDescriptor(globalThis, key);
    Object.defineProperty(globalThis, key, { configurable: true, value: class {
      static async isConfigSupported() { probes++; return { supported: true }; }
    }});
    t.after(() => {
      if (previous) Object.defineProperty(globalThis, key, previous);
      else Reflect.deleteProperty(globalThis, key);
    });
  }
  const { VideoPlayer } = await import("../src/lib/video.ts");
  assert.equal(probes, 0);
  const options = {} as ConstructorParameters<typeof VideoPlayer>[0];
  new VideoPlayer(options);
  new VideoPlayer(options);
  assert.equal(probes, 1);
});

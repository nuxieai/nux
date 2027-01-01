import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

const hostUrl = new URL("./webgpu-host.js", import.meta.url);
const hostSource = await readFile(hostUrl, "utf8");
const replayHtml = await readFile(new URL("./index.html", import.meta.url), "utf8");

async function loadFreshHost() {
  return import(
    `data:text/javascript;base64,${Buffer.from(hostSource).toString("base64")}#${crypto.randomUUID()}`
  );
}

function fakeSession(label) {
  let loseDevice;
  const submitted = [];
  const shaderModules = [];
  const context = {
    currentTextureCalls: 0,
    getCurrentTexture() {
      this.currentTextureCalls += 1;
      return { label: `${label}-surface-texture` };
    },
  };
  const queue = {
    async onSubmittedWorkDone() {
      submitted.push(label);
    },
  };
  const device = {
    destroyed: false,
    features: new Set(),
    limits: {},
    lost: new Promise((resolve) => { loseDevice = resolve; }),
    queue,
    addEventListener() {},
    createShaderModule(descriptor) {
      shaderModules.push(descriptor);
      return descriptor;
    },
    destroy() {
      this.destroyed = true;
    },
  };
  const adapter = {
    features: new Set(),
    async requestDevice() {
      return device;
    },
  };
  const canvas = {
    width: 32,
    height: 24,
    getContext(kind) {
      assert.equal(kind, "webgpu");
      return context;
    },
  };
  return { adapter, canvas, context, device, shaderModules, submitted, loseDevice };
}

for (const phase of ["before submission", "during submission"]) {
  test(`reports device loss ${phase} without poisoning another canvas`, async () => {
    const first = fakeSession("lost");
    const second = fakeSession("healthy");
    const adapters = [first.adapter, second.adapter];
    Object.defineProperty(globalThis, "navigator", {
      configurable: true,
      value: { gpu: { requestAdapter: async () => adapters.shift() } },
    });
    const host = await loadFreshHost();
    const firstId = await host.prepareWebGpu(first.canvas);
    const secondId = await host.prepareWebGpu(second.canvas);
    try {
      let pending;
      if (phase === "during submission") {
        first.device.queue.onSubmittedWorkDone = () => new Promise(() => {});
        pending = host.waitForWebGpu(firstId);
      }
      first.loseDevice({ reason: "destroyed", message: "test device loss" });
      await first.device.lost;
      await assert.rejects(pending ?? host.waitForWebGpu(firstId), /device lost.*test device loss/i);
      await host.waitForWebGpu(secondId);
      assert.deepEqual(second.submitted, ["healthy"]);
    } finally {
      host.releaseWebGpu(firstId);
      host.releaseWebGpu(secondId);
    }
  });
}

test("keeps prepared WebGPU canvases isolated by session", async () => {
  const first = fakeSession("first");
  const second = fakeSession("second");
  const adapters = [first.adapter, second.adapter];
  Object.defineProperty(globalThis, "navigator", {
    configurable: true,
    value: {
      gpu: {
        async requestAdapter() {
          return adapters.shift() ?? null;
        },
      },
    },
  });
  const host = await loadFreshHost();
  const firstSessionId = await host.prepareWebGpu(first.canvas);
  const secondSessionId = await host.prepareWebGpu(second.canvas);
  assert.notEqual(firstSessionId, secondSessionId);

  const memory = new WebAssembly.Memory({ initial: 1 });
  const imports = host.createWebGpuImports(() => ({
    memory,
    __wbindgen_free() {},
    __wbindgen_malloc() {
      return 1024;
    },
  }));
  const firstInstance = imports.wgpuCreateInstance();
  const secondInstance = imports.wgpuCreateInstance();
  const firstSurface = imports.wgpuInstanceCreateSurface(firstInstance, 0);
  const secondSurface = imports.wgpuInstanceCreateSurface(secondInstance, 0);
  imports.wgpuSurfaceGetCurrentTexture(firstSurface, 16);
  imports.wgpuSurfaceGetCurrentTexture(secondSurface, 32);

  assert.equal(first.context.currentTextureCalls, 1);
  assert.equal(second.context.currentTextureCalls, 1);
  await host.waitForWebGpu(firstSessionId);
  await host.waitForWebGpu(secondSessionId);
  assert.deepEqual(first.submitted, ["first"]);
  assert.deepEqual(second.submitted, ["second"]);

  host.releaseWebGpu(firstSessionId);
  assert.equal(first.device.destroyed, true);
  assert.equal(second.device.destroyed, false);
  await assert.rejects(
    host.waitForWebGpu(firstSessionId),
    /session .* is unavailable/i,
  );
  await host.waitForWebGpu(secondSessionId);
  host.releaseWebGpu(secondSessionId);
  assert.equal(second.device.destroyed, true);
});

test("ordinary queue submission does not allocate a capture buffer", () => {
  const queueSubmit = hostSource.slice(
    hostSource.indexOf("wgpuQueueSubmit:"),
    hostSource.indexOf("wgpuQueueWriteBuffer:"),
  );
  assert.ok(queueSubmit.includes("object(queue).submit(values)"));
  assert.ok(!queueSubmit.includes("createBuffer"));
  assert.ok(!queueSubmit.includes("copyTextureToBuffer"));
});

test("provides exact GPU-canvas ownership and dynamic-state imports", async () => {
  const host = await loadFreshHost();
  const imports = host.createWebGpuImports(() => null);

  assert.equal(typeof imports.wgpuSamplerAddRef, "function");
  assert.equal(
    typeof imports.wgpuRenderPassEncoderSetBlendConstant,
    "function",
  );
});

test("decodes Wagyu shader descriptors with their exact wasm32 layout", async () => {
  const session = fakeSession("shader");
  Object.defineProperty(globalThis, "navigator", {
    configurable: true,
    value: {
      gpu: {
        async requestAdapter() {
          return session.adapter;
        },
      },
    },
  });
  const host = await loadFreshHost();
  const sessionId = await host.prepareWebGpu(session.canvas);
  const memory = new WebAssembly.Memory({ initial: 1 });
  const callbacks = new Map();
  let allocation = 4096;
  const wasm = {
    memory,
    __indirect_function_table: {
      get(index) {
        return callbacks.get(index);
      },
    },
    __wbindgen_free() {},
    __wbindgen_malloc(size, alignment = 1) {
      allocation = Math.ceil(allocation / alignment) * alignment;
      const pointer = allocation;
      allocation += size;
      return pointer;
    },
  };
  const imports = host.createWebGpuImports(() => wasm);
  const words = new Uint32Array(memory.buffer);
  const registerCallback = (callbackInfo, callbackIndex, callback) => {
    callbacks.set(callbackIndex, callback);
    words[(callbackInfo + 8) >>> 2] = callbackIndex;
  };

  let adapterHandle;
  registerCallback(64, 1, (_status, handle) => {
    adapterHandle = handle;
  });
  const instanceHandle = imports.wgpuCreateInstance();
  imports.wgpuInstanceRequestAdapter(instanceHandle, 0, 64);

  let deviceHandle;
  registerCallback(96, 2, (_status, handle) => {
    deviceHandle = handle;
  });
  imports.wgpuAdapterRequestDevice(adapterHandle, 0, 96);

  const descriptor = 256;
  const chain = 512;
  const sourcePointer = 1024;
  const source = "@vertex fn vertex_main() -> @builtin(position) vec4f { return vec4f(); }";
  const sourceBytes = new TextEncoder().encode(source);
  new Uint8Array(memory.buffer).set(sourceBytes, sourcePointer);
  words[descriptor >>> 2] = chain;
  words[(chain + 4) >>> 2] = 393228;
  words[(chain + 8) >>> 2] = sourceBytes.length;
  words[(chain + 12) >>> 2] = sourcePointer;
  words[(chain + 16) >>> 2] = 3;

  imports.wgpuDeviceCreateShaderModule(deviceHandle, descriptor);

  assert.deepEqual(session.shaderModules, [{ label: undefined, code: source }]);
  host.releaseWebGpu(sessionId);
});

test("copies a lent external image into a texture and reports rejections", async () => {
  const session = fakeSession("external");
  const copies = [];
  session.device.queue.copyExternalImageToTexture = (source, destination, size) => {
    if (source.source.closed) throw new Error("VideoFrame is closed");
    copies.push({ source, destination, size });
  };
  session.device.createTexture = (descriptor) => ({ descriptor });
  Object.defineProperty(globalThis, "navigator", {
    configurable: true,
    value: {
      gpu: {
        async requestAdapter() {
          return session.adapter;
        },
      },
    },
  });
  const host = await loadFreshHost();
  assert.equal(globalThis.__nuxieWebGpuPlatform.importExternalImage, host.importExternalImage);
  assert.equal(globalThis.__nuxieWebGpuPlatform.releaseExternalImage, host.releaseExternalImage);
  const sessionId = await host.prepareWebGpu(session.canvas);
  const memory = new WebAssembly.Memory({ initial: 1 });
  const callbacks = new Map();
  const wasm = {
    memory,
    __indirect_function_table: { get: (index) => callbacks.get(index) },
    __wbindgen_free() {},
    __wbindgen_malloc() {
      return 2048;
    },
  };
  const imports = host.createWebGpuImports(() => wasm);
  const words = new Uint32Array(memory.buffer);
  const registerCallback = (callbackInfo, callbackIndex, callback) => {
    callbacks.set(callbackIndex, callback);
    words[(callbackInfo + 8) >>> 2] = callbackIndex;
  };
  let adapterHandle;
  registerCallback(64, 1, (_status, handle) => {
    adapterHandle = handle;
  });
  imports.wgpuInstanceRequestAdapter(imports.wgpuCreateInstance(), 0, 64);
  let deviceHandle;
  registerCallback(96, 2, (_status, handle) => {
    deviceHandle = handle;
  });
  imports.wgpuAdapterRequestDevice(adapterHandle, 0, 96);
  const queue = imports.wgpuDeviceGetQueue(deviceHandle);

  const descriptor = 256;
  words[(descriptor + 24) >>> 2] = 2; // 2d
  words[(descriptor + 28) >>> 2] = 64;
  words[(descriptor + 32) >>> 2] = 32;
  words[(descriptor + 36) >>> 2] = 1;
  words[(descriptor + 40) >>> 2] = 22; // rgba8unorm
  words[(descriptor + 44) >>> 2] = 1;
  words[(descriptor + 48) >>> 2] = 1;
  const texture = imports.wgpuDeviceCreateTexture(deviceHandle, descriptor);

  const frame = { closed: false };
  const lent = host.importExternalImage(frame);
  assert.equal(
    imports.nuxieWgpuQueueCopyExternalImageToTexture(queue, lent, texture, 64, 32),
    1,
  );
  assert.equal(host.releaseExternalImage(lent), undefined);
  assert.equal(copies.length, 1);
  assert.equal(copies[0].source.source, frame);
  assert.equal(copies[0].destination.colorSpace, "srgb");
  assert.equal(copies[0].destination.premultipliedAlpha, true);
  assert.deepEqual(copies[0].destination.texture.descriptor.size, {
    width: 64,
    height: 32,
    depthOrArrayLayers: 1,
  });
  assert.deepEqual(copies[0].size, { width: 64, height: 32 });

  const closed = host.importExternalImage({ closed: true });
  assert.equal(
    imports.nuxieWgpuQueueCopyExternalImageToTexture(queue, closed, texture, 64, 32),
    0,
  );
  assert.match(host.releaseExternalImage(closed), /VideoFrame is closed/);
  // A returned handle no longer names its source.
  assert.equal(
    imports.nuxieWgpuQueueCopyExternalImageToTexture(queue, lent, texture, 64, 32),
    0,
  );
  assert.equal(copies.length, 1);
  host.releaseWebGpu(sessionId);
});

// A session with a configured surface whose textures, copies and GPU waits are logged in order.
async function heldFrameHost() {
  const session = fakeSession("held");
  const other = fakeSession("other");
  const log = [];
  let frames = 0;
  const texture = (name) => ({ name, destroy: () => log.push(`destroy ${name}`) });
  session.context.configure = () => {};
  session.context.getCurrentTexture = () => texture(`canvas ${(frames += 1)}`);
  session.device.createTexture = ({ size, format, usage }) => {
    log.push(`make ${size.width}x${size.height} ${format} ${usage}`);
    return texture("held");
  };
  session.device.createRenderPipeline = () => ({});
  session.device.createCommandEncoder = () => ({
    copyTextureToTexture: (from, to, size) =>
      log.push(`copy ${from.texture.name} to ${to.texture.name} ${size.width}x${size.height}`),
    finish: () => ({}),
  });
  session.device.queue.submit = () => log.push("submit");
  let finishGpu;
  session.device.queue.onSubmittedWorkDone = () =>
    new Promise((resolve) => {
      finishGpu = resolve;
    });
  Object.defineProperty(globalThis, "navigator", {
    configurable: true,
    value: { gpu: { requestAdapter: async () => session.adapter } },
  });
  const host = await loadFreshHost();
  const id = await host.prepareWebGpu(session.canvas);
  const memory = new WebAssembly.Memory({ initial: 1 });
  const callbacks = new Map();
  const imports = host.createWebGpuImports(() => ({
    memory,
    __indirect_function_table: { get: (index) => callbacks.get(index) },
    __wbindgen_free() {},
    __wbindgen_malloc: () => 2048,
  }));
  const words = new Uint32Array(memory.buffer);
  const handles = [];
  for (const [info, index] of [[64, 1], [96, 2]]) {
    callbacks.set(index, (_status, handle) => handles.push(handle));
    words[(info + 8) >>> 2] = index;
  }
  const instance = imports.wgpuCreateInstance();
  imports.wgpuInstanceRequestAdapter(instance, 0, 64);
  imports.wgpuAdapterRequestDevice(handles[0], 0, 96);
  const surface = imports.wgpuInstanceCreateSurface(instance, 0);
  const configuration = 256;
  words[(configuration + 4) >>> 2] = handles[1];
  words[(configuration + 8) >>> 2] = 22; // rgba8unorm
  words[(configuration + 16) >>> 2] = 0x17;
  imports.wgpuSurfaceConfigure(surface, configuration);
  return {
    host,
    id,
    log,
    canvas: session.canvas,
    // Another session of the host's, drawing to the same canvas.
    takeOver: async () => {
      other.device.queue.onSubmittedWorkDone = async () => {};
      session.adapter = other.adapter;
      await host.prepareWebGpu(session.canvas);
      imports.wgpuInstanceCreateSurface(imports.wgpuCreateInstance(), 0);
    },
    draw: () => imports.wgpuSurfaceGetCurrentTexture(surface, 16),
    buildPipeline: () => imports.wgpuDeviceCreateRenderPipeline(handles[1], 4096),
    finishGpu: () => finishGpu(),
  };
}

const turn = () => new Promise((resolve) => setImmediate(resolve));

test("a held frame that builds a pipeline reaches the canvas once the GPU is done", async () => {
  const { host, id, log, draw, buildPipeline, finishGpu } = await heldFrameHost();
  host.holdWebGpuFrame(id);
  draw();
  buildPipeline();
  const shown = host.showWebGpuFrame(id);
  await turn();
  assert.deepEqual(log, ["make 32x24 rgba8unorm 23"]);
  finishGpu();
  await shown;
  assert.deepEqual(log.slice(1), ["copy held to canvas 1 32x24", "submit", "destroy held"]);
  // From then on frames draw straight to the canvas.
  log.length = 0;
  draw();
  assert.equal(host.showWebGpuFrame(id), true);
  assert.deepEqual(log, []);
  host.releaseWebGpu(id);
});

test("a held frame with nothing to compile reaches the canvas in the same task", async () => {
  const { host, id, log, draw } = await heldFrameHost();
  host.holdWebGpuFrame(id);
  draw();
  assert.equal(host.showWebGpuFrame(id), true);
  assert.deepEqual(log.slice(1), ["copy held to canvas 1 32x24", "submit", "destroy held"]);
  host.releaseWebGpu(id);
});

test("no canvas on a device gets a frame while the device has pipelines to compile", async () => {
  const { host, id, log, draw, buildPipeline, finishGpu } = await heldFrameHost();
  // Built for another canvas: this one did not ask to be held.
  buildPipeline();
  draw();
  const shown = host.showWebGpuFrame(id);
  await turn();
  assert.deepEqual(log, ["make 32x24 rgba8unorm 23"]);
  finishGpu();
  await shown;
  assert.deepEqual(log.slice(1), ["copy held to canvas 1 32x24", "submit", "destroy held"]);
  host.releaseWebGpu(id);
});

test("a canvas released while its held frame waits draws nothing more", async () => {
  const { host, id, log, draw, buildPipeline, finishGpu } = await heldFrameHost();
  host.holdWebGpuFrame(id);
  draw();
  buildPipeline();
  const shown = host.showWebGpuFrame(id);
  await turn();
  host.releaseWebGpu(id);
  finishGpu();
  await shown;
  assert.deepEqual(log.slice(1), ["destroy held"]);
});

test("a held frame waits again for a pipeline built while it waited", async () => {
  const { host, id, log, draw, buildPipeline, finishGpu } = await heldFrameHost();
  buildPipeline();
  draw();
  const shown = host.showWebGpuFrame(id);
  await turn();
  buildPipeline();
  finishGpu();
  await turn();
  assert.equal(log.length, 1);
  finishGpu();
  await shown;
  assert.deepEqual(log.slice(1), ["copy held to canvas 1 32x24", "submit", "destroy held"]);
  host.releaseWebGpu(id);
});

test("a held frame that was never shown is not put over the next one", async () => {
  const { host, id, log, draw } = await heldFrameHost();
  host.holdWebGpuFrame(id);
  draw();
  draw();
  assert.equal(host.showWebGpuFrame(id), true);
  assert.deepEqual(log.slice(1), ["destroy held"]);
  host.releaseWebGpu(id);
});

test("a held frame stays off a canvas that changed while it waited", async () => {
  for (const change of ["resized", "taken over"]) {
    const { host, id, log, draw, buildPipeline, finishGpu, canvas, takeOver } = await heldFrameHost();
    buildPipeline();
    draw();
    const shown = host.showWebGpuFrame(id);
    await turn();
    if (change === "resized") canvas.width = 64;
    else await takeOver();
    finishGpu();
    assert.equal(await shown, false, change);
    assert.deepEqual(log.slice(1), ["destroy held"], change);
    host.releaseWebGpu(id);
  }
});

test("replay schedules explicit capture before yielding the surface texture", () => {
  const captureIndex = replayHtml.indexOf(
    "const capture = captureWebGpuPixels(sessionId)",
  );
  const waitIndex = replayHtml.indexOf("await waitForWebGpu(sessionId)");
  assert.ok(captureIndex >= 0);
  assert.ok(waitIndex > captureIndex);
});

test("replay exposes the captured center pixel to content probes", () => {
  assert.match(replayHtml, /const sampledRgba = Array\.from\(/);
  assert.match(replayHtml, /sampledRgba,/);
});

test("prepareWebGpuShared reuses one refcounted device per pool key and recovers after loss", async () => {
  const shared = fakeSession("editor-pool");
  let unconfigured = 0;
  const secondCanvas = {
    width: 280,
    height: 360,
    getContext(kind) {
      assert.equal(kind, "webgpu");
      return {
        unconfigure() {
          unconfigured += 1;
        },
        getCurrentTexture() {
          return { label: "panel-surface" };
        },
      };
    },
  };
  const recovery = fakeSession("editor-recovery");
  let adapterRequests = 0;
  const adapters = [shared.adapter, recovery.adapter];
  Object.defineProperty(globalThis, "navigator", {
    configurable: true,
    value: {
      gpu: {
        async requestAdapter() {
          adapterRequests += 1;
          return adapters.shift() ?? null;
        },
      },
    },
  });

  const host = await loadFreshHost();
  assert.equal(globalThis.__nuxieWebGpuPlatform.prepareShared, host.prepareWebGpuShared);

  const mainId = await host.prepareWebGpuShared(shared.canvas, "editor");
  const panelId = await host.prepareWebGpuShared(secondCanvas, "editor");
  assert.equal(adapterRequests, 1, "panel canvas must reuse editor GPUDevice");

  const memory = new WebAssembly.Memory({ initial: 1 });
  const imports = host.createWebGpuImports(() => ({
    memory,
    __wbindgen_free() {},
    __wbindgen_malloc() {
      return 1024;
    },
  }));
  const mainInst = imports.wgpuCreateInstance();
  const panelInst = imports.wgpuCreateInstance();
  imports.wgpuInstanceCreateSurface(mainInst, 0);
  imports.wgpuInstanceCreateSurface(panelInst, 0);

  // Releasing the panel unconfigures its surface without destroying the shared device.
  host.releaseWebGpu(panelId);
  assert.equal(unconfigured, 1);
  assert.equal(shared.device.destroyed, false);
  await host.waitForWebGpu(mainId);

  // Device loss invalidates the pool and wakes subsequent opens with a fresh device.
  shared.loseDevice({ reason: "destroyed", message: "gpu reset" });
  await shared.device.lost;
  await assert.rejects(host.waitForWebGpu(mainId), /device lost.*gpu reset/i);
  host.releaseWebGpu(mainId);
  assert.equal(shared.device.destroyed, true);

  const recoveredId = await host.prepareWebGpuShared(shared.canvas, "editor");
  assert.equal(adapterRequests, 2, "pool must recover with a new adapter/device after loss");
  await host.waitForWebGpu(recoveredId);
  host.releaseWebGpu(recoveredId);
  assert.equal(recovery.device.destroyed, true);
});

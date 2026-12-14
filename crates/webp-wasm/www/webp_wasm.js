// Loader for webp_wasm.wasm (the Rust port's decoder, crates/webp-wasm). An ES module; works in browsers and Node.
//
//   import { loadWebP } from './webp_wasm.js';
//   const webp = await loadWebP('./webp_wasm.wasm');   // URL (browser) or Uint8Array / ArrayBuffer of the module
//   const image = webp.decode(bytes);                   // {width, height, data: Uint8ClampedArray (RGBA)} or null
//
// Counterpart of upstream webp_js's `Module.cwrap('WebPToSDL', 'number', ['array', 'number'])`.
export async function loadWebP(source) {
  let instance;
  if (typeof source === 'string') {
    const response = await fetch(source);
    if (WebAssembly.instantiateStreaming && response.headers.get('Content-Type') === 'application/wasm') {
      ({ instance } = await WebAssembly.instantiateStreaming(response, {}));
    } else {
      ({ instance } = await WebAssembly.instantiate(await response.arrayBuffer(), {}));
    }
  } else {
    ({ instance } = await WebAssembly.instantiate(source, {}));
  }
  const x = instance.exports;
  return {
    exports: x,
    version: x.WebPGetDecoderVersion(),
    // Decodes a still WebP file to RGBA. Returns null when the data is not a decodable (non-animated) WebP.
    decode(bytes) {
      bytes = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
      const ptr = x.WebPMalloc(Math.max(bytes.length, 1));
      if (!ptr) return null;
      new Uint8Array(x.memory.buffer, ptr, bytes.length).set(bytes); // after the call: memory may have grown
      const ok = x.WebPToCanvas(ptr, bytes.length);
      x.WebPFree(ptr);
      if (!ok) return null;
      const width = x.WebPCanvasWidth();
      const height = x.WebPCanvasHeight();
      const pixels = new Uint8ClampedArray(x.memory.buffer, x.WebPCanvasPixels(), width * height * 4);
      return { width, height, data: new Uint8ClampedArray(pixels) }; // copy: the module's buffer is reused
    },
  };
}

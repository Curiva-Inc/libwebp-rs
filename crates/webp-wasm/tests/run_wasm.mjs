// Loads webp_wasm.wasm in Node and compares every decode against the expected bytes produced by the ORIGINAL C
// decoder (written by tests/node_vs_c.rs). Usage: node run_wasm.mjs <module.wasm> <dir with manifest.json>
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const [wasmPath, dir] = process.argv.slice(2);
const manifest = JSON.parse(readFileSync(join(dir, 'manifest.json'), 'utf8'));
const { instance } = await WebAssembly.instantiate(readFileSync(wasmPath), {});
const x = instance.exports;
const mem = () => new Uint8Array(x.memory.buffer);
const i32 = (p) => new Int32Array(x.memory.buffer, p, 1)[0];

const MODES = { rgba: x.WebPDecodeRGBA, bgra: x.WebPDecodeBGRA, argb: x.WebPDecodeARGB, rgb: x.WebPDecodeRGB, bgr: x.WebPDecodeBGR };
const BPP = { rgba: 4, bgra: 4, argb: 4, rgb: 3, bgr: 3 };

let cases = 0, mismatches = 0, okFiles = 0, failFiles = 0;
const bad = [];
function check(name, what, cond) {
  cases++;
  if (!cond) { mismatches++; if (bad.length < 20) bad.push(`${name}: ${what}`); }
}

console.log('WebPGetDecoderVersion = 0x' + x.WebPGetDecoderVersion().toString(16), '(expected 0x10600)');
for (const e of manifest) {
  const data = readFileSync(join(dir, e.file));
  const inp = x.WebPMalloc(data.length);
  mem().set(data, inp);
  const wh = x.WebPMalloc(8);
  // WebPGetInfo
  const info = x.WebPGetInfo(inp, data.length, wh, wh + 4);
  check(e.file, `WebPGetInfo ok=${info} expected ${e.info_ok}`, (info !== 0) === e.info_ok);
  if (e.info_ok) check(e.file, `size ${i32(wh)}x${i32(wh + 4)} expected ${e.w}x${e.h}`, i32(wh) === e.w && i32(wh + 4) === e.h);
  for (const [m, fn] of Object.entries(MODES)) {
    const exp = e.expected[m];
    mem().fill(0, wh, wh + 8);
    const out = fn(inp, data.length, wh, wh + 4);
    if (exp === null) {
      check(e.file, `${m}: C failed but wasm returned ${out}`, out === 0);
      continue;
    }
    check(e.file, `${m}: wasm failed, C succeeded`, out !== 0);
    if (out === 0) continue;
    const want = readFileSync(join(dir, exp));
    const w = i32(wh), h = i32(wh + 4);
    check(e.file, `${m}: size ${w}x${h} vs C ${e.w}x${e.h}`, w === e.w && h === e.h);
    const got = mem().subarray(out, out + w * h * BPP[m]);
    check(e.file, `${m}: ${got.length} bytes vs C ${want.length}`, got.length === want.length);
    check(e.file, `${m}: pixels differ from the C decoder`, Buffer.compare(Buffer.from(got), want) === 0);
    x.WebPFree(out);
  }
  // WebPToCanvas must equal the RGBA output.
  const ok = x.WebPToCanvas(inp, data.length);
  if (e.expected.rgba === null) {
    check(e.file, 'WebPToCanvas succeeded on a file the C decoder rejects', ok === 0 && x.WebPCanvasPixels() === 0);
    failFiles++;
  } else {
    okFiles++;
    check(e.file, 'WebPToCanvas failed', ok === 1);
    if (ok === 1) {
      const w = x.WebPCanvasWidth(), h = x.WebPCanvasHeight();
      const want = readFileSync(join(dir, e.expected.rgba));
      const got = mem().subarray(x.WebPCanvasPixels(), x.WebPCanvasPixels() + w * h * 4);
      check(e.file, 'WebPToCanvas pixels differ from the C decoder', w === e.w && h === e.h && Buffer.compare(Buffer.from(got), want) === 0);
    }
  }
  x.WebPFree(wh);
  x.WebPFree(inp);
}
console.log(`wasm vs C: ${manifest.length} files (${okFiles} decodable, ${failFiles} rejected by the C), ${cases} comparisons, ${mismatches} mismatches`);
for (const b of bad) console.log('MISMATCH', b);
process.exit(mismatches === 0 ? 0 : 1);

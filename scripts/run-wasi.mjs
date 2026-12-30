// Runs one WebAssembly program: node run-wasi.mjs <module> <directory for />
import { readFile } from "node:fs/promises";
import { WASI } from "node:wasi";

const [module, root] = process.argv.slice(2);
const wasi = new WASI({
  version: "preview1",
  args: [module],
  env: { YAR_MEMORY_CHECK: "1" },
  preopens: { "/": root },
  returnOnExit: true,
});
const compiled = await WebAssembly.compile(await readFile(module));
const instance = await WebAssembly.instantiate(compiled, wasi.getImportObject());
process.exitCode = wasi.start(instance);

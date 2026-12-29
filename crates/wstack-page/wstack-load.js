// Loads the program of a page that Trunk built. Trunk's own loader leaves the page empty when the program
// does not come; this one shows what the page has for that. Whatever goes wrong later is the program's.

const { js, wasm } = document.querySelector("script[data-wasm]").dataset;
const waiting = document.getElementById("loading");
const failed = document.getElementById("failed");

async function compile(address) {
  const answer = await fetch(address);
  if (!answer.ok) throw new Error(`${address}: ${answer.status}`);
  // Safari has it since version 15.
  if (WebAssembly.compileStreaming) return WebAssembly.compileStreaming(answer);
  return WebAssembly.compile(await answer.arrayBuffer());
}

Promise.all([import(js), compile(wasm)]).then(
  ([program, code]) => {
    if (waiting) waiting.remove();
    if (failed) failed.remove();
    return program.default({ module_or_path: code });
  },
  (error) => {
    console.error("the page did not load:", error);
    if (waiting) waiting.hidden = true;
    if (failed) failed.hidden = false;
  },
);

import { readFileSync } from 'node:fs';
import { expect, test } from '@playwright/test';

// The limiter by itself, as the browser's audio thread runs it: blocks of 128 samples.

const RATE = 48_000;
const BLOCK = 128;
type Sides = Float32Array[];
type Limiter = { process: (inputs: Sides[], outputs: Sides[]) => boolean };

const limiter = (): Limiter => {
  const file = new URL('../../crates/wstack-listen/limiter.js', import.meta.url);
  // It is a module; what it tells the page is of no use here.
  const text = readFileSync(file, 'utf8').replace('export function', 'function').replace('import.meta.url', '""');
  let Made!: new () => Limiter;
  const register = (_: string, made: new () => Limiter) => (Made = made);
  new Function('AudioWorkletProcessor', 'registerProcessor', 'sampleRate', text)(class {}, register, RATE);
  return new Made();
};

/** Noise that is often too loud, the same at each run. */
const noise = (sides: number, blocks: number): Sides[] => {
  let seed = 1;
  const next = () => ((seed = (seed * 48_271) % 2_147_483_647) / 2_147_483_647) * 2 - 1;
  return Array.from({ length: blocks }, (_, block) =>
    Array.from({ length: sides }, () => Float32Array.from({ length: BLOCK }, () => next() * (block % 3))),
  );
};
const silent = (sides: number): Sides => Array.from({ length: sides }, () => new Float32Array(BLOCK));

for (const [into, out] of [[2, 2], [1, 2], [1, 1], [2, 1]]) {
  test(`${into} in and ${out} out: every sample is as the rule says`, () => {
    const it = limiter();
    const ceiling = 10 ** (-1 / 20);
    const release = Math.exp(-1 / (0.05 * RATE));
    let gain = 1;
    for (const input of noise(into, 400)) {
      const output = silent(out);
      const wanted = silent(out);
      expect(it.process([input], [output])).toBe(true);
      for (let i = 0; i < BLOCK; i++) {
        const peak = Math.max(...input.map((side) => Math.abs(side[i])));
        const target = peak > ceiling ? ceiling / peak : 1;
        gain = target < gain ? target : target + (gain - target) * release;
        wanted.forEach((side, c) => (side[i] = (input[c] ?? input[0])[i] * gain));
      }
      expect(output).toEqual(wanted);
    }
  });
}

test('without a sound its output stays silent', () => {
  const output = silent(2);
  expect(limiter().process([[]], [output])).toBe(true);
  expect(output).toEqual(silent(2));
});

test('it makes nothing in the memory while it runs', () => {
  const it = limiter();
  const second = noise(2, RATE / BLOCK);
  const [inputs, outputs] = [[second[0]], [silent(2)]];
  const run = () => {
    for (const block of second) {
      inputs[0] = block;
      it.process(inputs, outputs);
    }
  };
  // The engine gets to know it first.
  for (let n = 0; n < 20; n++) run();
  // Now and then the memory is cleaned in between, so the middle one of many counts.
  const some = second.slice(0, 40);
  const grown = Array.from({ length: 101 }, () => {
    const before = process.memoryUsage().heapUsed;
    for (const block of some) {
      inputs[0] = block;
      it.process(inputs, outputs);
    }
    return process.memoryUsage().heapUsed - before;
  }).sort((a, b) => a - b)[50];
  const start = performance.now();
  for (let n = 0; n < 10; n++) run();
  console.log(`10 s of loud noise in ${(performance.now() - start).toFixed(0)} ms, ${grown} bytes for 40 blocks`);
  // One number for each sample would be 80 kB; asking for the memory takes a little itself.
  expect(grown).toBeLessThan(20_000);
});

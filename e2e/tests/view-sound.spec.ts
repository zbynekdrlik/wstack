// A picture and the sound of the same moment: a beep at every full second, and the picture that is
// drawn when the beep is at the loudspeaker. It only writes down times: to read the canvas takes so
// long that the sound itself would stop.
import { type Page, expect, test } from '@playwright/test';
import { Picture, listen } from './view-helpers';

let said: string[];
let picture: Picture;
test.beforeEach(async ({ page }, info) => {
  said = listen(page);
  picture = new Picture(page, info);
  await picture.is('play');
  await page.addInitScript(() => {
    const beeps: number[] = [];
    const drawn: { at: number; grid: number }[] = [];
    Object.assign(window, { seen: { beeps, drawn } });
    // Which moment a picture is of stands in the head before its stream (message.rs).
    const grids = new Map<number, number>();
    const Chunk = EncodedVideoChunk;
    window.EncodedVideoChunk = class extends Chunk {
      constructor(init: EncodedVideoChunkInit) {
        super(init);
        const head = new DataView((init.data as Uint8Array).buffer);
        grids.set(init.timestamp, Number(head.getBigInt64(16, true)) / 1e6);
      }
    };
    const draw = CanvasRenderingContext2D.prototype.drawImage as any;
    CanvasRenderingContext2D.prototype.drawImage = function (this: any, what: any, ...how: any[]) {
      if (what instanceof VideoFrame) drawn.push({ at: performance.now(), grid: grids.get(what.timestamp)! });
      return draw.call(this, what, ...how);
    } as any;
    // What goes to the loudspeaker.
    const connect = AudioNode.prototype.connect as any;
    AudioNode.prototype.connect = function (this: AudioNode, to: any, ...more: any[]) {
      if (to === this.context.destination) {
        const context = this.context as AudioContext;
        context.audioWorklet.addModule('/ear.js').then(() => {
          const node = new AudioWorkletNode(context, 'ear');
          node.port.onmessage = ({ data }) => {
            const { contextTime, performanceTime } = context.getOutputTimestamp();
            const at = performanceTime! + (data - contextTime!) * 1000;
            if (at - (beeps.at(-1) ?? -Infinity) > 500) beeps.push(at);
          };
          connect.call(this, node);
          // It is silent, but nobody asks a node that leads nowhere.
          connect.call(node, context.destination);
        });
      }
      return connect.call(this, to, ...more);
    } as any;
  });
});
test.afterEach(() => picture.is('kill'));

/** How many ms after its own sound the picture was drawn that is there at the beep, for each beep so
 * far. Where the pictures stand within a second is another at each start of the server, so how old
 * the picture is at the beep would say nothing. */
const behind = (page: Page) =>
  page.evaluate(() => {
    const { beeps, drawn } = (window as any).seen as { beeps: number[]; drawn: { at: number; grid: number }[] };
    return beeps.slice(1).flatMap((at) => {
      const shown = drawn.findLast((one) => one.at <= at);
      if (!shown || at > drawn.at(-1)!.at) return [];
      const second = Math.round(shown.grid / 1000) * 1000;
      return [Math.round(shown.at - at - (shown.grid - second))];
    });
  });

const middle = (all: number[]) => [...all].sort((a, b) => a - b)[all.length >> 1];
// A picture stands for 33 ms.
const fits = (all: number[]) => all.filter((ms) => Math.abs(ms) < 20).length;
const key = (page: Page) => page.getByRole('button', { name: 'LISTEN' });
const late = async () => parseFloat(await picture.told('Delay').innerText());

test('while somebody listens, each picture is shown when its sound is heard', async ({ page }) => {
  // It hears one beep a second, and waits for sound and picture to come and go.
  test.setTimeout(120_000);
  // The beeps come until the server is gone.
  let gone = false;
  await page.routeWebSocket(/\/ws\/beep/, (ws) => {
    const server = ws.connectToServer();
    server.onMessage((message) => gone || ws.send(message));
  });
  await picture.open();
  await picture.moves();
  await key(page).click();
  // A busy machine draws one late now and then. One that does not follow never gets there.
  await expect.poll(async () => fits(await behind(page)), { timeout: 60_000 }).toBeGreaterThan(4);
  expect(await late()).toBeGreaterThan(60);

  // Without the sound it is at once again, whether it broke off or somebody ended it.
  gone = true;
  await picture.moves();
  await expect.poll(late, { timeout: 15_000 }).toBeLessThan(60);
  gone = false;
  await expect.poll(late, { timeout: 15_000 }).toBeGreaterThan(60);
  await key(page).click();
  await picture.moves();
  await expect.poll(late, { timeout: 15_000 }).toBeLessThan(60);
  expect(said).toEqual([]);
});

test('without following, the picture is long before its sound', async ({ page }) => {
  await picture.open('&free');
  await picture.moves();
  await key(page).click();
  await expect.poll(async () => (await behind(page)).length, { timeout: 20_000 }).toBeGreaterThan(6);
  const all = await behind(page);
  expect(middle(all)).toBeLessThan(-40);
  expect(fits(all)).toBeLessThan(3);
  expect(said).toEqual([]);
});

test('who leaves while pictures wait for their sound is asked nothing more', async ({ page }) => {
  await picture.open('&held');
  for (let i = 0; i < 3; i++) {
    await picture.moves();
    await expect.poll(late, { timeout: 15_000 }).toBeGreaterThan(400);
    await page.getByRole('button', { name: 'THERE' }).click();
    await expect(page.locator('canvas')).toHaveCount(0);
    await page.waitForTimeout(200);
    await page.getByRole('button', { name: 'THERE' }).click();
  }
  await picture.moves();
  expect(said).toEqual([]);
});

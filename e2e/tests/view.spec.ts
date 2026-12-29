// A real H.264 stream of a graphics card, through the real server half.
import { type WebSocketRoute, expect, test } from '@playwright/test';
import { Picture, listen } from './view-helpers';

let said: string[];
let picture: Picture;
test.beforeEach(async ({ page }, info) => {
  said = listen(page);
  picture = new Picture(page, info);
  await picture.is('play');
});
test.afterEach(() => picture.is('kill'));

test('the picture moves, and the page knows how old it is', async () => {
  await picture.open();
  await picture.moves();
  await expect(picture.told('Stream')).toHaveText('1280x720 avc1.640029');
  await expect(picture.told('Decoder')).toHaveText(/^(Hardware|Software)$/);
  const delay = async () => parseFloat(await picture.told('Delay').innerText());
  await expect.poll(delay).toBeGreaterThan(0);
  expect(await delay()).toBeLessThan(2000);
  await expect(picture.told('Clock')).toHaveText(/^\d+\.\d$/);
  expect(await picture.is('pages')).toBe(1);
  expect(said).toEqual([]);
});

test('several canvases show parts of the same picture', async ({ page }) => {
  await picture.open('&parts');
  await expect(picture.told('Why')).toHaveText('');
  const [upper, middle] = [picture.told('Upper'), picture.told('Middle')];
  for (const canvas of [upper, middle]) {
    await expect(canvas).toHaveJSProperty('width', 1280);
    await expect(canvas).toHaveJSProperty('height', 360);
  }
  // The middle half begins 180 lines lower, and has the number of the picture so much higher.
  const pairs = await page.evaluate(async () => {
    const copy = new OffscreenCanvas(32 * 24, 1).getContext('2d', { willReadFrequently: true })!;
    const number = (name: string, y: number) => {
      copy.drawImage(document.querySelector<HTMLCanvasElement>(`[aria-label=${name}]`)!, -48, -y);
      const row = copy.getImageData(0, 0, 32 * 24, 1).data;
      let number = 0;
      for (let bit = 0; bit < 32; bit++) number = number * 2 + (row[(bit * 24 + 12) * 4] > 127 ? 1 : 0);
      return number;
    };
    const seen = new Map<number, number>();
    const end = performance.now() + 10_000;
    while (performance.now() < end && seen.size < 8) {
      await new Promise(requestAnimationFrame);
      seen.set(number('Upper', 196), number('Middle', 16));
    }
    return [...seen];
  });
  expect(pairs.length).toBeGreaterThan(3);
  for (const [above, below] of pairs) expect(below).toBe(above);
  expect(said).toEqual([]);
});

test('it goes on by itself when the program or the server was away', async ({ page }) => {
  const sockets: WebSocketRoute[] = [];
  /** How many messages of the server do not get through. */
  let lose = 0;
  await page.routeWebSocket(/\/ws\/picture\//, (ws) => {
    const server = ws.connectToServer();
    ws.onMessage((message) => server.send(message));
    server.onMessage((message) => (lose > 0 ? lose-- : ws.send(message)));
    // The third is the one after the silence, and it gets everything.
    if (sockets.push(ws) === 3) lose = 0;
  });
  await picture.open();
  await picture.moves();

  await picture.is('kill');
  await expect(picture.told('Why')).toHaveText('NoProgram');
  await expect(picture.told('Detail')).toHaveText(/\(os error \d+\)$/);
  await picture.is('play');
  await picture.moves();

  await sockets[0].close();
  await expect.poll(() => sockets.length).toBe(2);
  await picture.moves();

  // Few enough that the server does not take it for a narrow line, on which it would wait. A real
  // connection loses no message and lives.
  const before = await picture.lost();
  lose = 3;
  await expect.poll(() => picture.lost()).toBeGreaterThanOrEqual(before + 2);
  await picture.moves();

  // A server whose machine went dark closes nothing.
  lose = Infinity;
  await expect(picture.told('Why')).toHaveText('Stalled');
  await expect.poll(() => sockets.length, { timeout: 15_000 }).toBe(3);
  await picture.moves();
  expect(said).toEqual([]);
});

test('an application can switch it off, and end it with the login', async () => {
  await picture.open();
  await picture.moves();
  await picture.is('off');
  await expect(picture.told('Why')).toHaveText('Off');
  await picture.is('on');
  await picture.moves();
  await picture.is('end');
  await expect(picture.told('Why')).toHaveText('NoServer');
  await picture.moves();
  expect(said).toEqual([]);
});

test('a player that is dropped leaves nothing behind', async ({ page }) => {
  await picture.open();
  await picture.moves();
  const there = page.getByRole('button', { name: 'THERE' });
  await there.click();
  await expect.poll(() => picture.is('pages')).toBe(0);
  // Longer than any pause between two attempts to connect.
  await page.waitForTimeout(3500);
  expect(await picture.is('pages')).toBe(0);
  await there.click();
  await picture.moves();
  expect(await picture.is('pages')).toBe(1);
  expect(said).toEqual([]);
});

test('a page that nobody sees lets the card alone', async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(document, 'hidden', { get: () => 'unseen' in window });
  });
  await picture.open();
  await picture.moves();
  const lost = await picture.lost();
  await page.evaluate(() => Object.assign(window, { unseen: true }));
  // For a moment nothing changes.
  await page.waitForTimeout(5000);
  expect(await picture.is('pages')).toBe(1);
  await expect.poll(() => picture.is('pages'), { timeout: 15_000 }).toBe(0);
  await page.waitForTimeout(3500);
  expect(await picture.is('pages')).toBe(0);
  await page.evaluate(() => Reflect.deleteProperty(window, 'unseen'));
  await picture.moves();
  // What nobody was there for is not lost: that would be hundreds.
  expect(await picture.lost()).toBeLessThan(lost + 90);
  expect(said).toEqual([]);
});

test('the software decoder takes over when the hardware one fails', async ({ page }) => {
  // A browser that promises a hardware decoder, which then breaks at every picture.
  await page.addInitScript(() => {
    const Real = window.VideoDecoder;
    Object.assign(window, { broken: 0 });
    window.VideoDecoder = class extends Real {
      static async isConfigSupported(config: VideoDecoderConfig) {
        return { supported: true, config };
      }
      configure(config: VideoDecoderConfig) {
        if (config.hardwareAcceleration !== 'prefer-hardware') return super.configure(config);
        (window as unknown as { broken: number }).broken += 1;
        return super.configure({ codec: 'vp8' });
      }
    };
  });
  await picture.open();
  await expect(picture.told('Decoder')).toHaveText('Software');
  await picture.moves();
  expect(await page.evaluate(() => (window as unknown as { broken: number }).broken)).toBe(2);
  expect(said).toEqual([]);
});

for (const [when, wait] of [
  ['at the start', 0],
  ['after it has worked', 2000],
] as const) {
  test(`a browser with a hardware decoder alone gets its picture back, down ${when}`, async ({ page }) => {
    await page.addInitScript((wait) => {
      const Real = window.VideoDecoder;
      const from = performance.now() + wait;
      const isDown = () => performance.now() >= from && performance.now() < from + 1500;
      window.VideoDecoder = class extends Real {
        private works = false;
        private readonly tell: WebCodecsErrorCallback;
        constructor(init: VideoDecoderInit) {
          super(init);
          this.tell = init.error;
        }
        static async isConfigSupported(config: VideoDecoderConfig) {
          return { supported: config.hardwareAcceleration === 'prefer-hardware', config };
        }
        configure(config: VideoDecoderConfig) {
          this.works = config.hardwareAcceleration === 'prefer-hardware';
          super.configure({ ...config, hardwareAcceleration: 'no-preference' });
        }
        decode(chunk: EncodedVideoChunk) {
          if (this.works && !isDown()) return super.decode(chunk);
          this.close();
          queueMicrotask(() => this.tell(new DOMException('Decode error', 'EncodingError')));
        }
      };
    }, wait);
    await picture.open();
    if (wait) await picture.moves();
    // Until it was down.
    await page.waitForFunction((end) => performance.now() > end, wait + 1500);
    await picture.moves();
    await expect(picture.told('Decoder')).toHaveText('Hardware');
    expect(said).toEqual([]);
  });
}

test('a software decoder that works stays, though it fails now and then', async ({ page }) => {
  await page.addInitScript(() => {
    const Real = window.VideoDecoder;
    const seen = Object.assign(window, { hardware: 0, software: 0 });
    window.VideoDecoder = class extends Real {
      private isHardware = false;
      private pictures = 0;
      private readonly tell: WebCodecsErrorCallback;
      constructor(init: VideoDecoderInit) {
        super(init);
        this.tell = init.error;
      }
      static async isConfigSupported(config: VideoDecoderConfig) {
        return { supported: true, config };
      }
      configure(config: VideoDecoderConfig) {
        this.isHardware = config.hardwareAcceleration === 'prefer-hardware';
        seen[this.isHardware ? 'hardware' : 'software']++;
        super.configure({ ...config, hardwareAcceleration: 'no-preference' });
      }
      decode(chunk: EncodedVideoChunk) {
        // The third one stays.
        if (!this.isHardware && (++this.pictures < 130 || seen.software > 2)) return super.decode(chunk);
        this.close();
        queueMicrotask(() => this.tell(new DOMException('Decode error', 'EncodingError')));
      }
    };
  });
  await picture.open();
  const made = () =>
    page.evaluate(() => {
      const { hardware, software } = window as unknown as Record<string, number>;
      return { hardware, software };
    });
  await expect.poll(made, { timeout: 25_000 }).toEqual({ hardware: 2, software: 3 });
  await picture.moves();
  await expect(picture.told('Decoder')).toHaveText('Software');
  expect(await made()).toEqual({ hardware: 2, software: 3 });
  expect(said).toEqual([]);
});

test('a decoder that gives nothing back is replaced', async ({ page }) => {
  await page.addInitScript(() => {
    const Real = window.VideoDecoder;
    let decoders = 0;
    window.VideoDecoder = class extends Real {
      stuck = ++decoders === 1;
      decode(chunk: EncodedVideoChunk) {
        if (!this.stuck) super.decode(chunk);
      }
    };
  });
  await picture.open();
  await expect.poll(() => picture.lost()).toBeGreaterThan(8);
  await picture.moves();
  expect(said).toEqual([]);
});

for (const [what, start, each] of [
  ['starts slowly', 700, 0],
  ['is too slow', 300, 100],
] as const) {
  test(`a decoder that ${what} is kept`, async ({ page }) => {
    await page.addInitScript(
      ([start, each]) => {
        const Real = window.VideoDecoder;
        const count = Object.assign(window, { decoders: 0 });
        window.VideoDecoder = class extends Real {
          queue = new Promise<void>((ready) => setTimeout(ready, start));
          constructor(init: VideoDecoderInit) {
            super(init);
            count.decoders += 1;
          }
          decode(chunk: EncodedVideoChunk) {
            this.queue = this.queue.then(async () => {
              if (each) await new Promise((done) => setTimeout(done, each));
              if (this.state === 'configured') super.decode(chunk);
            });
          }
          flush() {
            return (this.queue = this.queue.then(() => super.flush()));
          }
        };
      },
      [start, each],
    );
    await picture.open();
    await picture.moves();
    // It goes on so, and does not fall behind more and more.
    await page.waitForTimeout(4000);
    await picture.moves();
    expect(parseFloat(await picture.told('Delay').innerText())).toBeLessThan(2000);
    const decoders = () => (window as unknown as { decoders: number }).decoders;
    expect(await page.evaluate(decoders)).toBe(1);
    expect(said).toEqual([]);
  });
}

test('a connection that is never answered is given up', async () => {
  await picture.is('mute');
  await picture.open();
  await expect(picture.told('Why')).toHaveText('Connecting');
  await picture.moves();
  // The browser's own lines about the connection that was given up, and about the question that
  // came after it: the address wants a WebSocket.
  expect(said).toEqual([
    expect.stringContaining('closed before the connection is established'),
    expect.stringContaining('400'),
  ]);
});

import { type Page, type WebSocketRoute, expect, test } from '@playwright/test';

type Player = {
  running: boolean;
  limited: boolean;
  played: number;
  store: number;
  ahead: number;
  since: number | null;
  level: number;
  error: string | null;
};

/** What the player says of itself (crates/wstack-listen/player.js). */
const player = (page: Page) =>
  page.evaluate(() => (window as unknown as { __listen: () => Player | null }).__listen());
const played = async (page: Page) => (await player(page))?.played ?? 0;

/** What really goes to the loudspeaker: listens at the end of the page's own player. */
const tap = (page: Page) =>
  page.addInitScript(() => {
    const connect = AudioNode.prototype.connect as (...to: unknown[]) => AudioNode;
    AudioNode.prototype.connect = function (this: AudioNode, ...to: unknown[]) {
      if (to[0] instanceof AudioDestinationNode) {
        const analyser = new AnalyserNode(this.context, { fftSize: 2048 });
        connect.call(this, analyser);
        Object.assign(window, { __out: analyser });
      }
      return connect.apply(this, to);
    } as typeof AudioNode.prototype.connect;
  });
const heard = (page: Page) =>
  page.evaluate(() => {
    const { __out: out } = window as unknown as { __out: AnalyserNode };
    const sound = new Float32Array(out.fftSize);
    out.getFloatTimeDomainData(sound);
    return sound.reduce((most, x) => Math.max(most, Math.abs(x)), 0);
  });

let said: string[];
test.beforeEach(({ page }) => {
  said = [];
  page.on('pageerror', (error) => said.push(String(error)));
  page.on('console', (message) => {
    if (['error', 'warning'].includes(message.type())) said.push(message.text());
  });
});
test.afterEach(() => expect(said).toEqual([]));

test('a tone is played, and the key ends it', async ({ page }) => {
  const limiters: string[] = [];
  page.on('response', (response) => {
    if (response.url().endsWith('/limiter.js')) limiters.push(new URL(response.url()).pathname);
  });
  await page.goto('/');
  const key = page.getByRole('button', { name: 'LISTEN' });
  const status = page.getByRole('status');
  await expect(status).toHaveText('Off');
  await key.click();
  await expect(status).toHaveText('Playing');
  await expect.poll(() => played(page)).toBeGreaterThan(100);
  expect(await player(page)).toMatchObject({ running: true, limited: true, error: null });
  // Half of the loudest is -6 dB.
  const level = (await player(page))?.level ?? 0;
  expect(level).toBeGreaterThan(-7);
  expect(level).toBeLessThan(-5);
  // An application shows how it goes.
  await expect(page.getByLabel('Stats')).toHaveText(/^[1-9]\d+ of [1-9]\d+ played, \d+ dropouts$/);
  expect((await player(page))!.ahead).toBeGreaterThan(0);
  expect((await player(page))!.since).toBeLessThan(1_000);
  // The file came with the part: this page does nothing for it.
  expect(limiters[0]).toMatch(/^\/snippets\/wstack-listen-[0-9a-f]+\/limiter\.js$/);
  await key.click();
  await expect(status).toHaveText('Off');
  expect(await player(page)).toBeNull();
});

test('the volume and the limiter are in the way of the sound', async ({ page }) => {
  await tap(page);
  await page.goto('/');
  await page.getByRole('button', { name: 'LISTEN' }).click();
  // Before that its end is not there yet.
  await expect(page.getByRole('status')).toHaveText('Playing');
  const volume = page.getByLabel('Volume');
  // As it comes: half of the loudest.
  await expect.poll(() => heard(page)).toBeCloseTo(0.5, 1);
  await volume.fill('0');
  await expect.poll(() => heard(page)).toBe(0);
  // 12 dB more would be twice the loudest there is.
  await volume.fill('1');
  await expect.poll(() => heard(page)).toBeCloseTo(10 ** (-1 / 20), 2);
});

test('a player that the browser stopped goes on after a touch', async ({ page }) => {
  await tap(page);
  // A browser that lets nothing sound before a finger was there.
  await page.addInitScript(() => {
    const resume = AudioContext.prototype.resume;
    let touched = false;
    addEventListener('pointerup', () => (touched = true), true);
    AudioContext.prototype.resume = function () {
      return touched ? resume.call(this) : Promise.reject(new Error('no finger'));
    };
    Object.assign(window, { __forget: () => (touched = false) });
  });
  await page.goto('/');
  const status = page.getByRole('status');
  await page.getByRole('button', { name: 'LISTEN' }).click();
  await expect(status).toHaveText('Playing');
  await page.evaluate(() => {
    const { __out: out } = window as unknown as { __out: AnalyserNode };
    (window as unknown as { __forget: () => void }).__forget();
    return (out.context as AudioContext).suspend();
  });
  await expect(status).toHaveText('Stopped');
  // It tries by itself, in vain.
  await page.waitForTimeout(1_500);
  await expect(status).toHaveText('Stopped');
  await page.mouse.click(5, 300);
  await expect(status).toHaveText('Playing');
});

test('a player that may sound again goes on without a touch', async ({ page }) => {
  await tap(page);
  await page.goto('/');
  const status = page.getByRole('status');
  await page.getByRole('button', { name: 'LISTEN' }).click();
  await expect(status).toHaveText('Playing');
  await page.evaluate(() => {
    const { __out: out } = window as unknown as { __out: AnalyserNode };
    return (out.context as AudioContext).suspend();
  });
  await expect(status).toHaveText('Playing');
  await expect.poll(async () => (await player(page))?.running).toBe(true);
});

test('a page without its limiter tells a fault', async ({ page }) => {
  // As when the application was updated under an open page.
  await page.addInitScript(() => {
    AudioWorklet.prototype.addModule = () => Promise.reject(new Error('it is gone'));
  });
  await page.goto('/');
  await page.getByRole('button', { name: 'LISTEN' }).click();
  await expect(page.getByRole('status')).toHaveText('Fault');
  expect(said).toHaveLength(1);
  expect(said[0]).toMatch(/^\[listen\] Error: it is gone/);
  said = [];
});

test('a browser that cannot play says which it is', async ({ page }) => {
  await page.addInitScript(() => Reflect.deleteProperty(window, 'AudioDecoder'));
  await page.goto('/');
  await page.getByRole('button', { name: 'LISTEN' }).click();
  await expect(page.getByRole('status')).toHaveText('TooOld');
  await page.addInitScript(() =>
    Object.defineProperty(window, 'isSecureContext', { value: false }),
  );
  await page.reload();
  await page.getByRole('button', { name: 'LISTEN' }).click();
  await expect(page.getByRole('status')).toHaveText('NotSecure');
});

/** A browser that promises Opus and then has none, but for what `reads` takes. */
const failing = (page: Page, reads: 'nothing' | 'with a head' | 'the first hundred') =>
  page.addInitScript((reads) => {
    const Real = window.AudioDecoder;
    const seen = Object.assign(window, { decoders: 0 });
    let packets = 0;
    window.AudioDecoder = class extends Real {
      private takes = false;
      private readonly tell: WebCodecsErrorCallback;
      constructor(init: AudioDecoderInit) {
        super(init);
        this.tell = init.error;
        seen.decoders++;
      }
      configure(config: AudioDecoderConfig) {
        this.takes = reads === 'with a head' && config.description !== undefined;
        super.configure(config);
      }
      decode(chunk: EncodedAudioChunk) {
        const isFirst = reads === 'the first hundred' && ++packets <= 100;
        if (this.takes || isFirst) return super.decode(chunk);
        this.close();
        this.tell(new DOMException('Decode error', 'EncodingError'));
      }
    };
  }, reads);
const decoders = (page: Page) =>
  page.evaluate(() => (window as unknown as { decoders: number }).decoders);

test('a browser that promises Opus and has none is given up', async ({ page }) => {
  await failing(page, 'nothing');
  await page.goto('/');
  const status = page.getByRole('status');
  await page.getByRole('button', { name: 'LISTEN' }).click();
  await expect(status).toHaveText('NotPlayable');
  const tried = await decoders(page);
  expect(tried).toBeLessThan(30);
  await page.waitForTimeout(500);
  expect(await decoders(page)).toBe(tried);
  expect(await player(page)).toBeNull();
  // Once, and not for each packet.
  expect(said).toEqual([expect.stringMatching(/^\[listen\] EncodingError: Decode error/)]);
  said = [];
});

test('a browser that wants to be told what Opus it is gets that', async ({ page }) => {
  await failing(page, 'with a head');
  await page.goto('/');
  await page.getByRole('button', { name: 'LISTEN' }).click();
  await expect(page.getByRole('status')).toHaveText('Playing');
  await expect.poll(() => played(page)).toBeGreaterThan(100);
  // The form that worked stays.
  expect(await decoders(page)).toBe(2);
  expect(said).toHaveLength(1);
  said = [];
});

test('a player that has played is not given up', async ({ page }) => {
  await failing(page, 'the first hundred');
  await page.goto('/');
  const status = page.getByRole('status');
  await page.getByRole('button', { name: 'LISTEN' }).click();
  await expect(status).toHaveText('Playing');
  await expect(status).toHaveText('Fault');
  await expect.poll(() => decoders(page)).toBeGreaterThan(60);
  await expect(status).toHaveText('Fault');
  expect(said).toHaveLength(1);
  said = [];
});

test('a connection that died without a word is made again', async ({ page }) => {
  let connections = 0;
  let deaf = false;
  await page.routeWebSocket('**/ws/listen', (socket) => {
    const mine = ++connections;
    const server = socket.connectToServer();
    server.onMessage((message) => {
      if (mine > 1 || !deaf) socket.send(message);
    });
  });
  await page.goto('/');
  const status = page.getByRole('status');
  await page.getByRole('button', { name: 'LISTEN' }).click();
  await expect(status).toHaveText('Playing');
  deaf = true;
  await expect(status).toHaveText('Lost');
  await expect(status).toHaveText('Playing');
  expect(connections).toBe(2);
});

test('a server that has no sound for a while keeps its connection', async ({ page }) => {
  let connections = 0;
  let quiet = false;
  await page.routeWebSocket('**/ws/listen', (socket) => {
    connections++;
    const server = socket.connectToServer();
    server.onMessage((message) => {
      if (typeof message === 'string' || !quiet) socket.send(message);
    });
  });
  await page.goto('/');
  const status = page.getByRole('status');
  await page.getByRole('button', { name: 'LISTEN' }).click();
  await expect(status).toHaveText('Playing');
  quiet = true;
  await page.waitForTimeout(5_000);
  await expect(status).toHaveText('Playing');
  quiet = false;
  const before = await played(page);
  await expect.poll(() => played(page)).toBeGreaterThan(before + 50);
  expect(connections).toBe(1);
});

test('it goes on by itself after a lost connection', async ({ page }) => {
  const connections: WebSocketRoute[] = [];
  await page.routeWebSocket('**/ws/listen', (socket) => {
    connections.push(socket);
    socket.connectToServer();
  });
  await page.goto('/');
  const status = page.getByRole('status');
  await page.getByRole('button', { name: 'LISTEN' }).click();
  await expect(status).toHaveText('Playing');
  await connections[0].close();
  await expect(status).toHaveText('Lost');
  await expect(status).toHaveText('Playing');
  expect(connections).toHaveLength(2);
  const before = await played(page);
  await expect.poll(() => played(page)).toBeGreaterThan(before + 50);
});

test('the reason that the server gives is told', async ({ page }) => {
  await page.routeWebSocket('**/ws/listen', (socket) => socket.send('it is off'));
  await page.goto('/');
  await page.getByRole('button', { name: 'LISTEN' }).click();
  await expect(page.getByRole('status')).toHaveText('Silent("it is off")');
});

test('however loud the page makes it, the limiter lets out no more than -1 dBFS', async ({ page }) => {
  await page.goto('/');
  await page.getByRole('button', { name: 'LISTEN' }).click();
  await expect(page.getByRole('status')).toHaveText('Playing');
  const file = await page.evaluate(
    () => performance.getEntriesByType('resource').find((r) => r.name.endsWith('/limiter.js'))!.name,
  );
  const [loud, soft] = await page.evaluate(async (file) => {
    const peak = async (amplitude: number) => {
      const context = new OfflineAudioContext(2, 48000, 48000);
      await context.audioWorklet.addModule(file);
      const tone = new OscillatorNode(context, { frequency: 1000 });
      const gain = new GainNode(context, { gain: amplitude });
      const limiter = new AudioWorkletNode(context, 'listen-limiter', { outputChannelCount: [2] });
      tone.connect(gain).connect(limiter).connect(context.destination);
      tone.start();
      const sound = (await context.startRendering()).getChannelData(1);
      return sound.reduce((most, x) => Math.max(most, Math.abs(x)), 0);
    };
    return [await peak(4), await peak(0.5)];
  }, file);
  expect(loud).toBeCloseTo(10 ** (-1 / 20), 3);
  expect(soft).toBeCloseTo(0.5, 2);
});

import { type Page, type WebSocketRoute, expect, test } from '@playwright/test';

type Player = {
  running: boolean;
  limited: boolean;
  played: number;
  store: number;
  level: number;
  error: string | null;
};

/** What the player says of itself (crates/wstack-listen/player.js). */
const player = (page: Page) =>
  page.evaluate(() => (window as unknown as { __listen: () => Player | null }).__listen());
const played = async (page: Page) => (await player(page))?.played ?? 0;

let said: string[];
test.beforeEach(({ page }) => {
  said = [];
  page.on('pageerror', (error) => said.push(String(error)));
  page.on('console', (message) => {
    if (['error', 'warning'].includes(message.type())) said.push(message.text());
  });
});
test.afterEach(() => expect(said).toEqual([]));

test('a tone is heard through the limiter, and the key ends it', async ({ page }) => {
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
  // The file came with the part: this page does nothing for it.
  expect(limiters[0]).toMatch(/^\/snippets\/wstack-listen-[0-9a-f]+\/limiter\.js$/);
  await key.click();
  await expect(status).toHaveText('Off');
  expect(await player(page)).toBeNull();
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

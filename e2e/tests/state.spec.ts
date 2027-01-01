// The page's end of the connection, with a server of each test's own, which it stops and starts.
import { type ChildProcess, spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { join } from 'node:path';
import { type Page, expect, test as base } from '@playwright/test';

const root = join(import.meta.dirname, '../..');
const program = join(process.env.CARGO_TARGET_DIR ?? join(root, 'target'), 'debug/serve-pages');

class Server {
  private process?: ChildProcess;
  constructor(readonly port: number) {}

  get address() {
    return `http://127.0.0.1:${this.port}`;
  }

  async start() {
    this.process = spawn(program, [String(this.port)], { stdio: 'inherit' });
    await expect.poll(() => this.light().catch(() => null)).not.toBeNull();
  }

  async stop() {
    const process = this.process;
    this.process = undefined;
    if (!process) return;
    const ended = new Promise((resolve) => process.once('exit', resolve));
    process.kill('SIGKILL');
    await ended;
  }

  /** Nothing is closed, and nothing is said: as when its machine or the network stands still. */
  hold = () => this.process!.kill('SIGSTOP');
  release = () => this.process!.kill('SIGCONT');

  async light(): Promise<{ percent: number; by: string | null }> {
    return (await fetch(`${this.address}/api/v1/state`)).json();
  }

  async set(percent: number) {
    const answer = await fetch(`${this.address}/api/v1/set`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'x-client': 'test' },
      body: JSON.stringify({ name: 'percent', args: { percent } }),
    });
    expect(answer.ok).toBe(true);
  }
}

const freePort = () =>
  new Promise<number>((resolve, reject) => {
    const asked = createServer().on('error', reject);
    asked.listen(0, '127.0.0.1', () => {
      const address = asked.address();
      asked.close(() => resolve(typeof address === 'object' && address ? address.port : 0));
    });
  });

const test = base.extend<{ server: Server; console: void }>({
  server: async ({}, use) => {
    const server = new Server(await freePort());
    await server.start();
    await use(server);
    await server.stop();
  },
  console: [
    async ({ page }, use) => {
      const said: string[] = [];
      page.on('pageerror', (error) => said.push(String(error)));
      page.on('console', (message) => {
        if (['error', 'warning'].includes(message.type())) said.push(message.text());
      });
      await use();
      // The browser itself writes that a server is not there, and every answer that is a refusal.
      const itself = /^(Failed to load resource|WebSocket connection to)/;
      expect(said.filter((line) => !itself.test(line))).toEqual([]);
    },
    { auto: true },
  ],
});

const told = (page: Page, name: string) => page.getByLabel(name, { exact: true });
const press = (page: Page, name: string) => page.getByRole('button', { name, exact: true }).click();
const open = async (page: Page, server: Server) => {
  await page.goto(`${server.address}/state/`);
  await expect(told(page, 'Percent')).toHaveText('50');
  await expect(told(page, 'Away')).toHaveText('false');
};

test('the state comes, a command is done, and what others do is seen', async ({ page, server }) => {
  await open(page, server);
  await expect(told(page, 'Place')).toHaveText('hall');
  await expect(told(page, 'Version')).toHaveText(/^\d+\.\d+\.\d+$/);
  await press(page, '40 %');
  await expect(told(page, 'Answer')).toHaveText('done at 2');
  await expect(told(page, 'Percent')).toHaveText('40');
  // The owner of the state heard the name of the page.
  await expect(told(page, 'By')).toHaveText(/^page \d/);
  await expect(page.getByRole('status')).toBeEmpty();
  await server.set(70);
  await expect(told(page, 'Percent')).toHaveText('70');
  await expect(told(page, 'By')).toHaveText('test');
  // Both are of the same computer, and the server's clock says whole seconds.
  expect(Math.abs(Number(await told(page, 'Ahead').innerText()))).toBeLessThan(1500);
});

test('a refusal and a warning are told in the words of the application, for a while', async ({ page, server }) => {
  await open(page, server);
  const status = page.getByRole('status');
  await press(page, '101 %');
  await expect(status).toHaveText('It would be too hot');
  await expect(told(page, 'Answer')).toHaveText('Hot');
  await expect(told(page, 'Percent')).toHaveText('50');
  // A new notice has its whole time.
  await page.waitForTimeout(4000);
  await press(page, '0 %');
  await expect(status).toHaveText('It is dark now');
  await expect(told(page, 'Answer')).toHaveText('done at 2');
  await page.waitForTimeout(3000);
  await expect(status).toHaveText('It is dark now');
  await expect(status).toBeEmpty();
});

test('what is not in the state goes over HTTP', async ({ page, server }) => {
  await open(page, server);
  await press(page, 'GET');
  await expect(told(page, 'Answer')).toHaveText('50 %');
  await press(page, 'PUT');
  await expect(page.getByRole('status')).toHaveText('It would be too hot');
});

test('the server goes and comes, and the page with it', async ({ page, server }) => {
  await open(page, server);
  await server.stop();
  await expect(told(page, 'Away')).toHaveText('true');
  await press(page, '40 %');
  await expect(told(page, 'Answer')).toHaveText('Unavailable');
  await expect(page.getByRole('status')).toHaveText('The lamp does not answer');
  // What was there last stays to be seen.
  await expect(told(page, 'Percent')).toHaveText('50');
  await expect(told(page, 'Off')).toHaveText('false');
  // Long enough that it has tried in vain.
  await page.waitForTimeout(2000);
  await server.start();
  await server.set(60);
  await expect(told(page, 'Away')).toHaveText('false');
  await expect(told(page, 'Percent')).toHaveText('60');
  // Nothing is done later that was pressed meanwhile.
  await page.waitForTimeout(1000);
  expect(await server.light()).toMatchObject({ percent: 60, by: 'test' });
});

test('what is pressed while the network stands still is told once and not done later', async ({ page, server }) => {
  await open(page, server);
  server.hold();
  await press(page, '40 %');
  await expect(told(page, 'Answer')).toHaveText('…');
  await expect(told(page, 'Away')).toHaveText('true');
  await expect(told(page, 'Answer')).toHaveText('Unavailable');
  await expect(page.getByRole('status')).toHaveText('The lamp does not answer');
  // The server gives a connection up after three seconds too.
  await page.waitForTimeout(1500);
  server.release();
  await expect(told(page, 'Away')).toHaveText('false');
  await expect(page.getByRole('status')).toBeEmpty();
  await expect(told(page, 'Percent')).toHaveText('50');
  expect((await server.light()).percent).toBe(50);
});

test('a page that slept shows no old state as a true one', async ({ page, server }) => {
  await open(page, server);
  const away = await page.evaluate(async () => {
    const now = Date.now;
    Date.now = () => now() + 60_000;
    document.dispatchEvent(new Event('visibilitychange'));
    await new Promise((resolve) => setTimeout(resolve, 0));
    return document.querySelector('[aria-label=Away]')?.textContent;
  });
  expect(away).toBe('true');
  await expect(told(page, 'Away')).toHaveText('false');
  // The page's clock is a minute ahead of the server's now.
  await expect.poll(async () => Number(await told(page, 'Ahead').innerText())).toBeGreaterThan(58_000);
});

test('after a change that was lost the whole state comes again', async ({ page, server }) => {
  let isLost = false;
  await page.routeWebSocket(/\/api\/v1\/ws$/, (socket) => {
    socket.connectToServer().onMessage((message) => {
      if (!isLost && message.toString().includes('"type":"change"')) isLost = true;
      else socket.send(message);
    });
  });
  await open(page, server);
  await server.set(10);
  await expect.poll(() => isLost).toBe(true);
  await expect(told(page, 'Percent')).toHaveText('50');
  await server.set(20);
  await expect(told(page, 'Percent')).toHaveText('20');
});

test('an application that is switched off is said to be, and asked less often', async ({ page, server }) => {
  let isOff = true;
  let tries = 0;
  await page.route('**/api/status', (route) =>
    route.fulfill({ json: { version: '0.0.0', state: isOff ? 'off' : 'on', box: 'hall' } }),
  );
  // The page has loaded itself anew for this version already.
  await page.addInitScript(() => sessionStorage.setItem('lamp-version', '0.0.0'));
  await page.routeWebSocket(/\/api\/v1\/ws$/, (socket) => {
    tries += 1;
    if (isOff) void socket.close();
    else socket.connectToServer();
  });
  await page.goto(`${server.address}/state/`);
  await expect(told(page, 'Off')).toHaveText('true');
  await expect(told(page, 'Place')).toHaveText('hall');
  tries = 0;
  await page.waitForTimeout(3000);
  expect(tries).toBeLessThanOrEqual(2);
  isOff = false;
  await expect(told(page, 'Percent')).toHaveText('50');
  await expect(told(page, 'Off')).toHaveText('false');
});

test('a connection that never opens is given up', async ({ page, server }) => {
  let tries = 0;
  await page.routeWebSocket(/\/api\/v1\/ws$/, async (socket) => {
    tries += 1;
    if (tries === 1) await new Promise(() => {});
    socket.connectToServer();
  });
  await page.goto(`${server.address}/state/`);
  // Longer than a browser holds a new one back, which is up to five seconds.
  await expect(told(page, 'Percent')).toHaveText('50', { timeout: 20_000 });
  expect(tries).toBe(2);
});

test('a connection that the browser holds back is waited for', async ({ page, server }) => {
  let tries = 0;
  await page.routeWebSocket(/\/api\/v1\/ws$/, async (socket) => {
    tries += 1;
    await new Promise((resolve) => setTimeout(resolve, 5000));
    socket.connectToServer();
  });
  await page.goto(`${server.address}/state/`);
  // Meanwhile the page says how it stands, and has looked at what the server says of itself.
  await expect(told(page, 'Away')).toHaveText('true');
  await expect(told(page, 'Place')).toHaveText('hall');
  await expect(told(page, 'Percent')).toBeEmpty();
  await expect(told(page, 'Percent')).toHaveText('50');
  await expect(told(page, 'Away')).toHaveText('false');
  expect(tries).toBe(1);
});

test('a look at the server that hangs does not take back what a later one said', async ({ page, server }) => {
  let looks = 0;
  let ended = 0;
  page.on('requestfailed', (request) => (ended += Number(request.url().endsWith('/api/status'))));
  await page.route('**/api/status', async (route) => {
    looks += 1;
    // The first is never answered.
    if (looks > 1) await route.fulfill({ json: { version: '0.0.0', state: 'off' } });
  });
  // The page has loaded itself anew for this version already.
  await page.addInitScript(() => sessionStorage.setItem('lamp-version', '0.0.0'));
  let tries = 0;
  await page.routeWebSocket(/\/api\/v1\/ws$/, async (socket) => {
    tries += 1;
    // The first ends when the page has looked already, and the second never opens.
    if (tries > 1) await new Promise(() => {});
    await new Promise((resolve) => setTimeout(resolve, 3500));
    setTimeout(() => void socket.close(), 50);
  });
  await page.goto(`${server.address}/state/`);
  await expect(told(page, 'Off')).toHaveText('true');
  expect(looks).toBe(2);
  // Nor does it stay open: a browser has only a few at once for each server.
  expect(ended).toBe(1);
  // Until the first look would have been given up.
  const end = Date.now() + 3500;
  while (Date.now() < end) {
    await expect(told(page, 'Off')).toHaveText('true', { timeout: 1 });
    await page.waitForTimeout(100);
  }
});

test('what is pressed before the first state has come is not done later', async ({ page, server }) => {
  let connect = () => {};
  await page.routeWebSocket(/\/api\/v1\/ws$/, async (socket) => {
    await new Promise<void>((resolve) => (connect = resolve));
    socket.connectToServer();
  });
  await page.goto(`${server.address}/state/`);
  await press(page, '40 %');
  await expect(told(page, 'Answer')).toHaveText('Unavailable');
  connect();
  await expect(told(page, 'Percent')).toHaveText('50');
  await page.waitForTimeout(500);
  expect((await server.light()).percent).toBe(50);
});

/** Presses it, and then nothing runs for longer than the page waits for a word. */
const pressAndStandStill = (page: Page, name: string) =>
  page.evaluate(async (name) => {
    const answer = document.querySelector('[aria-label=Answer]')!;
    const percent = document.querySelector('[aria-label=Percent]')!;
    // What the state was when the answer came.
    const seen = new Promise<string>((resolve) => {
      new MutationObserver(() => {
        if (answer.textContent !== '…') resolve(percent.textContent!);
      }).observe(answer, { childList: true, characterData: true, subtree: true });
    });
    [...document.querySelectorAll('button')].find((it) => it.textContent === name)!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    const end = performance.now() + 4000;
    while (performance.now() < end);
    return seen;
  }, name);

test('an answer that came while the page stood still is heard, and has its state', async ({ page, server }) => {
  await open(page, server);
  expect(await pressAndStandStill(page, '40 %')).toBe('40');
  await expect(told(page, 'Answer')).toHaveText('done at 2');
  await expect(page.getByRole('status')).toBeEmpty();
  await expect(told(page, 'Away')).toHaveText('false');
});

test('a refusal that came while the page stood still is heard', async ({ page, server }) => {
  await open(page, server);
  // It changes nothing, so it is the first that comes.
  await pressAndStandStill(page, '101 %');
  await expect(told(page, 'Answer')).toHaveText('Hot');
  await expect(page.getByRole('status')).toHaveText('It would be too hot');
  await expect(told(page, 'Away')).toHaveText('false');
});

test('a page of an older version loads itself anew, and only once', async ({ page, server }) => {
  let loads = 0;
  page.on('load', () => loads++);
  await open(page, server);
  expect(loads).toBe(1);
  await page.route('**/api/status', async (route) => {
    // Only while the server is there: otherwise the page would load itself from nowhere.
    const isThere = await server.light().catch(() => null);
    await (isThere ? route.fulfill({ json: { version: '99.0.0' } }) : route.abort());
  });
  await server.stop();
  await server.start();
  await expect.poll(() => loads).toBe(2);
  await expect(told(page, 'Version')).toHaveText('99.0.0');
  await page.waitForTimeout(1500);
  expect(loads).toBe(2);
});

test('a page follows a door that is not at the root, and comes back to it', async ({ page, server }) => {
  const second = `${server.address}/state/show/two/`;
  let loads = 0;
  page.on('load', () => loads++);
  await page.goto(second);
  await expect(told(page, 'Percent')).toHaveText('20');
  await expect(told(page, 'Away')).toHaveText('false');
  await expect(told(page, 'Place')).toHaveText('two');
  await press(page, '40 %');
  await expect(told(page, 'Percent')).toHaveText('40');
  // The lamp at the root is another one.
  expect(await server.light()).toMatchObject({ percent: 50, by: null });
  await server.set(70);
  await page.waitForTimeout(500);
  await expect(told(page, 'Percent')).toHaveText('40');
  // Another version is there.
  expect(loads).toBe(1);
  await page.route('**/show/two/api/status', async (route) => {
    const isThere = await server.light().catch(() => null);
    await (isThere ? route.fulfill({ json: { version: '99.0.0' } }) : route.abort());
  });
  await server.stop();
  await server.start();
  await expect.poll(() => loads).toBe(2);
  expect(page.url()).toBe(second);
  await expect(told(page, 'Version')).toHaveText('99.0.0');
  await expect(told(page, 'Percent')).toHaveText('20');
  await page.waitForTimeout(1500);
  expect(loads).toBe(2);
});

test('what is tried on the reading page of a second door is done by that door', async ({ page, server }) => {
  const asked: string[] = [];
  page.on('request', (request) => asked.push(new URL(request.url()).pathname));
  await page.goto(`${server.address}/show/two/api/v1/docs`);
  await expect(page.getByText(`${server.address}/show/two`, { exact: true })).toBeVisible();
  await page.getByRole('button', { name: /Test Request.*\/set/ }).first().click();
  await page.getByRole('button', { name: /^Send/ }).first().click();
  await expect.poll(() => asked).toContain('/show/two/api/v1/set');
  expect(asked).toContain('/show/two/api/v1/openapi.json');
  expect(asked.filter((path) => path.startsWith('/api/'))).toEqual([]);
});

test('who has to sign in again gets the page for it', async ({ page, server }) => {
  await open(page, server);
  let isSignedIn = false;
  let loads = 0;
  page.on('load', () => loads++);
  await page.route('**/*', (route) => {
    // The page itself is where the person signs in.
    if (route.request().resourceType() === 'document') isSignedIn = true;
    if (isSignedIn) return route.continue();
    return route.continue({ url: `${server.address}/elsewhere` });
  });
  await press(page, 'GET');
  await expect.poll(() => loads).toBe(1);
  await expect(told(page, 'Percent')).toHaveText('50');
});

test('a sign-in that runs out again loads the page again', async ({ page, server }) => {
  await open(page, server);
  let loads = 0;
  let isSignedIn = false;
  page.on('load', () => loads++);
  await page.route('**/api/v1/state', (route) =>
    isSignedIn
      ? route.continue()
      : route.continue({ url: `${server.address}/elsewhere` }),
  );
  await press(page, 'GET');
  await expect.poll(() => loads).toBe(1);
  // Nobody asks for it again until the next time.
  await expect(told(page, 'Percent')).toHaveText('50');
  await page.evaluate(() => {
    const now = Date.now;
    Date.now = () => now() + 61_000;
  });
  await press(page, 'GET');
  await expect.poll(() => loads).toBe(2);
  isSignedIn = true;
  await press(page, 'GET');
  await expect(told(page, 'Answer')).toHaveText('50 %');
});

test('a sign-in that does not help loads the page once for each address, and no more', async ({ page, server }) => {
  await open(page, server);
  let loads = 0;
  page.on('load', () => loads++);
  // Somebody on the way lets the page through, and nothing of what it asks for.
  await page.route('**/api/**', (route) =>
    route.continue({ url: `${server.address}/elsewhere` }),
  );
  await page.routeWebSocket(/\/api\/v1\/ws$/, (socket) => void socket.close());
  let looks = 0;
  page.on('request', (request) => (looks += Number(request.url().endsWith('/api/status'))));
  await press(page, 'GET');
  // The second is for the status, at which the page looks when it does not get a connection.
  await expect.poll(() => loads).toBe(2);
  await expect.poll(() => looks, { timeout: 20_000 }).toBeGreaterThanOrEqual(3);
  await page.waitForTimeout(500);
  expect(loads).toBe(2);
});

test('one address behind a sign-in loads the page only once, though others answer', async ({ page, server }) => {
  await open(page, server);
  let loads = 0;
  page.on('load', () => loads++);
  await page.route('**/api/v1/state', (route) =>
    route.continue({ url: `${server.address}/elsewhere` }),
  );
  await press(page, 'GET');
  await expect.poll(() => loads).toBe(1);
  await expect(told(page, 'Version')).not.toBeEmpty();
  await press(page, 'GET');
  await expect(told(page, 'Answer')).toHaveText('nothing');
  await page.waitForTimeout(500);
  expect(loads).toBe(1);
});

test('asking again and again never loads the page, and says that one has to sign in', async ({ page, server }) => {
  await open(page, server);
  let loads = 0;
  page.on('load', () => loads++);
  await press(page, 'ASK');
  await expect(told(page, 'Answer')).toHaveText('50 %');
  const light = await server.light();
  let answer: 'elsewhere' | 401 | 500 | 'nothing' | 'refused' = 'elsewhere';
  await page.route('**/api/v1/state', (route) => {
    if (answer === 'elsewhere') return route.continue({ url: `${server.address}/elsewhere` });
    if (answer === 'refused') return route.fulfill({ status: 401, json: light });
    return answer === 'nothing' ? route.abort() : route.fulfill({ status: answer, body: 'no' });
  });
  await press(page, 'ASK');
  await expect(told(page, 'Answer')).toHaveText('SignedOut');
  answer = 500;
  await press(page, 'ASK');
  await expect(told(page, 'Answer')).toHaveText('Nothing');
  answer = 401;
  await press(page, 'ASK');
  await expect(told(page, 'Answer')).toHaveText('SignedOut');
  // Whatever is in it, also something that can be read.
  answer = 'refused';
  await press(page, 'ASK');
  await expect(told(page, 'Answer')).toHaveText('SignedOut');
  answer = 'nothing';
  await press(page, 'ASK');
  await expect(told(page, 'Answer')).toHaveText('Nothing');
  // A refusal of one address is no reason to take the page from somebody.
  answer = 401;
  await press(page, 'GET');
  await expect(told(page, 'Answer')).toHaveText('nothing');
  await page.waitForTimeout(500);
  expect(loads).toBe(0);
  // The same address does load it when somebody asks in the other way.
  answer = 'elsewhere';
  await press(page, 'GET');
  await expect.poll(() => loads).toBe(1);
});

import { type Server, createServer, request } from 'node:http';
import type { AddressInfo } from 'node:net';
import { type Page, expect, test } from '@playwright/test';

let said: string[];
test.beforeEach(async ({ page }, info) => {
  said = [];
  page.on('pageerror', (error) => said.push(String(error)));
  page.on('console', (message) => {
    if (['error', 'warning'].includes(message.type())) said.push(message.text());
  });
  // Mistakes count for an address, and each test is somebody else.
  const home = info.testId.slice(-4);
  await page.setExtraHTTPHeaders({ 'cf-connecting-ip': `2001:db8:${info.repeatEachIndex}:${home}::1` });
});
// A browser writes down every answer that is a refusal; nothing else may be there.
test.afterEach(() => expect(said.filter((line) => !/status of (401|404|409|429)/.test(line))).toEqual([]));

const inside = (page: Page) => page.getByLabel('In', { exact: true });
const key = (page: Page, name: string) => page.getByRole('button', { name, exact: true });
const press = async (page: Page, pin: string) => {
  for (const digit of pin) await key(page, digit).click();
};
const typed = (page: Page, digits: number) => expect(page.getByRole('img', { name: `${digits} typed` })).toBeVisible();
/** The page of a name whose PIN has four digits. */
const open = (page: Page, who: string) => page.goto(`/login/?who=${who}&digits=4`);

test('who knows the PIN is in with its last digit, also after a reload, until they leave', async ({ page, context }) => {
  await open(page, 'anna');
  await expect(page.getByRole('heading')).toHaveText('Example');
  await expect(page.getByText('PIN of anna')).toBeVisible();
  await expect(page.getByText(/^v\d+\.\d+\.\d+$/)).toBeVisible();
  await expect(key(page, 'ENTER')).toHaveCount(0);
  await press(page, '1234');
  await expect(inside(page)).toHaveText('anna');
  await page.reload();
  await expect(inside(page)).toHaveText('anna');
  // No program of the page can take the login away.
  expect(await page.evaluate(() => document.cookie)).toBe('');
  const [cookie] = await context.cookies();
  expect(cookie).toMatchObject({ name: 'pages', httpOnly: true, sameSite: 'Strict' });
  await page.getByRole('button', { name: 'LEAVE' }).click();
  await typed(page, 0);
  // Whoever kept a copy of the cookie is not in either.
  await context.addCookies([cookie]);
  await page.reload();
  await typed(page, 0);
});

test('the PIN of the engineer opens the page of a person', async ({ page }) => {
  await open(page, 'anna');
  await press(page, '9876');
  await expect(inside(page)).toHaveText('engineer');
});

test('digits are taken away by a finger', async ({ page }) => {
  await open(page, 'anna');
  await press(page, '129');
  await typed(page, 3);
  await key(page, 'Back').click();
  await typed(page, 2);
  await key(page, 'Clear').click();
  await typed(page, 0);
  await press(page, '1234');
  await expect(inside(page)).toHaveText('anna');
});

test('a keyboard does the same at once, also after a wrong PIN', async ({ page }) => {
  await open(page, 'anna');
  await typed(page, 0);
  await page.keyboard.type('99');
  await page.keyboard.press('Escape');
  await page.keyboard.type('129');
  await page.keyboard.press('Backspace');
  await typed(page, 2);
  // Ctrl+3 is the browser's.
  await page.keyboard.press('Control+3');
  await typed(page, 2);
  // The key that has the focus rests while the PIN is tried, and loses it.
  await key(page, '3').focus();
  await page.keyboard.type('00');
  await expect(page.getByRole('status')).toHaveText('That is not the PIN.');
  await expect(key(page, '1')).toBeEnabled();
  await page.keyboard.type('1');
  await expect(page.getByRole('status')).toBeEmpty();
  await page.keyboard.type('234');
  await expect(inside(page)).toHaveText('anna');
});

test('a PIN of any length has a key ENTER', async ({ page }) => {
  await page.goto('/login/?who=anna');
  await press(page, '12345');
  await typed(page, 5);
  await key(page, 'ENTER').click();
  await expect(page.getByRole('status')).toHaveText('That is not the PIN.');
  await expect(key(page, '1')).toBeEnabled();
  // ENTER of the keyboard after a click of the mouse does not press the clicked key again.
  await press(page, '1234');
  await page.keyboard.press('Enter');
  await expect(inside(page)).toHaveText('anna');
});

test('ENTER on a key that has the focus presses that key', async ({ page }) => {
  await page.goto('/login/?who=anna');
  await key(page, '7').focus();
  await page.keyboard.press('Enter');
  await typed(page, 1);
  await expect(page.getByRole('status')).toBeEmpty();
});

for (const [who, words] of [
  ['eve', 'Nobody has this name.'],
  ['ben', 'No PIN was set yet.'],
]) {
  test(`${who} is told: ${words}`, async ({ page }) => {
    await open(page, who);
    await press(page, '1234');
    await expect(page.getByRole('status')).toHaveText(words);
    await typed(page, 0);
  });
}

test('guessing is followed by a wait, and then the PIN counts again', async ({ page }) => {
  await open(page, 'anna');
  const status = page.getByRole('status');
  // Each wait is longer than the one before, so soon one is longer than it takes to type.
  await expect(async () => {
    await expect(key(page, '0')).toBeEnabled();
    await page.keyboard.type('0000');
    await expect(status).toHaveText('Too many tries.', { timeout: 500 });
  }).toPass({ intervals: [0] });
  await expect(key(page, '1')).toBeEnabled({ timeout: 20_000 });
  await page.keyboard.type('1234');
  await expect(inside(page)).toHaveText('anna');
});

test('the seconds are counted down, and the keys rest until then', async ({ page }) => {
  await open(page, 'anna');
  await page.route('**/api/login', (route) => route.fulfill({ status: 429, headers: { 'retry-after': '4' } }));
  await press(page, '1234');
  const timer = page.getByRole('timer');
  await expect(page.getByRole('status')).toHaveText('Too many tries.');
  for (const left of ['3', '2', '1']) await expect(timer).toHaveText(`Wait ${left} s.`);
  await expect(key(page, '1')).toBeDisabled();
  await page.keyboard.press('1');
  await typed(page, 0);
  await expect(key(page, '1')).toBeEnabled();
  await expect(timer).toBeEmpty();
  await expect(page.getByRole('status')).toBeEmpty();
});

test('a server that is gone is told', async ({ page }) => {
  await open(page, 'anna');
  await page.route('**/api/login', (route) => route.abort());
  await press(page, '1234');
  await expect(page.getByRole('status')).toHaveText('The server does not answer.');
  expect(said).toHaveLength(1);
  said = [];
});

test('a login that hangs ends after a while, and the keys are there again', async ({ page }) => {
  await open(page, 'anna');
  await page.route('**/api/login', () => {});
  await press(page, '1234');
  await expect(key(page, '1')).toBeDisabled();
  await expect(page.getByRole('status')).toHaveText('The server does not answer.', { timeout: 14_000 });
  await page.unroute('**/api/login');
  await press(page, '1234');
  await expect(inside(page)).toHaveText('anna');
});

test('a question that hangs does not keep the next one back', async ({ page, baseURL }) => {
  let asked = 0;
  // The connection of the first one died without a word.
  const between: Server = createServer((from, to) => {
    if (from.url === '/api/session' && ++asked === 1) return;
    const { method, headers } = from;
    const on = request(new URL(from.url!, baseURL), { method, headers }, (answer) => {
      to.writeHead(answer.statusCode!, answer.headers);
      answer.pipe(to);
    });
    from.pipe(on);
  });
  await new Promise<void>((listens) => between.listen(0, '127.0.0.1', listens));
  try {
    await page.goto(`http://127.0.0.1:${(between.address() as AddressInfo).port}/login/?who=anna&digits=4`);
    await expect(key(page, '1')).toBeVisible({ timeout: 8000 });
    expect(asked).toBe(2);
  } finally {
    between.closeAllConnections();
    between.close();
  }
});

test('an application finds the keys by an attribute of its own', async ({ page }) => {
  await open(page, 'anna');
  await page.locator('[data-control="pin digit"]').nth(6).click();
  await typed(page, 1);
  await page.locator('[data-control="pin Back"]').click();
  await typed(page, 0);
  await expect(page.locator('[data-control]')).toHaveCount(12);
  await page.goto('/login/?who=anna');
  await expect(key(page, 'ENTER')).toBeVisible();
  await expect(page.locator('[data-control]')).toHaveCount(0);
});

const looks = (page: Page) => page.evaluate(() => {
  const { fontFamily, backgroundColor, color } = getComputedStyle(document.body);
  return { fontFamily, backgroundColor, color, fonts: document.fonts.size };
});

test('an application with a look of its own has ours only while somebody logs in', async ({ page }) => {
  await page.goto('/login/?who=anna&digits=4&own');
  await expect(key(page, '1')).toHaveCSS('background-color', 'rgb(30, 30, 43)');
  const ours = await looks(page);
  expect(ours.fontFamily).toContain('Inter');
  await press(page, '1234');
  await expect(inside(page)).toHaveText('anna');
  const own = await looks(page);
  expect(own).toEqual({ fontFamily: expect.not.stringContaining('Inter'), backgroundColor: 'rgba(0, 0, 0, 0)', color: 'rgb(0, 0, 0)', fonts: 0 });
  await page.getByRole('button', { name: 'LEAVE' }).click();
  await typed(page, 0);
  expect(await looks(page)).toEqual(ours);
});

test('who has our look for good keeps it after the login', async ({ page }) => {
  await open(page, 'anna');
  await typed(page, 0);
  const ours = await looks(page);
  await press(page, '1234');
  await expect(inside(page)).toHaveText('anna');
  expect(await looks(page)).toEqual(ours);
});

for (const [safari, layers] of [
  ['before 16.4', true],
  ['before 15.4', false],
] as const) test(`Safari ${safari}, which makes no style sheets, has the same look`, async ({ page }) => {
  await open(page, 'anna');
  await typed(page, 0);
  const all = () =>
    page.evaluate(() =>
      [...document.querySelectorAll('html, body, body *')].map((one) => {
        const style = getComputedStyle(one);
        return [...style].map((name) => `${name}: ${style.getPropertyValue(name)}`).join('; ');
      }),
    );
  const ours = await all();
  // The policy that our applications have. Without 'unsafe-inline' for styles there is no second way.
  await page.route('**/login/?*', async (route) => {
    const response = await route.fetch();
    const policy = `${response.headers()['content-security-policy']}; style-src 'self' 'unsafe-inline'`;
    await route.fulfill({ response, headers: { ...response.headers(), 'content-security-policy': policy } });
  });
  await page.addInitScript((layers) => {
    class CSSStyleSheet {
      constructor() {
        throw new TypeError('Illegal constructor');
      }
    }
    Object.assign(window, { CSSStyleSheet });
    if (!layers) delete (window as { CSSLayerBlockRule?: unknown }).CSSLayerBlockRule;
    delete (Document.prototype as Partial<Document>).adoptedStyleSheets;
    // The page's own rules, which ours give way to.
    addEventListener('DOMContentLoaded', () => document.head.insertAdjacentHTML('beforeend', `<style>${layers ? '@layer ws, app; @layer app { body { margin: 7px } }' : 'body { margin: 7px }'}</style>`));
  }, layers);
  await page.goto('/login/?who=anna&digits=4&own');
  await typed(page, 0);
  await expect(page.locator('body')).toHaveCSS('margin', '7px');
  await page.addStyleTag({ content: 'body { margin: 0 }' });
  expect(await all()).toEqual(ours);
  await press(page, '1234');
  await expect(inside(page)).toHaveText('anna');
  expect((await looks(page)).fontFamily).not.toContain('Inter');
});

for (const [name, width, height] of [
  ['a PC', 1280, 720],
  ['a tablet', 768, 1024],
  ['a small phone', 320, 568],
  ['a phone on its side', 667, 375],
] as const) {
  test(`all of it is seen and big enough for a finger on ${name}`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await page.goto('/login/?who=anna');
    const keys = page.getByRole('group', { name: 'Keypad' }).getByRole('button');
    await expect(keys).toHaveCount(13);
    for (const one of [...(await keys.all()), page.getByRole('heading'), page.getByText(/^v\d/)]) {
      await expect(one).toBeInViewport({ ratio: 1 });
    }
    for (const one of await keys.all()) {
      const box = await one.boundingBox();
      expect(Math.min(box!.width, box!.height)).toBeGreaterThanOrEqual(44);
    }
  });
}

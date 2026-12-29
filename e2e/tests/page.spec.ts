// How a page that Trunk built comes from its server (crates/wstack-page).
import { type Page, expect, test } from '@playwright/test';

const listen = (page: Page) => {
  const said: string[] = [];
  page.on('pageerror', (error) => said.push(String(error)));
  page.on('console', (message) => {
    if (['error', 'warning'].includes(message.type())) said.push(message.text());
  });
  return said;
};
const loading = (page: Page) => page.getByText('Loading…');
const failed = (page: Page) => page.getByText('The page did not load.');
const key = (page: Page) => page.getByRole('button', { name: 'LISTEN' });

test('the program comes, and what stood there before it goes', async ({ page }) => {
  const said = listen(page);
  let program = () => {};
  await page.route('**/*.wasm', async (route) => {
    await new Promise<void>((resolve) => (program = resolve));
    await route.continue();
  });
  await page.goto('/', { waitUntil: 'commit' });
  await expect(loading(page)).toBeVisible();
  await expect(failed(page)).toBeHidden();
  program();
  await expect(key(page)).toBeVisible();
  await expect(loading(page)).toHaveCount(0);
  await expect(failed(page)).toHaveCount(0);
  // Longer than a browser waits before it says that something was loaded for nothing.
  await page.waitForTimeout(4000);
  expect(said).toEqual([]);
});

for (const [what, files] of [
  ['the program', '**/*.wasm'],
  ['its frame', '**/listen-page-*.js'],
  ['the loader', '**/wstack-load.js'],
] as const) {
  test(`without ${what} the page says so, and can be tried again`, async ({ page }) => {
    const said = listen(page);
    await page.route(files, (route) => route.fulfill({ status: 404 }));
    await page.goto('/');
    await expect(failed(page)).toBeVisible();
    await expect(loading(page)).toBeHidden();
    expect(said.length).toBeGreaterThan(0);
    await page.unroute(files);
    await page.getByRole('button', { name: 'Try again' }).click();
    await expect(key(page)).toBeVisible();
    await expect(failed(page)).toHaveCount(0);
  });
}

test('a program that comes and cannot start is told too', async ({ page }) => {
  const said = listen(page);
  await page.addInitScript(() => {
    WebAssembly.instantiate = () => Promise.reject(new RangeError('Out of memory'));
  });
  await page.goto('/');
  await expect(failed(page)).toBeVisible();
  await expect(loading(page)).toBeHidden();
  expect(said).toEqual([expect.stringContaining('Out of memory')]);
});

test('a browser without compiling on the way loads it too', async ({ page }) => {
  const said = listen(page);
  await page.addInitScript(() => Reflect.deleteProperty(WebAssembly, 'compileStreaming'));
  await page.goto('/');
  await expect(key(page)).toBeVisible();
  expect(said).toEqual([]);
});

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
  await page.goto('/login/');
  await expect(inside(page)).toHaveText('nobody');
});
// A browser writes down every answer that is a refusal; nothing else may be there.
test.afterEach(() => expect(said.filter((line) => !/status of (401|404|409|429)/.test(line))).toEqual([]));

const inside = (page: Page) => page.getByLabel('In', { exact: true });
const enter = async (page: Page, name: string, pin: string) => {
  await page.getByLabel('Name').fill(name);
  await page.getByLabel('PIN').fill(pin);
  const answer = page.waitForResponse('**/api/login');
  await page.getByRole('button', { name: 'ENTER' }).click();
  await answer;
};

test('who knows the PIN is in, also after a reload, until they leave', async ({ page, context }) => {
  await enter(page, 'anna', '1234');
  await expect(inside(page)).toHaveText('anna');
  await expect(page.getByRole('status')).toBeEmpty();
  await page.reload();
  await expect(inside(page)).toHaveText('anna');
  // No program of the page can take the login away.
  expect(await page.evaluate(() => document.cookie)).toBe('');
  const [cookie] = await context.cookies();
  expect(cookie).toMatchObject({ name: 'pages', httpOnly: true, sameSite: 'Strict' });
  await page.getByRole('button', { name: 'LEAVE' }).click();
  await expect(inside(page)).toHaveText('nobody');
  // Whoever kept a copy of the cookie is not in either.
  await context.addCookies([cookie]);
  await page.reload();
  await expect(inside(page)).toHaveText('nobody');
});

test('the PIN of the engineer opens the page of a person', async ({ page }) => {
  await enter(page, 'anna', '9876');
  await expect(inside(page)).toHaveText('engineer');
});

test('each refusal is told, and guessing is followed by a wait', async ({ page }) => {
  const status = page.getByRole('status');
  await enter(page, 'eve', '1234');
  await expect(status).toHaveText('Nobody has this name.');
  await enter(page, 'ben', '1234');
  await expect(status).toHaveText('No PIN was set yet.');
  for (let n = 0; n < 4; n++) {
    // The fourth has to wait already, and after it the wait is long enough to be seen.
    if (n === 3) await page.waitForTimeout(1000);
    await enter(page, 'anna', '0000');
    await expect(status).toHaveText('That is not the PIN.');
  }
  await enter(page, 'anna', '1234');
  await expect(status).toHaveText('Too many tries. Wait 2 s.');
  await page.waitForTimeout(2000);
  await enter(page, 'anna', '1234');
  await expect(inside(page)).toHaveText('anna');
});

test('a server that is gone is told', async ({ page }) => {
  await page.route('**/api/login', (route) => route.abort());
  await page.getByLabel('Name').fill('anna');
  await page.getByLabel('PIN').fill('1234');
  await page.getByRole('button', { name: 'ENTER' }).click();
  await expect(page.getByRole('status')).toHaveText('The server does not answer.');
  expect(said).toHaveLength(1);
  said = [];
});

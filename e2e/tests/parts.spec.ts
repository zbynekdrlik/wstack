import { type Locator, type Page, expect, test } from '@playwright/test';

let said: string[];
test.beforeEach(async ({ page }) => {
  said = [];
  page.on('pageerror', (error) => said.push(String(error)));
  page.on('console', (message) => {
    if (['error', 'warning'].includes(message.type())) said.push(message.text());
  });
  await page.goto('/parts/');
  await expect(button(page, 'Na stenu')).toBeVisible();
});
test.afterEach(() => expect(said).toEqual([]));

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true });
const songs = (page: Page) => page.getByRole('navigation', { name: 'Piesne' });
const row = (page: Page, name: string) => songs(page).getByRole('button', { name });
const ground = (of: Locator, colour: string) => expect(of).toHaveCSS('background-color', colour);
/** The dot of what is on the screens. */
const dot = (of: Locator, side: string) =>
  of.evaluate((one, side) => {
    const { content, backgroundColor } = getComputedStyle(one, side);
    return content === 'none' ? null : backgroundColor;
  }, side);

const LIVE = 'rgb(227, 29, 45)';
const THEMES = {
  Modrá: { bg: 'rgb(8, 16, 31)', chosen: 'rgb(26, 49, 79)', field: 'rgb(52, 81, 119)', cap: 'rgb(98, 115, 145)' },
  Tyrkysová: { bg: 'rgb(9, 9, 19)', chosen: 'rgb(12, 54, 52)', field: 'rgb(36, 90, 85)', cap: 'rgb(105, 105, 128)' },
};

test('the page opens in its theme, and the user may take another', async ({ page }) => {
  const body = page.locator('body');
  await ground(body, THEMES.Modrá.bg);
  for (const [name, theme] of Object.entries(THEMES)) {
    await button(page, name).click();
    await expect(button(page, name)).toHaveAttribute('aria-pressed', 'true');
    await ground(body, theme.bg);
    await expect(body).toHaveCSS('font-family', /^Inter/);
    await expect(body).toHaveCSS('font-weight', '400');
    await ground(row(page, 'Nad mestom svitá'), theme.chosen);
    // The controls are of the theme too.
    await expect(page.locator('.ws-cap')).toHaveCSS('border-color', theme.cap);
    await button(page, 'Úprava').click();
    await ground(button(page, 'Úprava'), theme.field);
  }
  // A page that names no theme is turquoise.
  await button(page, 'Modrá').click();
  await ground(body, THEMES.Modrá.bg);
  await page.evaluate(() => document.documentElement.removeAttribute('data-ws-theme'));
  await ground(body, THEMES.Tyrkysová.bg);
});

test('a space after a Slovak ď is seen in our letters', async ({ page }) => {
  const gap = () =>
    page.evaluate(() => {
      const paint = document.createElement('canvas').getContext('2d')!;
      paint.font = `400 100px ${getComputedStyle(document.body).fontFamily}`;
      const { width, actualBoundingBoxRight } = paint.measureText('ď');
      return width + paint.measureText(' ').width - actualBoundingBoxRight;
    });
  await page.evaluate(() => document.fonts.ready);
  const fonts = await page.evaluate(() => [...document.fonts].map((font) => `${font.family} ${font.status}`));
  expect(fonts.filter((font) => font === 'Inter loaded')).toHaveLength(2);
  expect(await gap()).toBeGreaterThan(20);
});

test('a row is chosen, and another one is on the screens', async ({ page }) => {
  const [first, second] = [row(page, 'Ranné svetlo'), row(page, 'Nad mestom svitá')];
  await expect(second).toHaveAttribute('aria-current', 'true');
  expect([await dot(first, '::after'), await dot(second, '::after')]).toEqual([LIVE, null]);
  await expect(first.locator('i')).toBeHidden();
  await expect(second.locator('i')).toHaveText('11');
  await row(page, 'Ticho').click();
  await expect(second).not.toHaveAttribute('aria-current');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Ticho pred tebou');
  await button(page, 'Na stenu').click();
  expect([await dot(first, '::after'), await dot(row(page, 'Ticho'), '::after')]).toEqual([null, LIVE]);
});

test('a long name ends within its row, and its number is seen', async ({ page }) => {
  const long = row(page, 'Keď ráno');
  const [name, all] = [long.locator('span'), (await long.boundingBox())!];
  expect(await name.evaluate((one) => one.scrollWidth > one.clientWidth)).toBe(true);
  const number = (await long.locator('i').boundingBox())!;
  expect(number.x + number.width).toBeLessThanOrEqual(all.x + all.width - 9);
});

test('a switch shows which way it is, and a key that it is on', async ({ page }) => {
  const [live, edit] = [button(page, 'Naživo'), button(page, 'Úprava')];
  await expect(live).toHaveAttribute('aria-pressed', 'true');
  await expect.poll(() => dot(live, '::before')).toBe(LIVE);
  await edit.click();
  await expect(live).toHaveAttribute('aria-pressed', 'false');
  await expect.poll(() => dot(live, '::before')).toBe('rgb(135, 145, 164)');
  const follow = button(page, 'Sledovať');
  await ground(follow, THEMES.Modrá.chosen);
  await follow.click();
  await page.mouse.move(0, 0);
  await ground(follow, 'rgb(28, 38, 58)');
});

test('buttons with a picture stand in line with those without', async ({ page }) => {
  const tops = await page.locator('article > .ws-button').evaluateAll((all) => all.slice(0, 3).map((one) => one.getBoundingClientRect().top));
  expect(new Set(tops).size).toBe(1);
});

test('in the colours of the user it is seen what is on, and where one types', async ({ page }) => {
  await page.emulateMedia({ forcedColors: 'active' });
  const colour = (of: Locator) => of.evaluate((one) => getComputedStyle(one).backgroundColor);
  const plain = await colour(row(page, 'Ticho'));
  for (const on of [row(page, 'Nad mestom svitá'), button(page, 'Naživo'), button(page, 'Sledovať')]) {
    expect(await colour(on)).not.toBe(plain);
  }
  expect(await dot(row(page, 'Ranné svetlo'), '::after')).not.toBe(plain);
  await page.getByRole('textbox', { name: 'Názov' }).focus();
  await expect(page.getByRole('textbox', { name: 'Názov' })).toHaveCSS('outline-style', 'solid');
});

test('the attributes and elements of an application do what they do elsewhere', async ({ page }) => {
  await expect(button(page, 'Teraz nie')).toHaveCSS('cursor', 'default');
  const seen = await page.evaluate(() => {
    const parts = document.querySelectorAll<HTMLElement>('.ws-button, .ws-row, .ws-field, .ws-modes, .ws-modes > button');
    parts.forEach((one) => (one.hidden = true));
    return [...parts].filter((one) => getComputedStyle(one).display !== 'none').length;
  });
  expect(seen).toBe(0);
});

test('a row may be a link', async ({ page, isMobile }) => {
  await songs(page).evaluate((nav) => nav.insertAdjacentHTML('beforeend', '<a class="ws-row" href="#x" aria-current="page"><span>Odkaz</span></a>'));
  const link = page.getByRole('link', { name: 'Odkaz' });
  await ground(link, THEMES.Modrá.chosen);
  await expect(link).toHaveCSS('text-decoration-line', 'none');
  await link.evaluate((one) => one.removeAttribute('aria-current'));
  // A finger does not hover.
  if (isMobile) return;
  await link.hover();
  await ground(link, 'rgb(28, 38, 58)');
});

test('a field is typed into and shows that it is the one', async ({ page }) => {
  const field = page.getByRole('textbox', { name: 'Hľadať pieseň' });
  // The picture belongs to it.
  await page.locator('header .ws-field svg').click();
  await expect(field).toBeFocused();
  await expect(page.locator('header .ws-field')).toHaveCSS('box-shadow', /rgb\(100, 166, 254\)/);
  await page.keyboard.type('svit');
  await expect(songs(page).getByRole('button')).toHaveText([/Nad mestom svitá/]);
});

test('everything is within the page, and what is pressed most is big enough for a finger on a phone', async ({ page, isMobile }) => {
  for (const name of Object.keys(THEMES)) {
    await button(page, name).click();
    expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
  }
  if (!isMobile) return;
  for (const one of await page.locator('.ws-button:visible, .ws-row:visible, .ws-field:visible').all()) {
    expect((await one.boundingBox())!.height).toBeGreaterThanOrEqual(44);
  }
  // The switch is as high as on the page that the owner approved.
  expect((await button(page, 'Naživo').boundingBox())!.height).toBe(38);
  // iOS makes the page bigger for a field with smaller letters.
  await expect(page.getByRole('textbox', { name: 'Názov' })).toHaveCSS('font-size', '16px');
});

test('a phone on its side has keys and rows for a finger too', async ({ page, isMobile }) => {
  await page.setViewportSize({ width: 844, height: 390 });
  const heights = async (what: string) => {
    const all = await page.locator(what).all();
    expect(all.length).toBeGreaterThan(0);
    return Promise.all(all.map(async (one) => (await one.boundingBox())!.height));
  };
  // A low window of a computer stays as it is.
  expect(Math.min(...(await heights('.ws-button:visible')))).toBe(isMobile ? 44 : 36);
  expect(Math.min(...(await heights('.ws-row:visible')))).toBe(isMobile ? 48 : 34);
});

test('texts have the sizes that have a name, and an application may give one another value', async ({ page, isMobile }) => {
  const size = (of: Locator) => of.evaluate((one) => getComputedStyle(one).fontSize);
  const follow = page.locator('.ws-button:visible').first();
  const name = page.getByRole('textbox', { name: 'Názov' });
  expect(await size(follow)).toBe('14px');
  await expect(follow).toHaveCSS('border-top-left-radius', '9px');
  const all = await page
    .locator('[class*="ws-"]:visible')
    .evaluateAll((all) => [...new Set(all.map((one) => getComputedStyle(one).fontSize))]);
  expect(['11.5px', '13px', '14px', '16px', '18px', '24px']).toEqual(expect.arrayContaining(all));

  // The first sheet is the page's own; ours is adopted beside it.
  await page.evaluate(() => document.styleSheets[0].insertRule(':root { --text-base: 15px; --round-key: 2px; }'));
  for (const theme of Object.keys(THEMES)) {
    await button(page, theme).click();
    expect(await size(follow)).toBe('15px');
    await expect(follow).toHaveCSS('border-top-left-radius', '2px');
    expect(await size(name)).toBe(isMobile ? '16px' : '15px');
  }
});

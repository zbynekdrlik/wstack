import { type Page, expect, test } from '@playwright/test';

let said: string[];
test.beforeEach(async ({ page }) => {
  said = [];
  page.on('pageerror', (error) => said.push(String(error)));
  page.on('console', (message) => {
    if (['error', 'warning'].includes(message.type())) said.push(message.text());
  });
  await page.goto('/parts/');
  await expect(button(page, 'Upraviť')).toBeVisible();
});
test.afterEach(() => expect(said).toEqual([]));

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true });
const dialog = (page: Page, name: string) => page.getByRole('dialog', { name, exact: true });
const name = (page: Page) => page.getByRole('textbox', { name: 'Názov piesne' });
const message = (page: Page) => page.getByRole('status');

test('a dialog takes the focus, keeps it, and gives it back', async ({ page }) => {
  await button(page, 'Upraviť').focus();
  await page.keyboard.press('Enter');
  await expect(name(page)).toBeFocused();
  // From the cross backwards to the last key, and on to the cross again.
  await page.keyboard.press('Shift+Tab');
  await expect(button(page, 'Zavrieť')).toBeFocused();
  await page.keyboard.press('Shift+Tab');
  await expect(button(page, 'Uložiť')).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(button(page, 'Zavrieť')).toBeFocused();
  // A press on no element of it is still within it.
  await page.getByRole('heading', { name: 'Upraviť pieseň' }).click();
  await page.keyboard.press('Shift+Tab');
  await expect(button(page, 'Uložiť')).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(dialog(page, 'Upraviť pieseň')).toBeHidden();
  await expect(button(page, 'Upraviť')).toBeFocused();
});

test('what is typed stays, and a press beside it closes no form', async ({ page }) => {
  await button(page, 'Upraviť').click();
  await name(page).fill('Nová');
  await page.mouse.click(5, 5);
  await expect(name(page)).toBeVisible();
  await button(page, 'Zavrieť').click();
  await expect(name(page)).toBeHidden();
  await button(page, 'Upraviť').click();
  await expect(name(page)).toHaveValue('Nová');
  await button(page, 'Uložiť').click();
  await expect(dialog(page, 'Upraviť pieseň')).toBeHidden();
  await expect(message(page)).toHaveText('Pieseň je uložená');
  await expect(message(page)).toHaveCSS('background-color', 'rgb(20, 83, 45)');
});

test('a question lies over the dialog that asked it, and Escape closes it alone', async ({ page }) => {
  await button(page, 'Upraviť').click();
  await button(page, 'Zmazať').last().click();
  const question = dialog(page, 'Zmazať pieseň?');
  await expect(button(page, 'Nechať')).toBeFocused();
  // It stands before the other one in the page.
  const onTop = await question.evaluate((one) => {
    const { x, y, width } = one.getBoundingClientRect();
    return one.contains(document.elementFromPoint(x + width / 2, y + 30));
  });
  expect(onTop).toBe(true);
  await page.keyboard.press('Escape');
  await expect(question).toBeHidden();
  await expect(name(page)).toBeVisible();
  await button(page, 'Zmazať').last().click();
  await button(page, 'Zmazať pieseň').click();
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(message(page)).toHaveText('Pieseň je zmazaná');
});

test('a press beside a list closes it, but not one that began in it', async ({ page }) => {
  const list = dialog(page, 'Knižnice');
  await page.getByRole('button', { name: 'Knižnica' }).click();
  const box = (await list.boundingBox())!;
  await page.mouse.move(box.x + 60, box.y + 20);
  await page.mouse.down();
  await page.mouse.move(5, 5);
  await page.mouse.up();
  await expect(list).toBeVisible();
  await page.mouse.click(5, 5);
  await expect(list).toBeHidden();
  await page.getByRole('button', { name: 'Knižnica' }).click();
  await list.getByRole('button', { name: 'Detské' }).click();
  await expect(page.getByRole('button', { name: 'Knižnica' }).locator('small')).toHaveText('Detské');
});

test('the keys of a dialog are seen where the rest does not fit, and it is within the page', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 330 });
  await button(page, 'Upraviť').click();
  await expect(button(page, 'Uložiť')).toBeInViewport({ ratio: 1 });
  await expect(button(page, 'Zavrieť')).toBeInViewport({ ratio: 1 });
  const inside = page.locator('.ws-inside:visible');
  expect(await inside.evaluate((one) => [one.scrollHeight > one.clientHeight, one.scrollWidth <= one.clientWidth])).toEqual([true, true]);
  await page.getByRole('checkbox').check();
  await expect(page.getByRole('checkbox')).toBeInViewport({ ratio: 1 });
});

test('a dialog stands above the keyboard of a phone', async ({ page }) => {
  // A keyboard makes what is seen smaller, not the page.
  await page.evaluate(() => {
    const view = visualViewport!;
    Object.defineProperty(view, 'height', { get: () => innerHeight - 300, configurable: true });
  });
  await button(page, 'Upraviť').click();
  const bottom = async () => {
    const { y, height } = (await dialog(page, 'Upraviť pieseň').boundingBox())!;
    return y + height;
  };
  const all = page.viewportSize()!.height;
  expect(await bottom()).toBeLessThanOrEqual(all - 300);
  await page.evaluate(() => {
    delete (visualViewport as { height?: number }).height;
    visualViewport!.dispatchEvent(new Event('resize'));
  });
  await expect.poll(async () => (await page.locator('.ws-veil:visible').boundingBox())!.height).toBe(all);
});

test('a sheet stands on the lower edge over the whole width', async ({ page }) => {
  await button(page, 'Viac').click();
  const sheet = dialog(page, 'Viac');
  const { width, height } = page.viewportSize()!;
  await expect.poll(async () => { const box = (await sheet.boundingBox())!; return [box.x, box.width, box.y + box.height]; }).toEqual([0, width, height]);
  await page.mouse.click(20, 20);
  await expect(sheet).toBeHidden();
});

test('a menu closes by Escape, by a press elsewhere and by what is chosen', async ({ page }) => {
  const menu = button(page, 'Pripojenia');
  const item = button(page, 'Stena');
  await expect(item).toBeHidden();
  await menu.click();
  await expect(menu).toHaveAttribute('aria-expanded', 'true');
  await expect(item).toBeInViewport({ ratio: 1 });
  await expect(page.locator('.ws-panel:visible')).toBeInViewport({ ratio: 1 });
  await item.focus();
  await page.keyboard.press('Escape');
  await expect(item).toBeHidden();
  await expect(menu).toBeFocused();
  await menu.click();
  await page.getByRole('heading', { level: 1 }).click();
  await expect(item).toBeHidden();
  await menu.click();
  await menu.click();
  await expect(item).toBeHidden();
  await menu.click();
  await button(page, 'Server').focus();
  await page.keyboard.press('Tab');
  await expect(item).toBeHidden();
  await menu.click();
  await item.click();
  await expect(item).toBeHidden();
  await expect(message(page)).toHaveText('Stena je pripojená');
});

test('a message goes by itself, and a new one has its whole time', async ({ page, isMobile }) => {
  const choose = async (what: string) => {
    await button(page, 'Pripojenia').click();
    await button(page, what).click();
  };
  const seen = page.locator('.ws-message.ws-seen');
  await choose('Stena');
  await expect(seen).toHaveText('Stena je pripojená');
  await page.waitForTimeout(2500);
  await choose('Server');
  await page.waitForTimeout(2500);
  await expect(seen).toHaveText('Server neodpovedá, skúste to o chvíľu znova');
  await expect(message(page)).toHaveAttribute('aria-live', 'assertive');
  if (isMobile) {
    const [one, bar] = [(await seen.boundingBox())!, (await page.getByRole('navigation', { name: 'Sekcie' }).boundingBox())!];
    expect(one.y + one.height).toBeLessThanOrEqual(bar.y);
  }
  await expect(seen).toHaveCount(0);
});

test('the bar of a phone shows where one is', async ({ page }) => {
  const bar = page.getByRole('navigation', { name: 'Sekcie' });
  await expect(bar.getByRole('link', { name: 'Piesne' })).toHaveCSS('color', 'rgb(100, 166, 254)');
  await expect(button(page, 'Viac')).toHaveCSS('color', 'rgb(135, 145, 164)');
  expect((await button(page, 'Viac').boundingBox())!.height).toBeGreaterThanOrEqual(44);
});

import { type Locator, type Page, expect, test } from '@playwright/test';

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
const message = (page: Page) => page.locator('.ws-message');
const move = (page: Page) => button(page, 'Presunúť');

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
  // The keys do not lie over what has the focus.
  const isFree = (of: Locator) => of.evaluate((one) => {
    const foot = document.querySelector('.ws-dialog form > .ws-foot')!.getBoundingClientRect();
    return one.getBoundingClientRect().bottom <= foot.top;
  });
  await name(page).focus();
  for (let n = 0; n < 2; n++) await page.keyboard.press('Tab');
  await expect(page.locator('textarea')).toBeFocused();
  await expect.poll(() => isFree(page.locator('textarea'))).toBe(true);
  await page.keyboard.press('Tab');
  await expect.poll(() => isFree(move(page))).toBe(true);
});

test('a dialog stands above the keyboard of a phone', async ({ page }) => {
  // A keyboard makes what is seen smaller, not the page.
  await page.evaluate(() => {
    const view = visualViewport!;
    Object.defineProperty(view, 'height', { get: () => innerHeight - 300, configurable: true });
  });
  await button(page, 'Upraviť').click();
  await expect.poll(async () => (await page.locator('.ws-veil:visible').boundingBox())!.height).toBe(page.viewportSize()!.height - 300);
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
  // The last one.
  await button(page, 'Verš').focus();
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
  await expect(page.getByRole('alert')).toHaveText('Server neodpovedá, skúste to o chvíľu znova');
  await expect(page.getByRole('status')).toHaveText('');
  if (isMobile) {
    const [one, bar] = [(await seen.boundingBox())!, (await page.getByRole('navigation', { name: 'Sekcie' }).boundingBox())!];
    expect(one.y + one.height).toBeLessThanOrEqual(bar.y);
  }
  await expect(seen).toHaveCount(0);
  // It is empty for the next one, which may say the same.
  await expect(message(page)).toHaveText('');
  await expect(page.getByRole('alert')).toHaveCount(1);
});

const told = async (page: Page, what: string) => {
  await button(page, 'Pripojenia').click();
  await button(page, what).click();
};

test('the key of a message takes back what was done, once', async ({ page, isMobile }) => {
  await told(page, 'Záložka');
  const back = page.locator('.ws-message button[data-role="back"]');
  await expect(back).toHaveText('Späť');
  await expect(page.getByRole('status')).toContainText('Zmazané: Hebrejom 12:6');
  if (isMobile) expect((await back.boundingBox())!.height).toBeGreaterThanOrEqual(44);
  // A press beside the key does nothing.
  await page.getByText('Zmazané: Hebrejom 12:6').click();
  await expect(back).toBeVisible();
  // Twice at once: it fades after the first.
  await back.evaluate((key: HTMLElement) => (key.click(), key.click()));
  await expect(message(page)).toHaveText('Záložka je späť');
  await expect(page.locator('.ws-message.ws-seen')).toHaveCount(1);
  await expect(back).toHaveCount(0);
  await expect(page.locator('output')).toHaveText('1');
});

test('what the key says may stay', async ({ page }) => {
  await told(page, 'Kázeň');
  await button(page, 'Späť').click();
  await expect(page.locator('.ws-message.ws-seen')).toContainText('Kázeň sa nevrátila');
  await page.waitForTimeout(500);
  await expect(page.locator('.ws-message.ws-seen')).toHaveCount(1);
});

for (const [what, on] of [
  ['Záložka', '.ws-message button'],
  ['Verš', '.ws-message'],
]) {
  test(`a double press on a message does not reach what lies under it: ${what}`, async ({ page }) => {
    await page.evaluate(() => {
      const under = { presses: 0 };
      Object.assign(window, { under });
      addEventListener('click', (event) => {
        // The key itself may be gone from the page by now.
        const on = event.composedPath().filter((one) => one instanceof Element);
        if (!on.some((one) => one.matches('.ws-message'))) under.presses++;
      });
    });
    const presses = () => page.evaluate(() => (window as unknown as { under: { presses: number } }).under.presses);
    await told(page, what);
    const before = await presses();
    const box = (await page.locator(on).boundingBox())!;
    const at = [box.x + box.width / 2, box.y + box.height / 2] as const;
    await page.mouse.dblclick(...at, { delay: 30 });
    expect(await presses()).toBe(before);
    // Soon it does again.
    await page.waitForTimeout(500);
    await page.mouse.click(...at);
    expect(await presses()).toBe(before + 1);
  });
}

test('a double press on a key does not press the next one', async ({ page }) => {
  await told(page, 'Kázeň');
  await button(page, 'Späť').dblclick();
  await expect(button(page, 'Znova')).toBeVisible();
  await expect(page.locator('output')).toHaveText('0');
  await page.waitForTimeout(500);
  await button(page, 'Znova').click();
  await expect(page.locator('output')).toHaveText('1');
});

test('the key gives the focus back', async ({ page }) => {
  await told(page, 'Záložka');
  const field = page.getByRole('textbox', { name: 'Hľadať pieseň' });
  await field.focus();
  await button(page, 'Späť').focus();
  await page.keyboard.press('Enter');
  await expect(message(page)).toHaveText('Záložka je späť');
  await expect(field).toBeFocused();
  // Also when nobody presses it.
  await told(page, 'Záložka');
  await field.focus();
  await button(page, 'Späť').focus();
  await expect(page.locator('.ws-message.ws-seen')).toHaveCount(0);
  await expect(field).toBeFocused();
});

test.describe('on a tablet', () => {
  test.use({ hasTouch: true, viewport: { width: 1024, height: 768 } });
  test('the key of a message is big enough for a finger', async ({ page }) => {
    // What the browser says of its pointer, which it is not told by `hasTouch` alone.
    const client = await page.context().newCDPSession(page);
    await client.send('Emulation.setEmulatedMedia', { features: [{ name: 'pointer', value: 'coarse' }] });
    await told(page, 'Záložka');
    expect((await button(page, 'Späť').boundingBox())!.height).toBeGreaterThanOrEqual(44);
  });
});

test('a message with a key is seen for five seconds, and its key goes with it', async ({ page }) => {
  await told(page, 'Záložka');
  await page.waitForTimeout(4000);
  await expect(page.locator('.ws-message.ws-seen')).toHaveCount(1);
  await expect(page.locator('.ws-message.ws-seen')).toHaveCount(0);
  await expect(button(page, 'Späť')).toHaveCount(0);
});

test('a message that stays goes by a press on it, or for another one', async ({ page }) => {
  const seen = page.locator('.ws-message.ws-seen');
  await told(page, 'Verš');
  await page.waitForTimeout(6000);
  await expect(seen).toHaveText('Nie je na stene: ťukni znova');
  await seen.click();
  await expect(message(page)).toHaveText('');
  await told(page, 'Verš');
  await told(page, 'Stena');
  await expect(seen).toHaveText('Stena je pripojená');
  // The one after it goes by itself again, and lets a press through.
  await expect(seen).toHaveCSS('pointer-events', 'none');
  await expect(seen).toHaveCount(0);
});

test('a press on a message takes the focus from nobody', async ({ page }) => {
  await told(page, 'Záložka');
  const field = page.getByRole('textbox', { name: 'Hľadať pieseň' });
  await field.focus();
  await button(page, 'Späť').click();
  await expect(message(page)).toHaveText('Záložka je späť');
  await expect(field).toBeFocused();
});

test('the bar of a phone shows where one is', async ({ page }) => {
  const bar = page.getByRole('navigation', { name: 'Sekcie' });
  await expect(bar.getByRole('link', { name: 'Piesne' })).toHaveCSS('color', 'rgb(100, 166, 254)');
  await expect(button(page, 'Viac')).toHaveCSS('color', 'rgb(135, 145, 164)');
  expect((await button(page, 'Viac').boundingBox())!.height).toBeGreaterThanOrEqual(44);
});

test('a menu in a dialog keeps the focus there, and gives it back after what it opened', async ({ page }) => {
  await button(page, 'Upraviť').click();
  await move(page).focus();
  await page.keyboard.press('Enter');
  const last = button(page, 'Na koniec');
  // What is only said in it is no choice.
  await page.getByText('Kam má ísť').click();
  await expect(last).toBeVisible();
  await button(page, 'Uložiť').focus();
  await expect(last).toBeHidden();
  await move(page).click();
  await button(page, 'Uložiť').evaluate((one) => (one as HTMLButtonElement).disabled = true);
  await page.locator('.ws-dialog .ws-foot > *, .ws-tick').evaluateAll((all) => all.forEach((one) => (one as HTMLElement).hidden = true));
  await last.focus();
  await page.keyboard.press('Tab');
  await expect(button(page, 'Zavrieť')).toBeFocused();
  await move(page).click();
  await button(page, 'Do knižnice').focus();
  await page.keyboard.press('Enter');
  await expect(dialog(page, 'Knižnice')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(move(page)).toBeFocused();
});

test('two dialogs that close at once give the focus back', async ({ page }) => {
  await button(page, 'Upraviť').click();
  await move(page).click();
  await button(page, 'Do knižnice').click();
  await dialog(page, 'Knižnice').getByRole('button', { name: 'Detské' }).click();
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(button(page, 'Upraviť')).toBeFocused();
});

test('a dialog has the focus also when its first field cannot take it', async ({ page }) => {
  await name(page).or(page.locator('[data-ws-first][required]')).evaluate((one) => ((one as HTMLInputElement).disabled = true));
  await button(page, 'Upraviť').click();
  await expect(dialog(page, 'Upraviť pieseň')).toBeFocused();
});

test('a menu at the lower edge opens upwards, within the page', async ({ page }) => {
  await page.locator('header .ws-menu').evaluate((one: HTMLElement) => Object.assign(one.style, { position: 'fixed', bottom: '60px', right: '4px' }));
  await button(page, 'Pripojenia').click();
  await expect(page.locator('.ws-panel:visible')).toBeInViewport({ ratio: 1 });
  await expect(button(page, 'Stena')).toBeInViewport({ ratio: 1 });
});

test('the wheel over the veil moves nothing under it', async ({ page, isMobile }) => {
  if (isMobile) return;
  await page.setViewportSize({ width: 900, height: 400 });
  await page.locator('main').evaluate((one) => (one.style.minHeight = '2000px'));
  await button(page, 'Upraviť').click();
  await page.mouse.move(10, 200);
  await page.mouse.wheel(0, 200);
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => scrollY)).toBe(0);
});

test('a menu low in a dialog is seen whole', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 660 });
  await button(page, 'Upraviť').click();
  await move(page).click();
  const inside = (await page.locator('.ws-inside:visible').boundingBox())!;
  const list = (await page.locator('.ws-dialog .ws-panel:visible').boundingBox())!;
  expect(list.y).toBeGreaterThanOrEqual(inside.y);
  expect(list.y + list.height).toBeLessThanOrEqual(inside.y + inside.height);
});

test('the key that deletes stands last and is filled in a question, and at the far end in a form', async ({ page }) => {
  const left = async (of: Locator) => (await of.boundingBox())!.x;
  await button(page, 'Upraviť').click();
  const form = button(page, 'Zmazať').last();
  expect(await left(form)).toBeLessThan((await left(button(page, 'Zrušiť'))) - 40);
  await expect(form).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  await form.click();
  const [keep, sure] = [button(page, 'Nechať'), button(page, 'Zmazať pieseň')];
  const { x, width } = (await keep.boundingBox())!;
  expect((await left(sure)) - x - width).toBeCloseTo(8, 0);
  const box = (await dialog(page, 'Zmazať pieseň?').boundingBox())!;
  expect(box.x + box.width - (await left(sure)) - (await sure.boundingBox())!.width).toBeCloseTo(20, 0);
  await expect(sure).toHaveCSS('background-color', 'rgb(143, 22, 32)');
  await expect(sure).toHaveCSS('color', 'rgb(237, 240, 246)');
});

test('a press beside a form closes it while nothing is written in it', async ({ page }) => {
  await button(page, 'Upraviť').click();
  await name(page).fill('N');
  await page.mouse.click(5, 5);
  await expect(name(page)).toBeVisible();
  await name(page).fill('');
  await page.mouse.click(5, 5);
  await expect(name(page)).toBeHidden();
});

test('the cross and the button of a menu have the attributes of the application', async ({ page }) => {
  const menu = page.locator('button[data-role="links"]');
  await expect(menu).toHaveAttribute('title', 'Čo je pripojené');
  await expect(menu).toHaveAttribute('data-state', 'off');
  await menu.click();
  await expect(menu).toHaveAttribute('aria-expanded', 'true');
  await button(page, 'Stena').click();
  await expect(menu).toHaveAttribute('data-state', 'on');
  await button(page, 'Upraviť').click();
  await page.locator('button[data-role="song-close"]').click();
  await expect(name(page)).toBeHidden();
});

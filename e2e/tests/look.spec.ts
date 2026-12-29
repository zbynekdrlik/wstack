import { type Locator, type Page, expect, test } from '@playwright/test';

let said: string[];
test.beforeEach(async ({ page }) => {
  said = [];
  page.on('pageerror', (error) => said.push(String(error)));
  page.on('console', (message) => {
    if (['error', 'warning'].includes(message.type())) said.push(message.text());
  });
  await page.goto('/look/');
  await expect(fader(page, 'Voice')).toBeVisible();
});
test.afterEach(() => expect(said).toEqual([]));

const fader = (page: Page, name: string) => page.getByRole('slider', { name });
const told = (page: Page, name: string) => page.getByLabel(name, { exact: true });
const cap = (of: Locator) => of.locator('.ws-cap');
const middle = async (of: Locator) => {
  const box = (await of.boundingBox())!;
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
};
const db = async (of: Locator) => parseFloat((await of.textContent())!);

/** Fingers on the screen, as the browser gets them. */
const fingers = async (page: Page) => {
  const browser = await page.context().newCDPSession(page);
  type Finger = { x: number; y: number; id: number };
  return (type: 'touchStart' | 'touchMove' | 'touchEnd', touchPoints: Finger[], timestamp?: number) =>
    browser.send('Input.dispatchTouchEvent', { type, touchPoints, timestamp });
};

test('a fader goes with the mouse, from wherever it is taken', async ({ page }) => {
  const voice = fader(page, 'Voice');
  const at = await middle(cap(voice));
  // Far from the cap: nothing jumps.
  await page.mouse.move(at.x, at.y + 60);
  await page.mouse.down();
  await expect(told(page, 'Voice now')).toHaveText('-20.0 dB');
  await page.mouse.move(at.x, at.y + 59);
  await page.mouse.move(at.x, at.y + 9, { steps: 2 });
  await expect(voice).toHaveClass(/ws-held/);
  // The way is 296 px long for 72 dB, and fast moves go one to one.
  await expect.poll(() => db(told(page, 'Voice now'))).toBeCloseTo(-20 + (50 / 296) * 72, 0);
  await page.mouse.up();
  await expect(voice).not.toHaveClass(/ws-held/);
  const moved = await middle(cap(voice));
  expect(moved.y).toBeCloseTo(at.y - 50, -1);
  await expect(voice).toHaveAttribute('aria-valuetext', (await told(page, 'Voice now').textContent())!);
});

test('a small move is a fine one', async ({ page }) => {
  const at = await middle(cap(fader(page, 'Voice')));
  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await page.mouse.move(at.x, at.y - 1);
  await page.mouse.move(at.x, at.y - 2);
  await page.mouse.up();
  const now = await db(told(page, 'Voice now'));
  expect(now).toBeGreaterThan(-20);
  expect(now).toBeLessThanOrEqual(-19.7);
});

test('a value under the way of its fader is not made louder by a drag down', async ({ page }) => {
  const input = fader(page, 'Input');
  const at = await middle(cap(input));
  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await page.mouse.move(at.x, at.y + 5);
  await page.mouse.move(at.x + 5, at.y + 60, { steps: 5 });
  await expect(input).toHaveClass(/ws-held/);
  await page.mouse.up();
  await expect(input).not.toHaveClass(/ws-held/);
  await expect(input).toHaveAttribute('aria-valuetext', '-35.0 dB');
});

test('arrow keys set it, also right after a touch', async ({ page }) => {
  const voice = fader(page, 'Voice');
  await voice.click();
  await expect(voice).toBeFocused();
  await page.keyboard.press('ArrowUp');
  await page.keyboard.press('ArrowUp');
  await page.keyboard.press('ArrowLeft');
  await expect(told(page, 'Voice now')).toHaveText('-19.9 dB');
  await expect(voice).toHaveAttribute('aria-valuenow', '-19.9');
  await expect(voice).not.toHaveClass(/ws-held/, { timeout: 500 });
});

test('two fingers move two faders, and a double tap takes one home', async ({ page, isMobile }) => {
  test.slow();
  if (!isMobile) await page.setViewportSize({ width: 800, height: 700 });
  const touch = await fingers(page);
  const [voice, music] = [await middle(fader(page, 'Voice')), await middle(fader(page, 'Music'))];
  const both = (by: number) => [
    { ...voice, y: voice.y - by, id: 1 },
    { ...music, y: music.y + by, id: 2 },
  ];
  await touch('touchStart', [both(0)[0]]);
  await touch('touchStart', both(0));
  for (const by of [5, 25, 45, 65]) await touch('touchMove', both(by));
  await touch('touchEnd', []);
  await expect.poll(() => db(told(page, 'Voice now'))).toBeGreaterThan(-10);
  await expect.poll(() => db(told(page, 'Music now'))).toBeLessThan(-30);
  // Its page did not scroll under them.
  expect(await page.evaluate(() => scrollY)).toBe(0);
  await expect(fader(page, 'Voice')).not.toHaveClass(/ws-held/);
  // As quick as fingers are, however slow this computer is.
  const start = Date.now() / 1000;
  for (const tap of [start, start + 0.12]) {
    await touch('touchStart', [{ ...voice, id: 3 }], tap);
    await touch('touchEnd', [], tap + 0.04);
  }
  await expect(told(page, 'Voice now')).toHaveText('0.0 dB');
});

test('a slow server is asked for the newest alone, and a refusal shows what is', async ({ page }) => {
  const music = fader(page, 'Music');
  const at = await middle(cap(music));
  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await page.mouse.move(at.x, at.y - 1);
  for (let by = 5; by <= 50; by += 5) await page.mouse.move(at.x, at.y - by);
  await page.mouse.up();
  const wanted = (await music.getAttribute('aria-valuetext'))!;
  expect(parseFloat(wanted)).toBeGreaterThan(-12);
  await expect(told(page, 'Music now')).toHaveText(wanted);
  await expect(told(page, 'At once')).toHaveText('1');
  // Over 0 dB it refuses.
  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await page.mouse.move(at.x, at.y - 1);
  await page.mouse.move(at.x, at.y - 90);
  await page.mouse.up();
  await expect.poll(async () => parseFloat((await music.getAttribute('aria-valuetext'))!)).toBeLessThanOrEqual(0);
});

test('a setting is slid, stepped and typed', async ({ page }) => {
  const slider = page.getByRole('slider', { name: 'Tone' });
  const typed = page.getByRole('textbox', { name: 'Tone' });
  await expect(typed).toHaveValue('440 Hz');
  await typed.fill('1,5k');
  await typed.press('Enter');
  await expect(typed).toHaveValue('1.50 kHz');
  // What is no value leaves it.
  await typed.fill('loud');
  await typed.press('Enter');
  await expect(typed).toHaveValue('1.50 kHz');
  await slider.focus();
  await page.keyboard.press('ArrowDown');
  await expect(typed).toHaveValue('1.45 kHz');
  // Beside its handle a press does nothing; the handle goes with the mouse.
  const box = (await slider.boundingBox())!;
  const y = box.y + box.height / 2;
  await page.mouse.click(box.x + 20, y);
  await expect(typed).toHaveValue('1.45 kHz');
  const handle = box.x + 9 + (box.width - 18) * (Math.log(1450 / 20) / Math.log(1000));
  await page.mouse.move(handle, y);
  await page.mouse.down();
  await page.mouse.move(box.x + 2, y, { steps: 4 });
  await page.mouse.up();
  await expect(typed).toHaveValue('20 Hz');
});

test('a stepper goes by its step and can be typed past it', async ({ page }) => {
  const delay = page.getByRole('textbox', { name: 'Delay' });
  await page.getByRole('button', { name: 'Delay: more' }).click();
  await expect(delay).toHaveValue('12.5 ms');
  await page.getByRole('button', { name: 'Delay: less' }).click();
  await page.getByRole('button', { name: 'Delay: less' }).click();
  await expect(delay).toHaveValue('11.5 ms');
  await delay.fill('500');
  await delay.blur();
  await expect(delay).toHaveValue('200 ms');
});

test('a delay keeps its tenths and a loudness its unit, and both are seen whole', async ({ page }) => {
  const late = page.getByRole('textbox', { name: 'Late' });
  const point = page.getByRole('textbox', { name: 'Point' });
  await expect(late).toHaveValue('-1000.0 ms');
  await expect(point).toHaveValue('-23.0 LUFS');
  for (const field of [late, point]) {
    expect(await field.evaluate((it: HTMLInputElement) => it.scrollWidth - it.clientWidth)).toBe(0);
  }
  await late.fill('135.5');
  await late.press('Enter');
  await expect(late).toHaveValue('135.5 ms');
  await page.getByRole('button', { name: 'Late: more' }).click();
  await expect(late).toHaveValue('135.6 ms');
  await point.fill('\u221218,5');
  await point.press('Enter');
  await expect(point).toHaveValue('-18.5 LUFS');
});

test('a careful key wants a second press, for a while', async ({ page }) => {
  await page.clock.install();
  const key = page.locator('.ws-careful');
  const restarted = told(page, 'Restarted');
  await key.click();
  await expect(key).toHaveText('REALLY?');
  await page.clock.runFor(5_100);
  await expect(key).toHaveText('RESTART');
  await expect(restarted).toHaveText('0');
  await key.click();
  await key.click();
  await expect(restarted).toHaveText('1');
  await expect(key).toHaveText('RESTART');
});

test('a level rises at once and falls slowly, its top last', async ({ page }) => {
  const level = page.locator('.ws-lying');
  const part = (name: string) =>
    level.evaluate((it, name) => parseFloat((it as HTMLElement).style.getPropertyValue(name)), name);
  expect(await part('--ws-l')).toBe(0);
  await page.getByRole('button', { name: 'LOUD' }).click();
  await expect.poll(() => part('--ws-l')).toBe(75);
  await page.getByRole('button', { name: 'SILENT' }).click();
  await expect.poll(() => part('--ws-l')).toBeLessThan(70);
  expect(await part('--ws-top')).toBe(75);
  await expect.poll(() => part('--ws-top')).toBe(0);
  expect(await part('--ws-l')).toBe(0);
});

test('the letters are ours, and the page may choose its own colours', async ({ page }) => {
  await page.evaluate(() => document.fonts.ready);
  const fonts = await page.evaluate(() => [...document.fonts].map((font) => `${font.family} ${font.status}`));
  expect(fonts).toHaveLength(4);
  expect(fonts.every((font) => font.endsWith(' loaded'))).toBe(true);
  expect(await page.evaluate(() => document.adoptedStyleSheets.length)).toBe(1);
  const colours = await page.evaluate(() => {
    const of = getComputedStyle(document.documentElement);
    return [of.getPropertyValue('--accent'), of.getPropertyValue('--text')];
  });
  expect(colours).toEqual(['#ff9f5a', '#efeff5']);
});

test('what goes away while it moves is no fault', async ({ page }) => {
  await page.getByRole('button', { name: 'LOUD' }).click();
  await page.getByRole('button', { name: 'SILENT' }).click();
  await page.getByRole('button', { name: 'AWAY' }).click();
  await expect(page.locator('.ws-lying')).toHaveCount(0);
  // The others go on.
  const other = page.locator('.ws-beside .ws-level').first();
  await expect
    .poll(() => other.evaluate((it) => parseFloat((it as HTMLElement).style.getPropertyValue('--ws-top'))))
    .toBe(0);
});

test('after a refusal the place where the finger ended counts', async ({ page }) => {
  const music = fader(page, 'Music');
  const at = await middle(cap(music));
  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await page.mouse.move(at.x, at.y - 1);
  await page.mouse.move(at.x, at.y - 110);
  await expect.poll(async () => parseFloat((await music.getAttribute('aria-valuetext'))!)).toBeGreaterThan(0);
  await page.mouse.move(at.x, at.y - 60);
  await page.mouse.up();
  await expect.poll(() => db(told(page, 'Music now'))).toBeLessThan(0);
  await expect.poll(() => db(told(page, 'Music now'))).toBeGreaterThan(-12);
  await expect(music).toHaveAttribute('aria-valuetext', (await told(page, 'Music now').textContent())!);
});

test('an arrow key ends the way home of a double tap', async ({ page }) => {
  const voice = fader(page, 'Voice');
  const at = await middle(voice);
  const touch = await fingers(page);
  const start = Date.now() / 1000;
  for (const tap of [start, start + 0.12]) {
    await touch('touchStart', [{ ...at, id: 1 }], tap);
    await touch('touchEnd', [], tap + 0.04);
  }
  await expect.poll(() => db(told(page, 'Voice now'))).toBeGreaterThan(-20);
  await voice.press('ArrowDown');
  const now = await db(told(page, 'Voice now'));
  expect(now).toBeLessThan(0);
  await page.waitForTimeout(500);
  expect(await db(told(page, 'Voice now'))).toBe(now);
});

test('a mouse whose release was lost does not move it any more', async ({ page }) => {
  const voice = fader(page, 'Voice');
  const at = await middle(cap(voice));
  await voice.dispatchEvent('pointerdown', {
    pointerId: 1, pointerType: 'mouse', isPrimary: true, button: 0, buttons: 1, clientY: at.y,
  });
  await page.mouse.move(at.x, at.y - 30);
  await page.mouse.move(at.x, at.y - 60);
  await expect(voice).not.toHaveClass(/ws-held/);
  await expect(told(page, 'Voice now')).toHaveText('-20.0 dB');
});

for (const name of ['Own', 'Kept']) test(`a field that goes away while somebody types sets nothing: ${name}`, async ({ page }) => {
  const typed = page.getByRole('textbox', { name });
  await typed.fill('7');
  // A click would take the focus away first.
  await page.getByRole('button', { name: 'AWAY' }).dispatchEvent('click');
  await expect(typed).toHaveCount(0);
  // The page goes on.
  await page.getByRole('button', { name: '1 kHz' }).click();
  await expect(page.getByRole('textbox', { name: 'Tone' })).toHaveValue('1.00 kHz');
  await expect(page.getByLabel('Kept now')).toHaveText('5.00 ms');
});

test('a value that comes does not go in between typed letters', async ({ page }) => {
  const typed = page.getByRole('textbox', { name: 'Tone' });
  await typed.focus();
  await page.keyboard.type('12');
  await page.getByRole('button', { name: '1 kHz' }).evaluate((key) => (key as HTMLElement).click());
  await page.keyboard.type('5');
  await expect(typed).toHaveValue('125');
  await page.keyboard.press('Enter');
  await expect(typed).toHaveValue('125 Hz');
  // And it is told again what comes.
  await page.getByRole('button', { name: '1 kHz' }).evaluate((key) => (key as HTMLElement).click());
  await expect(typed).toHaveValue('1.00 kHz');
});

// The screen of the computer stays on while somebody watches.
import { type Page, expect, test } from '@playwright/test';
import { Picture, listen } from './view-helpers';

type Browser = {
  /** What the browser gave, and what it was asked for and did not give. */
  locks: WakeLockSentinel[];
  refused: number;
  refuses: boolean;
  unseen: boolean;
  /** So much later it is for the page, ms. */
  later: number;
};

// The Chromium of the tests asks for this one where the whole browser does not.
test.use({ permissions: ['screen-wake-lock'] });

let said: string[];
let picture: Picture;
test.beforeEach(async ({ page }, info) => {
  said = listen(page);
  picture = new Picture(page, info);
  await picture.is('play');
  // The browser's own lock, with a look at who has it, and a page that can be hidden and grow old.
  await page.addInitScript(() => {
    const here = window as unknown as Browser;
    Object.assign(here, { locks: [], refused: 0, refuses: false, unseen: false, later: 0 });
    Object.defineProperty(document, 'hidden', { get: () => here.unseen });
    const now = performance.now.bind(performance);
    performance.now = () => now() + here.later;
    const request = navigator.wakeLock.request.bind(navigator.wakeLock);
    navigator.wakeLock.request = async (what) => {
      if (here.refuses) {
        here.refused += 1;
        throw new DOMException('the battery is low', 'NotAllowedError');
      }
      const lock = await request(what);
      here.locks.push(lock);
      return lock;
    };
  });
});
test.afterEach(async () => {
  await picture.is('kill');
  expect(said).toEqual([]);
});

const set = (page: Page, what: Partial<Browser>) => page.evaluate((what) => void Object.assign(window, what), what);
/** For each lock that was given whether it still holds. */
const locks = (page: Page) =>
  page.evaluate(() => (window as unknown as Browser).locks.map((lock) => !lock.released));
const refused = (page: Page) => page.evaluate(() => (window as unknown as Browser).refused);

test('it stays on with the pictures, and is let go with the player', async ({ page }) => {
  await picture.is('off');
  await picture.open();
  await expect(picture.told('Why')).toHaveText('Off');
  expect(await locks(page)).toEqual([]);
  await picture.is('on');
  await picture.moves();
  await expect.poll(() => locks(page)).toEqual([true]);
  // One is enough, however long it goes on.
  await page.waitForTimeout(1500);
  expect(await locks(page)).toEqual([true]);
  await page.getByRole('button', { name: 'THERE' }).click();
  await expect.poll(() => locks(page)).toEqual([false]);
  await page.waitForTimeout(1000);
  expect(await locks(page)).toEqual([false]);
});

test('it is asked for again when the page is seen again', async ({ page }) => {
  await picture.open();
  await expect.poll(() => locks(page)).toEqual([true]);
  await set(page, { unseen: true });
  await expect.poll(() => locks(page)).toEqual([false]);
  await page.waitForTimeout(1000);
  expect(await locks(page)).toEqual([false]);
  await set(page, { unseen: false });
  await expect.poll(() => locks(page)).toEqual([false, true]);
  // The browser may take it at any time.
  await page.evaluate(() => (window as unknown as Browser).locks[1].release());
  await expect.poll(() => locks(page)).toEqual([false, false, true]);
});

test('a moment without a picture does not turn it off, and a minute does', async ({ page }) => {
  await picture.open();
  await expect.poll(() => locks(page)).toEqual([true]);
  await picture.is('off');
  await expect(picture.told('Why')).toHaveText('Off');
  await page.waitForTimeout(1500);
  expect(await locks(page)).toEqual([true]);
  await set(page, { later: 60_000 });
  await expect.poll(() => locks(page)).toEqual([false]);
  await picture.is('on');
  await expect.poll(() => locks(page)).toEqual([false, true]);
});

test('a browser that refuses is left alone for a minute', async ({ page }) => {
  await page.addInitScript(() => Object.assign(window, { refuses: true }));
  await picture.open();
  await picture.moves();
  await expect.poll(() => refused(page)).toBe(1);
  await page.waitForTimeout(1500);
  expect(await refused(page)).toBe(1);
  await set(page, { refuses: false, later: 60_000 });
  await expect.poll(() => locks(page)).toEqual([true]);
  await picture.moves();
});

test('a browser that has no such thing shows the picture as before', async ({ page }) => {
  await page.addInitScript(() => Object.defineProperty(navigator, 'wakeLock', { value: undefined }));
  await picture.open();
  await picture.moves();
});

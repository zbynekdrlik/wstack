// What a page knows when it cannot show a live picture.
import { expect, test } from '@playwright/test';
import { Picture, listen } from './view-helpers';

// A name that is not this machine's own: only https would make a page there a secure one.
test.use({ launchOptions: { args: ['--host-resolver-rules=MAP pages.test 127.0.0.1'] } });

test('the page has to be secure', async ({ page, baseURL }) => {
  const said = listen(page);
  const sockets: string[] = [];
  page.on('websocket', (ws) => sockets.push(ws.url()));
  await page.goto(`${baseURL!.replace('127.0.0.1', 'pages.test')}/view/?of=any`);
  await expect(page.getByLabel('Why')).toHaveText('NotSecure');
  await page.waitForTimeout(1000);
  expect(sockets, 'nobody has to encode for it').toEqual([]);
  expect(said).toEqual([]);
});

test('a browser without WebCodecs is told apart', async ({ page }) => {
  const said = listen(page);
  await page.addInitScript(() => Reflect.deleteProperty(window, 'VideoDecoder'));
  await page.goto('/view/?of=any');
  await expect(page.getByLabel('Why')).toHaveText('NoDecoder');
  expect(said).toEqual([]);
});

test('a browser that cannot decode this stream says so', async ({ page }, info) => {
  const said = listen(page);
  await page.addInitScript(() => {
    window.VideoDecoder.isConfigSupported = async (config) => ({ supported: false, config });
  });
  const picture = new Picture(page, info);
  await picture.is('play');
  await picture.open();
  await expect(picture.told('Why')).toHaveText('NotThisCodec');
  await expect(picture.told('Decoder')).toHaveText('None');
  await picture.is('kill');
  expect(said).toEqual([]);
});

test('a browser that promises this stream and has no decoder says so', async ({ page }, info) => {
  const said = listen(page);
  await page.addInitScript(() => {
    const Real = window.VideoDecoder;
    const seen = Object.assign(window, { decoders: 0 });
    window.VideoDecoder = class extends Real {
      private readonly tell: WebCodecsErrorCallback;
      constructor(init: VideoDecoderInit) {
        super(init);
        this.tell = init.error;
        seen.decoders++;
      }
      static async isConfigSupported(config: VideoDecoderConfig) {
        return { supported: true, config };
      }
      decode(chunk: EncodedVideoChunk) {
        if ('isMended' in window) return super.decode(chunk);
        this.close();
        // Not from inside this call, as a browser does it.
        queueMicrotask(() => this.tell(new DOMException('Decode error', 'EncodingError')));
      }
    };
  });
  const picture = new Picture(page, info);
  await picture.is('play');
  await picture.open();
  await expect(picture.told('Why')).toHaveText('NotThisCodec');
  await expect(picture.told('Decoder')).toHaveText('None');
  const decoders = () => page.evaluate(() => (window as unknown as { decoders: number }).decoders);
  const tried = await decoders();
  await page.waitForTimeout(3000);
  expect(await decoders()).toBe(tried);
  // Now and then it is tried again, and what the page says stays.
  const words = await page.evaluateHandle(() => {
    const why = document.querySelector('[aria-label=Why]')!;
    const words: string[] = [];
    new MutationObserver(() => words.push(why.textContent!)).observe(why, {
      childList: true,
      characterData: true,
      subtree: true,
    });
    return words;
  });
  await expect.poll(decoders).toBe(tried + 1);
  await page.waitForTimeout(1000);
  expect(await decoders()).toBe(tried + 1);
  expect(await words.jsonValue()).toEqual([]);
  // What failed so far may have been the graphics card's driver, which started anew.
  await page.evaluate(() => Object.assign(window, { isMended: true }));
  await picture.moves();
  await picture.is('kill');
  expect(said).toEqual([]);
});

for (const [of, why, words] of [
  ['locked', 'NotLoggedIn', /401|Authentication failed/],
  ['nothing', 'NotThere', /404/],
] as const) {
  test(`a server that says ${why} is told apart`, async ({ page }) => {
    const said = listen(page);
    await page.goto(`/view/?of=${of}`);
    await expect(page.getByLabel('Why')).toHaveText(why);
    // The browser itself writes down what was refused, and nothing else may be there.
    expect(said.length).toBeGreaterThan(0);
    for (const line of said) expect(line).toMatch(words);
  });
}

test('a server that is gone is told apart, and found again', async ({ page }, info) => {
  const picture = new Picture(page, info);
  await picture.is('pages');
  await picture.open();
  await expect(picture.told('Why')).toHaveText('NoProgram');
  await page.context().setOffline(true);
  await picture.is('end');
  await expect(picture.told('Why')).toHaveText('NoServer');
  await page.context().setOffline(false);
  await expect(picture.told('Why')).toHaveText('NoProgram', { timeout: 15_000 });
});

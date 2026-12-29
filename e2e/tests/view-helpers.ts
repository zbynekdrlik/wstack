import { type Page, type TestInfo, expect } from '@playwright/test';

/** What the browser writes into its console, for a test to look at in the end. */
export function listen(page: Page): string[] {
  const said: string[] = [];
  page.on('pageerror', (error) => said.push(String(error)));
  page.on('console', (message) => {
    if (['error', 'warning'].includes(message.type())) said.push(message.text());
  });
  return said;
}

/** This test's own picture on the server (pages/serve/src/picture.rs). */
export class Picture {
  readonly name: string;
  constructor(
    readonly page: Page,
    test: TestInfo,
  ) {
    this.name = `${test.testId}-${test.repeatEachIndex}-${test.retry}`;
  }

  /** Says what becomes of it; gives how many pages watch. */
  async is(what: 'play' | 'kill' | 'on' | 'off' | 'end' | 'mute' | 'pages'): Promise<number> {
    const answer = await this.page.request.get(`/picture/${this.name}/${what}`);
    expect(answer.ok()).toBe(true);
    return Number(await answer.text());
  }

  async open(more = ''): Promise<void> {
    await this.page.goto(`/view/?of=${this.name}${more}`);
  }

  told(what: string) {
    return this.page.getByLabel(what, { exact: true });
  }

  /**
   * The canvas shows several of the film's numbers before its next key picture could come. Each is
   * 32 squares, white for 1 (examples/card/pattern.rs of wstack-view).
   */
  async moves(): Promise<void> {
    // Again and again, because a decoder that starts on a busy machine has to work off some first.
    await expect(() => this.movesNow()).toPass({ timeout: 25_000 });
  }

  private async movesNow(): Promise<void> {
    await expect(this.told('Why')).toHaveText('');
    const numbers = await this.told('Picture').evaluate(async (canvas: HTMLCanvasElement) => {
      // From a copy: Chrome warns when the page's own canvas is read often.
      const options = { willReadFrequently: true };
      const copy = new OffscreenCanvas(32 * 24, 1).getContext('2d', options)!;
      const seen = new Set<number>();
      const end = performance.now() + 2000;
      while (performance.now() < end && seen.size < 8) {
        await new Promise(requestAnimationFrame);
        copy.drawImage(canvas, -48, -196);
        const row = copy.getImageData(0, 0, 32 * 24, 1).data;
        let number = 0;
        for (let bit = 0; bit < 32; bit++) {
          number = number * 2 + (row[(bit * 24 + 12) * 4] > 127 ? 1 : 0);
        }
        seen.add(number);
      }
      return [...seen];
    });
    expect(numbers.length, String(numbers)).toBeGreaterThan(3);
    // The film's 90 pictures follow each other, so a wrongly read number would stand out.
    expect(Math.max(...numbers) - Math.min(...numbers)).toBeLessThan(90);
  }

  async lost(): Promise<number> {
    return Number(await this.told('Lost').innerText());
  }
}

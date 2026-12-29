import { expect, test } from '@playwright/test';

// A page that a server writes, without a program.
for (const [path, ground, link] of [
  ['/plain', 'rgb(9, 9, 19)', 'rgb(133, 213, 205)'],
  ['/plain/blue', 'rgb(8, 16, 31)', 'rgb(153, 199, 255)'],
]) {
  test(`${path} wears its theme, and its own rules are above ours`, async ({ page }) => {
    const said: string[] = [];
    page.on('pageerror', (error) => said.push(String(error)));
    page.on('console', (message) => {
      if (['error', 'warning'].includes(message.type())) said.push(message.text());
    });
    await page.goto(path);
    const body = page.locator('body');
    await expect(body).toHaveCSS('background-color', ground);
    await expect(body).toHaveCSS('font-family', /^Inter/);
    await expect(body).toHaveCSS('margin', '24px');
    await expect(page.getByRole('link', { name: 'The controls' })).toHaveCSS('color', link);
    expect(said).toEqual([]);
  });
}

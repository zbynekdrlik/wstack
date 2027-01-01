import { expect, test } from '@playwright/test';

test('an iPhone has to have the page on its home screen first', async ({ page }) => {
  // So it is there, and the browser of the tests has it.
  await page.addInitScript(() => Reflect.deleteProperty(window, 'PushManager'));
  await page.goto('/push/');
  await expect(page.getByRole('button', { name: 'Notifications' })).toHaveText('cannot: Install');
});

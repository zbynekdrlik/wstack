// Notifications. No browser here can reach the service of its maker, so the tests give the page a
// service of their own, and the worker its messages over the browser's own tools.
import { type BrowserContext, type Page, type Worker, expect, test as base } from '@playwright/test';

const test = base.extend<{ console: void }>({
  console: [
    async ({ page }, use) => {
      const said: string[] = [];
      page.on('console', (m) => ['error', 'warning'].includes(m.type()) && said.push(m.text()));
      page.on('pageerror', (e) => said.push(e.message));
      await use();
      expect(said.filter((text) => !text.includes('(Service Unavailable)'))).toEqual([]);
    },
    { auto: true },
  ],
});

const bell = (page: Page) => page.getByRole('button', { name: 'Notifications' });
const trouble = (page: Page) => page.getByLabel('Trouble');
const ask = async (page: Page, what: string, endpoint: string) =>
  page.request.post(what, { headers: { 'content-type': 'application/json' }, data: JSON.stringify(endpoint) });
const has = async (page: Page, endpoint: string) => (await ask(page, '/push-has', endpoint)).json();

/** What the service of a browser does. It lasts over a new opening, as a real one. */
async function service(page: Page) {
  await page.addInitScript(() => {
    const real = PushManager.prototype;
    const made = (endpoint: string, key: number[]) => ({
      endpoint,
      options: { applicationServerKey: new Uint8Array(key).buffer },
      toJSON: () => ({
        endpoint,
        expirationTime: null,
        keys: {
          p256dh: 'BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4',
          auth: 'BTBZMqHH6r4Tts7J_aSIgg',
        },
      }),
      unsubscribe: async () => {
        if (localStorage.stuck) throw new DOMException('it does not want to', 'AbortError');
        delete localStorage.service;
        return true;
      },
    });
    real.getSubscription = async () => {
      const kept = localStorage.service;
      if (!kept) return null;
      const { endpoint, key } = JSON.parse(kept);
      return made(endpoint, key) as unknown as PushSubscription;
    };
    real.subscribe = async (options) => {
      if (localStorage.broken) throw new DOMException('push service error', 'AbortError');
      if (!options?.userVisibleOnly) throw new DOMException('not silent', 'NotAllowedError');
      const key = [...new Uint8Array(options.applicationServerKey as ArrayBuffer)];
      const endpoint = `https://fcm.googleapis.com/fcm/send/${crypto.randomUUID()}`;
      // The browser makes it, whether the page is still there or not.
      if (localStorage.slow) await new Promise((resolve) => addEventListener('made', resolve, { once: true }));
      localStorage.service = JSON.stringify({ endpoint, key });
      return made(endpoint, key) as unknown as PushSubscription;
    };
  });
}

const endpoint = (page: Page) =>
  page.evaluate(() => (localStorage.service ? JSON.parse(localStorage.service).endpoint : null));
const put = (page: Page, name: string, value: string | null) =>
  page.evaluate(
    ([name, value]) => (value === null ? localStorage.removeItem(name!) : localStorage.setItem(name!, value)),
    [name, value],
  );

test.describe('the switch', () => {
  test('turns this device on and off, and the server knows it', async ({ page, context }) => {
    await context.grantPermissions(['notifications']);
    await service(page);
    await page.goto('/push/');
    await expect(bell(page)).toHaveText('Off');
    await bell(page).click();
    await expect(bell(page)).toHaveText('On');
    const on = await endpoint(page);
    expect(await has(page, on)).toBe(true);

    // At each opening it is told again: the server may have lost it.
    expect((await ask(page, '/push-forget', on)).ok()).toBe(true);
    await page.reload();
    await expect(bell(page)).toHaveText('On');
    expect(await has(page, on)).toBe(true);

    await bell(page).click();
    await expect(bell(page)).toHaveText('Off');
    expect(await has(page, on)).toBe(false);
    expect(await endpoint(page)).toBeNull();
    await page.reload();
    await expect(bell(page)).toHaveText('Off');
    await expect(trouble(page)).toBeEmpty();
  });

  test('comes back when the browser lost it, or the server has another key', async ({ page, context }) => {
    await context.grantPermissions(['notifications']);
    await service(page);
    await page.goto('/push/');
    await bell(page).click();
    await expect(bell(page)).toHaveText('On');
    await put(page, 'service', null);
    await page.reload();
    await expect(bell(page)).toHaveText('On');
    const second = await endpoint(page);
    expect(await has(page, second)).toBe(true);

    await put(page, 'service', JSON.stringify({ endpoint: second, key: [4, 1, 2] }));
    await page.reload();
    await expect(bell(page)).toHaveText('On');
    const third = await endpoint(page);
    expect(third).not.toBe(second);
    expect(await has(page, third)).toBe(true);
  });

  test('says who did not do it, and can be pressed again', async ({ page, context }) => {
    await context.grantPermissions(['notifications']);
    await service(page);
    await page.goto('/push/');
    await expect(bell(page)).toHaveText('Off');
    await put(page, 'broken', 'yes');
    await bell(page).click();
    await expect(trouble(page)).toHaveText('Browser');
    await expect(bell(page)).toHaveText('Off');
    await put(page, 'broken', null);

    // A server that did not take it: then it is not on in the browser either.
    await page.route('/push-keep', (route) => route.fulfill({ status: 503 }));
    await bell(page).click();
    await expect(trouble(page)).toHaveText('Server');
    await expect(bell(page)).toHaveText('Off');
    expect(await endpoint(page)).toBeNull();
    await page.unroute('/push-keep');

    await page.route('/push-key', (route) => route.fulfill({ status: 503 }));
    await bell(page).click();
    await expect(trouble(page)).toHaveText('Server');
    await expect(bell(page)).toHaveText('Off');
    await page.unroute('/push-key');

    await bell(page).click();
    await expect(bell(page)).toHaveText('On');
    await expect(trouble(page)).toBeEmpty();

    // It is still on, so it must not say that it is off.
    await put(page, 'stuck', 'yes');
    await bell(page).click();
    await expect(trouble(page)).toHaveText('Browser');
    await expect(bell(page)).toHaveText('On');

    // On, and the server is away: nobody has to do anything for that.
    await page.route('/push-key', (route) => route.fulfill({ status: 503 }));
    await page.reload();
    await expect(bell(page)).toHaveText('On');
    await expect(trouble(page)).toHaveText('Server');
  });

  test('leaving holds, whatever was still on its way', async ({ page, context }) => {
    await context.grantPermissions(['notifications']);
    await service(page);
    await page.goto('/push/');
    const leave = page.getByRole('button', { name: 'LEAVE' });
    /** Holds the next request there until it is let go. */
    const hold = async (what: string) => {
      let go = () => {};
      const until = new Promise<void>((resolve) => (go = resolve));
      const came = new Promise<void>((resolve) =>
        page.route(what, async (route) => {
          resolve();
          await until;
          await route.continue();
          await page.unroute(what);
        }),
      );
      return { go, came };
    };
    const isOff = async () => {
      // Long enough for what was held to do its harm.
      await page.waitForTimeout(500);
      await expect(bell(page)).toHaveText('Off');
      expect(await endpoint(page)).toBeNull();
      expect(await page.evaluate(() => localStorage.getItem('wstack-push'))).toBeNull();
    };

    // While a press waits for the key, and while the server is told.
    for (const what of ['/push-key', '/push-keep']) {
      const held = await hold(what);
      await bell(page).click();
      await held.came;
      await leave.click();
      await expect(bell(page)).toHaveText('Off');
      held.go();
      await isOff();
    }
    // While an opening does.
    for (const what of ['/push-key', '/push-keep']) {
      await bell(page).click();
      await expect(bell(page)).toHaveText('On');
      const on = await endpoint(page);
      const held = await hold(what);
      await page.reload();
      await held.came;
      await leave.click();
      await expect(bell(page)).toHaveText('Off');
      held.go();
      await isOff();
      await expect.poll(() => has(page, on)).toBe(false);
    }
    // While the browser asks the person.
    await page.evaluate(() => {
      const asked = new Promise<NotificationPermission>((resolve) =>
        addEventListener('allow', () => resolve('granted'), { once: true }),
      );
      Notification.requestPermission = () => asked;
    });
    await bell(page).click();
    await leave.click();
    await expect(bell(page)).toHaveText('Off');
    await page.evaluate(() => dispatchEvent(new Event('allow')));
    await isOff();
    // And what is pressed after it counts.
    await bell(page).click();
    await expect(bell(page)).toHaveText('On');
  });

  test('who has left is off at once, and what was before it cannot undo what comes after', async ({ page, context }) => {
    await context.grantPermissions(['notifications']);
    await service(page);
    await page.goto('/push/');
    const leave = page.getByRole('button', { name: 'LEAVE' });
    // The browser is just making it: an application that loads anew after leaving would keep it.
    await put(page, 'slow', 'yes');
    await bell(page).click();
    await page.waitForTimeout(300);
    await leave.click();
    await page.waitForTimeout(300);
    await expect(bell(page)).toHaveText('Changing');
    const after = await page.evaluate(async () => {
      dispatchEvent(new Event('made'));
      const bell = document.querySelector('[aria-label=Notifications]')!;
      while (bell.textContent !== 'Off') await new Promise((resolve) => setTimeout(resolve));
      return localStorage.service ?? 'none';
    });
    expect(after).toBe('none');
    await put(page, 'slow', null);

    // The first press still waits for the server when the second one has come through.
    await page.route('/push-keep', () => {}, { times: 1 });
    await bell(page).click();
    await page.waitForTimeout(300);
    await leave.click();
    await expect(bell(page)).toHaveText('Off');
    await bell(page).click();
    await expect(bell(page)).toHaveText('On');
    const on = await endpoint(page);
    await page.waitForTimeout(10_500);
    await expect(bell(page)).toHaveText('On');
    expect(await endpoint(page)).toBe(on);
    expect(await has(page, on)).toBe(true);
  });

  test('a server that never answers holds nobody', async ({ page, context }) => {
    await context.grantPermissions(['notifications']);
    await service(page);
    await page.goto('/push/');
    await bell(page).click();
    await expect(bell(page)).toHaveText('On');
    await page.route('/push-forget', () => {});
    await bell(page).click();
    await expect(bell(page)).toHaveText('Changing');
    await expect(bell(page)).toHaveText('Off', { timeout: 15_000 });
    await page.route('/push-key', () => {});
    await bell(page).click();
    await expect(trouble(page)).toHaveText('Server', { timeout: 15_000 });
    await expect(bell(page)).toHaveText('Off');
  });

  test('asks nobody at an opening when the permission was taken back', async ({ page, context }) => {
    await context.grantPermissions(['notifications']);
    await service(page);
    await page.goto('/push/');
    await bell(page).click();
    await expect(bell(page)).toHaveText('On');
    await put(page, 'service', null);
    await page.addInitScript(() => {
      Object.defineProperty(Notification, 'permission', { get: () => 'default' });
    });
    await page.reload();
    await expect(bell(page)).toHaveText('Off');
    await expect(trouble(page)).toBeEmpty();
    expect(await endpoint(page)).toBeNull();
  });

  test('can be pressed again when the worker did not come', async ({ page, context }) => {
    await context.grantPermissions(['notifications']);
    await service(page);
    await page.addInitScript(() => {
      const real = ServiceWorkerContainer.prototype.register;
      let n = 0;
      ServiceWorkerContainer.prototype.register = function (...how) {
        return n++ ? real.apply(this, how) : Promise.reject(new TypeError('503'));
      };
    });
    await page.goto('/push/');
    await expect(bell(page)).toHaveText('Off');
    await expect(trouble(page)).toHaveText('Browser');
    await bell(page).click();
    await expect(bell(page)).toHaveText('On');
    await expect(trouble(page)).toBeEmpty();
  });

  test('says that the browser was told to refuse', async ({ page }) => {
    await page.addInitScript(() => {
      Object.defineProperty(Notification, 'permission', { get: () => 'denied' });
    });
    await page.goto('/push/');
    await expect(bell(page)).toHaveText('cannot: Refused');
  });

  test('can be asked again when the question was closed', async ({ page }) => {
    await page.addInitScript(() => {
      Object.defineProperty(Notification, 'permission', { get: () => 'default' });
      Notification.requestPermission = async () => 'default';
    });
    await page.goto('/push/');
    await expect(bell(page)).toHaveText('Off');
    await bell(page).click();
    await expect(bell(page)).toHaveText('Off');
    await expect(trouble(page)).toBeEmpty();
  });

  test('says that a browser without them cannot', async ({ page }) => {
    await page.addInitScript(() => Reflect.deleteProperty(window, 'PushManager'));
    await page.goto('/push/');
    await expect(bell(page)).toHaveText('cannot: Unable');
  });

  test('lets Android ask whether to install the page, also when it offered that early', async ({ page }) => {
    const offer = () => {
      const event = new Event('beforeinstallprompt', { cancelable: true });
      Object.assign(event, { prompt: () => (document.title = 'asked') });
      dispatchEvent(event);
      return event.defaultPrevented;
    };
    const install = page.getByRole('button', { name: 'INSTALL' });
    await page.addInitScript(`document.addEventListener('DOMContentLoaded', ${offer}, { once: true })`);
    await page.goto('/push/');
    await install.click();
    await expect(page).toHaveTitle('asked');
    await expect(install).toBeHidden();
    expect(await page.evaluate(offer)).toBe(true);
    await expect(install).toBeVisible();
    await page.evaluate(() => dispatchEvent(new Event('appinstalled')));
    await expect(install).toBeHidden();
  });
});

test.describe('the worker', () => {
  /** The page with its worker, and a way to send it a message. */
  async function open(page: Page, context: BrowserContext) {
    await context.grantPermissions(['notifications']);
    const tools = await context.newCDPSession(page);
    const registered = new Promise<string>((resolve) =>
      tools.on('ServiceWorker.workerRegistrationUpdated', ({ registrations }) => {
        const own = registrations.find((one) => one.scopeURL.endsWith('/push/'));
        if (own) resolve(own.registrationId);
      }),
    );
    await tools.send('ServiceWorker.enable');
    await page.goto('/push/');
    await expect(bell(page)).toHaveText('Off');
    const registrationId = await registered;
    const origin = new URL(page.url()).origin;
    const send = async (data: string) =>
      tools.send('ServiceWorker.deliverPushMessage', { origin, registrationId, data });
    const worker = context.serviceWorkers()[0] ?? (await context.waitForEvent('serviceworker'));
    return { send, worker };
  }

  /** What the worker gave the browser to show. To ask for the list at once would take away what is not in it yet. */
  const shown = (worker: Worker) => worker.evaluate(() => (globalThis as any).shown as unknown[]);

  test('shows what was sent, and something when it cannot be read', async ({ page, context }) => {
    const { send, worker } = await open(page, context);
    await worker.evaluate(() => {
      const self = globalThis as any;
      self.shown = [];
      const real = self.registration.showNotification;
      self.registration.showNotification = async function (title: string, how: any) {
        await real.call(this, title, how);
        const { body, tag, renotify, icon, requireInteraction, data } = how;
        self.shown.push([title, body, tag, renotify, icon, requireInteraction, data.open]);
      };
    });
    const icon = '/push/icon.png';
    await send(JSON.stringify({ title: 'A clip', text: 'Look', tag: 'one', stays: true, open: '/push/#/7' }));
    await expect.poll(() => shown(worker)).toEqual([['A clip', 'Look', 'one', true, icon, true, '/push/#/7']]);
    for (const [n, unread] of ['not json', 'null', '{}'].entries()) {
      await send(unread);
      await expect.poll(async () => (await shown(worker)).length).toBe(n + 2);
      expect((await shown(worker)).at(-1)).toEqual(['Example', '', undefined, false, icon, false, undefined]);
    }
  });

  /** A press, without the person that the browser wants for bringing a window forward. */
  const press = (worker: Worker, open?: string) =>
    worker.evaluate(async (open) => {
      const self = globalThis as any;
      const did: string[] = [];
      self.WindowClient.prototype.focus = async function () {
        did.push('forward');
        return this;
      };
      self.clients.openWindow = async (address: string) => void did.push(new URL(address).href);
      const waits: Promise<unknown>[] = [];
      const event = Object.assign(new Event('notificationclick'), {
        notification: { close: () => {}, data: { open } },
        waitUntil: (what: Promise<unknown>) => waits.push(what),
      });
      self.dispatchEvent(event);
      await Promise.all(waits);
      return did;
    }, open);

  test('a press brings the page forward and leads it to the address', async ({ page, context }) => {
    const { worker } = await open(page, context);
    const origin = new URL(page.url()).origin;
    await page.evaluate(() => (document.title = 'the same page'));
    expect(await press(worker)).toEqual(['forward']);
    await expect(page).toHaveURL('/push/');
    expect(await press(worker, '/push/#/clip-7')).toEqual(['forward']);
    await expect(page).toHaveURL('/push/#/clip-7');
    // What stands after # does not load it again.
    await expect(page).toHaveTitle('the same page');
    // The browser tells a worker only where a page was opened, and the person has moved on.
    await page.reload();
    await expect(bell(page)).toHaveText('Off');
    await page.evaluate(() => (document.title = 'the same page'));
    await page.evaluate(() => void (location.hash = '/clip-9'));
    await expect(page).toHaveURL('/push/#/clip-9');
    expect(await press(worker, '/push/#/clip-7')).toEqual(['forward']);
    await expect(page).toHaveURL('/push/#/clip-7');
    await expect(page).toHaveTitle('the same page');

    await page.goto('/look/');
    for (const [open, opened] of [
      ['/push/#/clip-8', '/push/#/clip-8'],
      ['/push/?a=1', '/push/?a=1'],
      ['https://example.org/', '/push/'],
      ['//example.org/', '/push/'],
      ['/\\example.org/', '/push/'],
      ['javascript:alert(1)', '/push/'],
    ]) {
      // The open one is of another part of the site, which this worker cannot lead.
      expect(await press(worker, open), open).toEqual([origin + opened]);
    }
  });
});

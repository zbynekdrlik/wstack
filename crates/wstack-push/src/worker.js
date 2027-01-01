// The part of a service worker that shows notifications: wstack-push.
'use strict';
(() => {
  const own = () => self.wstackPush ?? {};

  // Only an address of this page is ever opened, whatever the message says.
  const address = (open) => {
    const start = new URL(own().start ?? '/', self.location.origin);
    try {
      const wanted = new URL(open ?? start, start);
      if (wanted.origin === self.location.origin) return wanted.href;
    } catch {}
    return start.href;
  };

  // A new worker works at once, and for the pages that are open already.
  self.addEventListener('install', () => self.skipWaiting());
  self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()));

  // A browser takes the permission away from a page that gets a message and shows nothing.
  self.addEventListener('push', (event) => {
    let note;
    try {
      note = event.data?.json();
    } catch {}
    note ??= {};
    const tag = note.tag || undefined;
    event.waitUntil(
      self.registration.showNotification(note.title || own().name || self.location.hostname, {
        body: note.text ?? '',
        icon: own().icon,
        badge: own().badge ?? own().icon,
        data: { open: note.open },
        tag,
        // One that takes the place of another is heard too.
        renotify: tag !== undefined,
        requireInteraction: note.stays === true,
        vibrate: note.shakes,
      }),
    );
  });

  const show = async (open) => {
    const wanted = address(open);
    if (!open) {
      const [any] = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
      if (any) return any.focus();
    }
    // Only a page that this worker controls can be led elsewhere. It comes forward first: the
    // browser allows that for a moment after the press. It is led there in any case, because its
    // `url` is where it was opened, and not where the person has gone since.
    const [page] = await self.clients.matchAll({ type: 'window' });
    if (!page) return self.clients.openWindow(wanted);
    await page.focus();
    return page.navigate(wanted);
  };

  self.addEventListener('notificationclick', (event) => {
    event.notification.close();
    event.waitUntil(show(event.notification.data?.open));
  });
})();

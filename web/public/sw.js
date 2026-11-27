// Shows the notice a finished research reply sends, and opens its chat when tapped.
// It caches nothing: the app is always loaded from the network.

self.addEventListener("push", (event) => {
  let data = {};
  try {
    data = event.data ? event.data.json() : {};
  } catch {}
  event.waitUntil(
    self.registration.showNotification(data.title || "Dino Web", {
      body: data.body || "",
      icon: "/icon-192-v2.png",
      badge: "/icon-192-v2.png",
      data: { url: data.url || "/" },
      tag: data.url || "dancho",
    }),
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const url = new URL(event.notification.data?.url || "/", self.location.origin).href;
  event.waitUntil(
    self.clients.matchAll({ type: "window", includeUncontrolled: true }).then((open) => {
      const same = open.find((c) => new URL(c.url).origin === self.location.origin);
      if (same) return same.navigate(url).then((c) => (c || same).focus());
      return self.clients.openWindow(url);
    }),
  );
});

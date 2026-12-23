import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { chromium } from "playwright";

const origin = new URL(process.env.CAMPFIRE_SOLID_TEST_URL || "http://127.0.0.1:3034");
if (!["localhost", "127.0.0.1", "[::1]"].includes(origin.hostname)) {
  throw new Error("Run the Solid smoke test against an isolated loopback fixture");
}
const accounts = ["ADMIN", "GUEST"].map(role => {
  const email = process.env[`CAMPFIRE_SOLID_TEST_${role}_EMAIL`];
  const password = process.env[`CAMPFIRE_SOLID_TEST_${role}_PASSWORD`];
  if (!email || !password) throw new Error(`Missing the test email or password for ${role}`);
  return { email, password };
});

async function signIn(page, account) {
  await page.locator("input[name=email_address]").fill(account.email);
  const password = page.locator("input[name=password]");
  await password.fill(account.password);
  await page.getByRole("button", { name: "Show password", exact: true }).click();
  assert.equal(await password.getAttribute("type"), "text");
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await page.getByRole("log", { name: "Messages" }).waitFor();
}

const browser = await chromium.launch();
try {
  const pages = await Promise.all(accounts.map(() => browser.newPage({ locale: "en-GB" })));
  const [admin, guest] = pages;
  for (const [index, page] of pages.entries()) {
    page.setDefaultTimeout(10_000);
    await page.goto(origin.href);
    await signIn(page, accounts[index]);
  }

  const text = `Campfire smoke ${randomUUID()}`;
  // lose the acknowledgement after persistence, then retry the unchanged draft
  const creation = /\/api\/v1\/rooms\/\d+\/messages$/;
  const loseReply = async route => {
    if (route.request().method() !== "POST") return route.continue();
    const saved = await route.fetch();
    assert.equal(saved.status(), 201);
    await route.abort();
  };
  await admin.route(creation, loseReply);
  await admin.getByRole("textbox", { name: "Message", exact: true }).fill(text);
  await admin.getByRole("button", { name: "Send", exact: true }).click();
  await admin.getByText("Could not complete the request. Try again.").waitFor();
  await admin.unroute(creation, loseReply);
  const retry = admin.waitForResponse(response => creation.test(response.url()) && response.request().method() === "POST");
  await admin.getByRole("button", { name: "Send", exact: true }).click();
  assert.equal((await retry).status(), 200);
  const post = admin.locator("article").filter({ hasText: text });
  await post.waitFor();
  const received = guest.locator("article").filter({ hasText: text });
  await received.waitFor();
  assert.equal(await post.locator(".edited").count(), 0);
  assert.equal(await received.locator(".edited").count(), 0);
  await post.hover();
  await post.getByRole("button", { name: "Message actions" }).click();
  await admin.getByLabel("Add a boost").fill("👍");
  await admin.getByRole("button", { name: "Add", exact: true }).click();
  await received.locator(".boosts").getByText("👍").waitFor();
  assert.equal(await received.locator(".edited").count(), 0);

  await admin.getByRole("button", { name: "Search messages" }).click();
  await admin.getByRole("textbox", { name: "Search all rooms" }).fill(text);
  await admin.getByRole("button", { name: "Search", exact: true }).click();
  const result = admin.locator(".search-result").filter({ hasText: text });
  await result.waitFor();
  await result.click();
  await admin.waitForURL(/#message-[0-9]+$/);
  await post.waitFor();
  await post.hover();
  await post.getByRole("button", { name: "Message actions" }).click();
  const actions = admin.getByRole("dialog", { name: "Message actions" });
  const deleteMessage = actions.getByRole("button", { name: "Delete message", exact: true });
  const confirmation = actions.getByRole("form", { name: "Delete this message?" });
  const cancel = confirmation.getByRole("button", { name: "Cancel", exact: true });
  const deleteRequests = [];
  admin.on("request", request => {
    if (request.method() === "DELETE") deleteRequests.push(request.url());
  });
  await deleteMessage.click();
  await confirmation.waitFor();
  assert.equal(await cancel.evaluate(button => button === document.activeElement), true);
  await cancel.click();
  await confirmation.waitFor({ state: "hidden" });
  assert.equal(await deleteMessage.evaluate(button => button === document.activeElement), true);
  assert.equal(await received.isVisible(), true);
  await deleteMessage.click();
  await confirmation.waitFor();
  await actions.getByRole("button", { name: "Close", exact: true }).click();
  await actions.waitFor({ state: "hidden" });
  await post.hover();
  await post.getByRole("button", { name: "Message actions" }).click();
  await deleteMessage.waitFor();
  await confirmation.waitFor({ state: "hidden" });
  assert.deepEqual(deleteRequests, []);
  await deleteMessage.click();

  // pause a deep link after fetching the message but before subscribing to the room
  const reader = await browser.newPage({ locale: "en-GB", storageState: await guest.context().storageState() });
  reader.setDefaultTimeout(10_000);
  const loaded = Promise.withResolvers();
  const resume = Promise.withResolvers();
  await reader.route(/\/api\/v1\/rooms\/\d+\/messages\?around=\d+$/, async route => {
    const response = await route.fetch();
    loaded.resolve(await response.json());
    await resume.promise;
    await route.fulfill({ response });
  }, { times: 1 });
  await reader.goto(admin.url());
  const timeout = setTimeout(() => loaded.reject(new Error("Missing initial message page")), 10_000);
  const snapshot = await loaded.promise.finally(() => clearTimeout(timeout));
  assert.ok(snapshot.messages.some(message => message.body.plain_text.includes(text)));
  await confirmation.getByRole("button", { name: "Delete", exact: true }).click();
  await received.waitFor({ state: "hidden" });
  const refreshed = reader.waitForResponse(/\/api\/v1\/rooms\/\d+\/messages$/);
  resume.resolve();
  await refreshed;
  await reader.getByRole("log", { name: "Messages" }).waitFor();
  await reader.locator("article").filter({ hasText: text }).waitFor({ state: "hidden" });
  // opening the same link after deletion should still load a usable room
  const latest = reader.waitForResponse(/\/api\/v1\/rooms\/\d+\/messages$/);
  await reader.reload();
  assert.equal((await latest).status(), 200);
  await reader.getByRole("log", { name: "Messages" }).waitFor();

  await reader.close();

  const history = await browser.newPage({ locale: "en-GB", storageState: await admin.context().storageState() });
  history.setDefaultTimeout(10_000);
  // delay the first subscription refresh until the reader has loaded an older page
  const refreshing = Promise.withResolvers();
  const releaseRefresh = Promise.withResolvers();
  const ownMessage = snapshot.messages.find(message => message.body.plain_text.includes(text));
  const row = (id, label) => ({ ...ownMessage, id, body: { plain_text: label, html: "" } });
  const rows = (start, count = 40) => Array.from({ length: count }, (_, index) => {
    const id = start + index;
    const labels = { 2: "Removable cursor", 41: "Earlier page", 55: "Deleted message" };
    return row(id, labels[id] ?? `Message ${id}`);
  });
  let fetches = 0;
  await history.route(/\/api\/v1\/rooms\/\d+\/messages(?:\?before=\d+)?$/, async route => {
    const cursor = Number(new URL(route.request().url()).searchParams.get("before"));
    if (cursor === 2) return route.fulfill({ status: 404 });
    if (cursor === 3) return route.fulfill({ json: { messages: [row(1, "Oldest message")], before: null, after: 1 } });
    if (cursor) {
      // a deletion and two new messages shift the refreshed pages by one row
      const messages = cursor === 83 ? rows(42, 41).filter(item => item.id !== 55) : rows(cursor - 40);
      return route.fulfill({ json: { messages, before: messages[0].id, after: messages.at(-1).id } });
    }
    const first = ++fetches === 1;
    if (!first) {
      refreshing.resolve();
      await releaseRefresh.promise;
    }
    const messages = first ? rows(81) : rows(83);
    await route.fulfill({ json: { messages, before: messages[0].id, after: null } });
  });
  await history.goto(new URL(`/rooms/${ownMessage.room.id}`, origin).href);
  const waiting = setTimeout(() => refreshing.reject(new Error("Missing subscription refresh")), 10_000);
  await refreshing.promise.finally(() => clearTimeout(waiting));
  const earlier = history.getByRole("button", { name: "Earlier messages" });
  await earlier.scrollIntoViewIfNeeded();
  const readingPosition = () => history.getByText("Message 85", { exact: true }).evaluate(row => row.getBoundingClientRect().top);
  const previousTop = await readingPosition();
  await earlier.click();
  await history.getByText("Earlier page").waitFor();
  assert.ok(Math.abs(await readingPosition() - previousTop) < 2, "grouping the first row moved the text");
  await history.getByRole("log").evaluate(log => { log.scrollTop = 320; });
  const visibleTop = () => history.getByText("Message 52", { exact: true }).evaluate(row => row.getBoundingClientRect().top);
  const pinnedTop = await visibleTop();
  releaseRefresh.resolve();
  await history.getByText("Message 122", { exact: true }).waitFor();
  assert.equal(await history.getByText("Earlier page").count(), 1);
  assert.equal(await history.getByText("Deleted message").count(), 0);
  const distance = await history.getByRole("log").evaluate(log => new Promise(resolve => {
    requestAnimationFrame(() => requestAnimationFrame(() => resolve(log.scrollHeight - log.scrollTop - log.clientHeight)));
  }));
  assert.ok(distance > 160, "refresh scrolled the reader back to the latest message");
  assert.ok(Math.abs(await visibleTop() - pinnedTop) < 2, "refresh moved the visible text");
  // removing the oldest loaded row must leave a usable cursor for the next page
  await history.route(/\/api\/v1\/rooms\/\d+\/messages\/2$/, route => {
    assert.equal(route.request().method(), "DELETE");
    return route.fulfill({ status: 204 });
  });
  const boundary = history.locator("article").filter({ hasText: "Removable cursor" });
  await boundary.hover();
  await boundary.getByRole("button", { name: "Message actions" }).click();
  const menu = history.getByRole("dialog", { name: "Message actions" });
  await menu.getByRole("button", { name: "Delete message", exact: true }).click();
  await menu.getByRole("button", { name: "Delete", exact: true }).click();
  await boundary.waitFor({ state: "hidden" });
  await earlier.click();
  await history.getByText("Oldest message").waitFor();
  assert.equal(await earlier.count(), 0);
  await history.close();

  await admin.getByRole("button", { name: "Search messages" }).click();
  await admin.getByRole("button", { name: "Settings", exact: true }).click();
  await admin.getByRole("button", { name: "Sign out", exact: true }).click();
  await signIn(admin, accounts[1]);
  assert.equal(await admin.locator(".search-panel").count(), 0);
  await admin.getByRole("button", { name: "Search messages" }).click();
  assert.equal(await admin.locator(".search-result").count(), 0);

  await admin.setViewportSize({ width: 390, height: 780 });
  await admin.getByRole("button", { name: "Open rooms" }).click();
  assert.equal(await admin.locator("main.chat").evaluate(main => main.inert), true);
  await admin.locator(".nav-close").click();
  assert.equal(await admin.locator("main.chat").evaluate(main => main.inert), false);
  assert.equal(await admin.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  console.log("Solid smoke passed");
} finally {
  await browser.close();
}

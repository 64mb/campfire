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
  await admin.getByRole("textbox", { name: "Message", exact: true }).fill(text);
  await admin.getByRole("button", { name: "Send", exact: true }).click();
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
  await confirmation.getByRole("button", { name: "Delete", exact: true }).click();
  await received.waitFor({ state: "hidden" });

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

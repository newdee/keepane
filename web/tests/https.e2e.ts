// HTTPS by keepane's local CA: a page on plain HTTP (a phone on the LAN;
// here this machine's page told it is not a secure context) offers, in its
// settings, the steps to install the CA, a download of it and its SHA-256
// to compare. The expected fingerprint is worked out here from the CA the
// server serves, never read from the page.
import { createHash } from "node:crypto";
import { expect } from "e2e";
import { test } from "../e2e/fixtures.ts";
import { page, portOf } from "../e2e/keepane.ts";

/** A SHA-256 as `keepane web ca` prints it: `AB:CD:…`. */
const fingerprintOf = (der: Buffer) =>
  createHash("sha256")
    .update(der)
    .digest("hex")
    .toUpperCase()
    .match(/../g)!
    .join(":");

test("a page on plain HTTP offers keepane's CA to install, with its fingerprint", async ({ app, screen, browser }) => {
  const base = app.baseUrl!.replace(/\/$/, "");
  // The CA, as a phone downloads it: no key asked.
  const got = await fetch(`${base}/ca.crt`);
  expect(got.status).toBe(200);
  expect(got.headers.get("content-type")).toBe("application/x-x509-ca-cert");
  const der = Buffer.from(await got.arrayBuffer());
  expect(der[0]).toBe(0x30);
  const fingerprint = fingerprintOf(der);

  await browser.addInitScript(() => Object.defineProperty(window, "isSecureContext", { value: false }));
  await app.open(page(portOf(app.baseUrl)));
  await browser.locator("#settings").click();
  await screen.getByRole("menuitem", "HTTPS：装证书").click();
  const sheet = browser.locator("[data-https-sheet]");
  await expect(sheet).toBeVisible();
  await expect(browser.locator("[data-fingerprint]")).toHaveText(fingerprint);
  // Not an iPhone here: the certificate itself, from this page's own address.
  await expect(browser.locator("[data-ca-download]")).toHaveAttribute("href", "/ca.crt");
  await expect(browser.locator("[data-ca-download]")).toHaveText("下载证书");
});

test("a page that is a secure context already does not offer it", async ({ app, screen, browser }) => {
  await app.open(page(portOf(app.baseUrl)));
  await browser.locator("#settings").click();
  await expect(screen.getByRole("menuitem", "日间")).toBeVisible();
  await expect(screen.getByRole("menuitem", "HTTPS：装证书")).toHaveCount(0);
});

import { chromium } from '../../../parity/node_modules/playwright/index.mjs'
import { writeFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'

const env = process.env
const browser = await chromium.launch({ args: ['--disable-background-timer-throttling'] })
try {
  const page = await browser.newPage({ locale: 'en-GB' })
  page.setDefaultTimeout(15000)
  await page.goto(env.CAMPFIRE_FIXTURE_ORIGIN)
  await page.locator('input[name=email_address]').fill(env.CAMPFIRE_FIXTURE_SECOND_EMAIL)
  await page.locator('input[name=password]').fill(env.CAMPFIRE_FIXTURE_PASSWORD)
  await page.getByRole('button', { name: 'Sign in', exact: true }).click()
  await page.getByRole('log', { name: 'Messages' }).waitFor()
  await page.addScriptTag({ path: fileURLToPath(new URL('browser.js', import.meta.url)) })
  await page.getByRole('button', { name: 'Voice', exact: true }).click()
  await page.getByRole('button', { name: 'Join voice', exact: true }).click()
  await page.waitForFunction(() => window.campfireLatency.capture().state === 'connected')
  console.log('connected')
  for await (const _ of process.stdin) break
  await writeFile(process.argv[2], JSON.stringify(await page.evaluate(() => campfireLatency.capture())))
} finally {
  await browser.close()
}

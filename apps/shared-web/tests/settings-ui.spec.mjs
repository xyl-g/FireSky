import { test, expect } from "@playwright/test";
import { IN_PAGE_RPC_MOCK } from "./helpers/in-page-rpc.mjs";

async function fixture(page, environmentOverride = false) {
  await page.addInitScript(IN_PAGE_RPC_MOCK);
  await page.addInitScript((overridden) => {
    const requests = [];
    let configured = false;
    const status = () => ({
      configured, state: configured ? "configured" : "missing", path: "/fixture/.cdsapirc",
      environment_key: overridden, can_save: !overridden,
    });
    window.__settingsFixture = { requests };
    window.__rpcStatus = () => ({ generation: 1 });
    window.__rpcDirect = (method, params) => {
      requests.push({ method, params });
      if (method === "hello") return { protocol: 1, engine: "firesky-rust", workspace: "/fixture", regions: [] };
      if (method === "cams_credentials") return status();
      if (method === "save_cams_key") { configured = true; return status(); }
      if (method === "retention_settings") return { settings: { gfs_cycles: 8, ecmwf_cycles: 4, cams_cycles: 2, satellite_days: 10, report_days: 30, map_days: 14, prune_on_prepare: false } };
      throw new Error(`Unexpected fixture request ${method}`);
    };
    window.__rpcSubmit = () => {};
  }, environmentOverride);
  await page.goto("/?mapOffline=1");
  await page.getByRole("button", { name: "设置", exact: true }).click();
  await expect(page.getByRole("tablist", { name: "设置分类" })).toBeVisible();
}

test("browser settings mirror macOS 3-category layout and keep CAMS read-only", async ({ page }) => {
  const secret = "fixture-ads-secret";
  const logs = [];
  page.on("console", (message) => logs.push(message.text()));
  page.on("pageerror", (error) => logs.push(error.message));
  await fixture(page);
  await expect(page.getByRole("tab", { name: "通用" })).toHaveAttribute("aria-selected", "true");
  await page.getByRole("tab", { name: "数据" }).click();
  await expect(page.getByRole("heading", { name: "CAMS · Copernicus ADS", exact: true })).toBeVisible();
  await expect(page.getByLabel("ADS Personal Access Token", { exact: true })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "保存 Key", exact: true })).toHaveCount(0);
  await expect(page.getByText("CAMS 凭据由服务端配置，浏览器不提供凭据写入。修改服务端配置后需重新启动 Rust 服务。", { exact: true })).toBeVisible();
  const exposure = await page.evaluate((token) => ({
    html: document.documentElement.outerHTML.includes(token),
    inputs: [...document.querySelectorAll("input")].some((input) => input.value.includes(token)),
    local: JSON.stringify(localStorage).includes(token),
    session: JSON.stringify(sessionStorage).includes(token),
    saves: window.__settingsFixture.requests.filter((request) => request.method === "save_cams_key").length,
  }), secret);
  expect(exposure).toEqual({ html: false, inputs: false, local: false, session: false, saves: 0 });
  expect(logs.some((line) => line.includes(secret))).toBe(false);
});

test("CAMS environment overrides keep the browser read-only notice and never write a key", async ({ page }) => {
  await fixture(page, true);
  await page.getByRole("tab", { name: "数据" }).click();
  await expect(page.getByText("CAMS 凭据由服务端配置，浏览器不提供凭据写入。修改服务端配置后需重新启动 Rust 服务。", { exact: true })).toBeVisible();
  await expect(page.getByLabel("ADS Personal Access Token", { exact: true })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "保存 Key", exact: true })).toHaveCount(0);
  expect(await page.evaluate(() => window.__settingsFixture.requests.some((request) => request.method === "save_cams_key"))).toBe(false);
});

test("settings categories and appearance support arrow keys, and HTTP retention stays read-only", async ({ page }) => {
  await fixture(page);
  const general = page.getByRole("tab", { name: "通用", exact: true });
  await general.focus();
  await page.keyboard.press("ArrowRight");
  await expect(page.getByRole("tab", { name: "数据", exact: true })).toBeFocused();
  await expect(page.getByRole("tabpanel", { name: "数据", exact: true })).toBeVisible();
  await expect(page.getByLabel("GFS 周期数", { exact: true })).toHaveValue("8");
  await expect(page.getByLabel("GFS 周期数", { exact: true })).toHaveAttribute("readonly", "");
  await expect(page.getByRole("button", { name: "保存保留策略", exact: true })).toHaveCount(0);
  await page.keyboard.press("End");
  await expect(page.getByRole("tab", { name: "高级", exact: true })).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Home");
  await expect(general).toHaveAttribute("aria-selected", "true");
  const light = page.getByRole("button", { name: "浅色", exact: true });
  await light.click();
  await light.focus();
  await page.keyboard.press("ArrowRight");
  await expect(page.getByRole("button", { name: "深色", exact: true })).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  expect(await page.evaluate(() => window.__settingsFixture.requests.some((r) => r.method === "save_retention_settings"))).toBe(false);
});

test("settings keep readable macOS-aligned groups within narrow and wide light and dark windows", async ({ page }, testInfo) => {
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await fixture(page);
  await expect(page.getByText("OpenStreetMap · OpenFreeMap 全球矢量底图，免 Key 直连，自动跟随浅/深色主题", { exact: true })).toBeVisible();
  for (const [width, height] of [[390, 667], [768, 720], [1024, 720], [1440, 720]]) {
    await page.setViewportSize({ width, height });
    for (const theme of ["浅色", "深色"]) {
      await page.getByRole("button", { name: theme, exact: true }).click();
      await page.evaluate(async () => {
        document.querySelector(".workspace").scrollTop = 0;
        await document.fonts.ready;
        await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      });
      const bounds = await page.evaluate(() => ({
        document: document.documentElement.scrollWidth > innerWidth,
        workspace: document.querySelector(".workspace").scrollWidth > document.querySelector(".workspace").clientWidth,
      }));
      expect(bounds).toEqual({ document: false, workspace: false });
      await page.screenshot({ path: testInfo.outputPath(`settings-${width}-${theme}.png`), fullPage: true, animations: "disabled", caret: "hide" });
    }
  }
  expect(errors).toEqual([]);
});

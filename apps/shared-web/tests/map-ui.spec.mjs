import { test, expect } from "@playwright/test";
import { IN_PAGE_RPC_MOCK } from "./helpers/in-page-rpc.mjs";

const mapDialog = (page) => page.getByRole("dialog", { name: "地图选点", exact: true });

async function fixture(page, query = "mapOffline=1&mapDebug=1") {
  const retiredRequests = [];
  const openFreeRequests = [];
  const logs = [];
  page.on("request", (request) => {
    const url = request.url();
    if (/apple-mapkit|mapkit\.js|openstreetmap\.org|arcgisonline\.com/i.test(url)) retiredRequests.push(url);
    if (/openfreemap\.org/i.test(url)) openFreeRequests.push(url);
  });
  page.on("console", (message) => logs.push(message.text()));
  page.on("pageerror", (error) => logs.push(error.message));
  await page.addInitScript(IN_PAGE_RPC_MOCK);
  await page.addInitScript(() => {
    localStorage.setItem("firesky.appearance", "light");
    if (!sessionStorage.getItem("firesky.mapFixture.initialized")) {
      localStorage.removeItem("firesky.mapProvider");
      localStorage.removeItem("firesky.mapBase");
      sessionStorage.setItem("firesky.mapFixture.initialized", "1");
    }
    window.__rpcStatus = () => ({ generation: 1 });
    window.__rpcDirect = (method, params) => {
      if (method === "hello") return { protocol: 1, engine: "firesky-rust", workspace: "/fixture", regions: [] };
      if (method === "cams_credentials") return { configured: false, can_save: false };
      if (method === "retention_settings") return { settings: {} };
      if (method === "data_sync_settings") return { settings: { enabled: false }, state: { sources: {} } };
      if (method === "alert_settings") return { enabled: false, spots: [], recent_alerts: [] };
      if (method === "terrain_inventory") return { tile_count: 0, tiles: [] };
      if (method === "metadata") return { lat: params.lat, lon: params.lon, timezone_name: "Asia/Shanghai", elevation_m: 0 };
      throw new Error("Unexpected fixture RPC");
    };
    window.__rpcSubmit = () => {};
  });
  await page.route("https://cdn.apple-mapkit.com/**", (route) => route.abort());
  await page.route(/https:\/\/(?:[^/]+\.)?(?:openstreetmap\.org|tianditu\.gov\.cn|arcgisonline\.com|openfreemap\.org)\//, (route) => route.abort());
  await page.goto(`/?${query}`);
  await expect(page.getByRole("heading", { name: "单点预测", exact: true })).toBeVisible();
  await expect(page.getByLabel("地图服务")).toHaveCount(0);
  return { retiredRequests, openFreeRequests, logs };
}

async function settings(page) {
  const dialog = mapDialog(page);
  if (await dialog.isVisible()) await dialog.getByRole("button", { name: "完成", exact: true }).click();
  await page.getByRole("button", { name: "设置", exact: true }).click();
  await expect(page.getByRole("tablist", { name: "设置分类" })).toBeVisible();
  await page.getByRole("tab", { name: "通用", exact: true }).click();
}

async function mapPage(page) {
  if (!await mapDialog(page).isVisible()) {
    await page.getByRole("button", { name: "单点预测", exact: true }).click();
    await page.getByRole("button", { name: "大地图", exact: true }).click();
  }
  await expect(mapDialog(page)).toBeVisible();
  await expect(page.getByLabel("地图服务")).toHaveCount(0);
  await expect(mapDialog(page).locator(".fs-layers")).toHaveCount(0);
  await expect(mapDialog(page).getByRole("group", { name: "地图源", exact: true })).toHaveCount(0);
  await expect(mapDialog(page).getByRole("group", { name: "底图类型", exact: true })).toHaveCount(0);
}

async function openFreeStyle(page) {
  await page.route(/https:\/\/tiles\.openfreemap\.org\/styles\/(?:liberty|dark)(?:\?.*)?$/, (route) => route.fulfill({
    contentType: "application/json",
    body: JSON.stringify({
      version: 8, sources: {},
      layers: [{ id: "fixture-background", type: "background", paint: { "background-color": "#326c93" } }],
    }),
  }));
}

async function loadGrid(page) {
  const tools = mapDialog(page).locator(".grid-tools");
  await tools.locator("summary").click();
  await tools.getByRole("button", { name: "加载三格", exact: true }).click();
  await expect(mapDialog(page).locator(".fs-map-root")).toHaveAttribute("data-grid-count", "3");
  await expect(tools.getByRole("button", { name: /^聚焦 / })).toHaveText([
    "聚焦 1 · 0.72", "聚焦 2 · 0", "聚焦 3 · 缺测",
  ]);
}

async function expectPopup(page, text) {
  const popup = mapDialog(page).locator(".leaflet-popup-content");
  await expect(popup).toHaveCount(1);
  await expect(popup).toContainText(text);
}

async function expectGridPixels(page) {
  const canvas = mapDialog(page).locator("canvas.firesky-forecast-grid");
  await expect(canvas).toHaveCount(1);
  await expect.poll(() => canvas.evaluate((element) => {
    if (!element.width || !element.height) return false;
    const pixels = element.getContext("2d").getImageData(0, 0, element.width, element.height).data;
    for (let index = 3; index < pixels.length; index += 4) if (pixels[index] > 0) return true;
    return false;
  })).toBe(true);
}

async function expectWebGLPixels(page) {
  const canvas = mapDialog(page).locator("canvas.maplibregl-canvas");
  await expect(canvas).toBeVisible();
  const context = await canvas.evaluate((element) => {
    const gl = element.getContext("webgl2") || element.getContext("webgl");
    return gl ? { version: gl.getParameter(gl.VERSION), width: gl.drawingBufferWidth, height: gl.drawingBufferHeight } : null;
  });
  expect(context).not.toBeNull();
  expect(context.version).toContain("WebGL");
  expect(context.width).toBeGreaterThan(100);
  expect(context.height).toBeGreaterThan(100);
  // Screenshot pixels remain readable when WebGL's drawing buffer is discarded.
  await expect.poll(async () => {
    const image = (await canvas.screenshot()).toString("base64");
    return page.evaluate(async (png) => {
      const bytes = Uint8Array.from(atob(png), (character) => character.charCodeAt(0));
      const bitmap = await createImageBitmap(new Blob([bytes], { type: "image/png" }));
      const surface = document.createElement("canvas");
      surface.width = bitmap.width; surface.height = bitmap.height;
      const ctx = surface.getContext("2d");
      ctx.drawImage(bitmap, 0, 0);
      const pixel = [...ctx.getImageData(Math.floor(surface.width * .85), Math.floor(surface.height * .15), 1, 1).data];
      bitmap.close();
      return pixel[3] === 255 ? Math.max(...pixel.slice(0, 3)) - Math.min(...pixel.slice(0, 3)) : 0;
    }, image);
  }).toBeGreaterThan(20);
}


test("default OpenFreeMap needs no key and renders real WebGL alongside valid zero and missing grid pixels", async ({ page }, testInfo) => {
  const { retiredRequests, openFreeRequests } = await fixture(page);
  await settings(page);
  await expect(page.getByText("OpenStreetMap · OpenFreeMap 全球矢量底图，免 Key 直连，自动跟随浅/深色主题", { exact: true })).toBeVisible();
  await expect(page.getByLabel("地图服务")).toHaveCount(0);
  await expect(page.getByLabel(/^天地图浏览器 Key/)).toHaveCount(0);
  await openFreeStyle(page);
  await page.goto("/?mapDebug=1");
  await mapPage(page);
  await expectWebGLPixels(page);
  await expect(mapDialog(page).locator(".fs-key")).toHaveCount(0);
  await loadGrid(page);
  await expectGridPixels(page);
  await mapDialog(page).getByRole("button", { name: "聚焦 2 · 0", exact: true }).click();
  await expectPopup(page, "峰值 0.000");
  await mapDialog(page).getByRole("button", { name: "聚焦 3 · 缺测", exact: true }).click();
  await expectPopup(page, "缺测 / 计算失败");
  await mapDialog(page).getByRole("button", { name: "清除网格", exact: true }).click();
  await expect(mapDialog(page).locator(".leaflet-popup-content")).toHaveCount(0);
  expect(openFreeRequests.length).toBeGreaterThan(0);
  expect(retiredRequests).toEqual([]);
  await page.screenshot({ path: testInfo.outputPath("openfreemap-real-webgl.png"), fullPage: true });
});

test("OpenFreeMap WebGL failure remains recoverable without losing the selected point", async ({ page }) => {
  const pageErrors = [];
  page.on("pageerror", (error) => pageErrors.push(error.message));
  await page.addInitScript(() => {
    const original = HTMLCanvasElement.prototype.getContext;
    window.__restoreWebGL = () => { HTMLCanvasElement.prototype.getContext = original; };
    HTMLCanvasElement.prototype.getContext = function (type, ...args) {
      if (["webgl", "webgl2", "experimental-webgl"].includes(type)) return null;
      return original.call(this, type, ...args);
    };
  });
  await fixture(page, "mapDebug=1");
  await openFreeStyle(page);
  await mapPage(page);
  const dialog = mapDialog(page);
  await expect(dialog.locator(".fs-health [role=alert]")).toBeVisible();
  const coordinates = await dialog.locator(".coordinates").textContent();
  await page.evaluate(() => window.__restoreWebGL());
  await dialog.getByRole("button", { name: "重试地图 / 瓦片", exact: true }).click();
  await expectWebGLPixels(page);
  await expect(dialog.locator(".fs-health [role=alert]")).toHaveCount(0);
  await expect(dialog.locator(".coordinates")).toHaveText(coordinates);
  expect(pageErrors).toEqual([]);
});

test("normal UI hides debug tools and mini-map credits stay compact", async ({ page }) => {
  await fixture(page, "mapOffline=1");
  const mini = page.locator(".mini-map");
  await expect(mini.locator(".fs-map-root")).toHaveAttribute("data-map-state", "ready");
  await expect(mini.locator(".grid-tools, .fs-fixture")).toHaveCount(0);
  await expect(mini.locator(".fs-health")).toBeHidden();
  await expect(mini.getByRole("link", { name: "© OpenStreetMap", exact: true })).toBeVisible();
  await mini.getByLabel("地图来源与版权", { exact: true }).click();
  await expect(mini.locator(".credit-details")).toBeVisible();
  await mapPage(page);
  await expect(mapDialog(page).locator(".grid-tools, .fs-fixture")).toHaveCount(0);
  await expect(mapDialog(page).locator(".fs-health")).toBeHidden();
  await page.goto("/?mapOffline=1&mapDebug=1");
  await mapPage(page);
  await expect(mapDialog(page).locator(".grid-tools")).toBeVisible();
  await expect(mapDialog(page).locator(".fs-fixture")).toBeVisible();
  await expect(mini.locator(".grid-tools, .fs-fixture")).toHaveCount(0);
  await expect(mini.locator(".fs-health")).toBeHidden();
});

test("map clicks keep the shared observation point across navigation and theme changes", async ({ page }) => {
  await fixture(page);
  await mapPage(page);
  const dialog = mapDialog(page);
  const previous = await dialog.locator(".coordinates").textContent();
  const surface = dialog.locator(".leaflet-container");
  const box = await surface.boundingBox();
  await surface.click({ position: { x: box.width * .35, y: box.height * .45 } });
  await expect(dialog.locator(".coordinates")).not.toHaveText(previous);
  const coordinates = await dialog.locator(".coordinates").textContent();
  for (const theme of ["dark", "light"]) {
    await settings(page);
    await page.getByRole("group", { name: "主题", exact: true }).getByRole("button", { name: theme === "dark" ? "深色" : "浅色", exact: true }).click();
    await mapPage(page);
    await expect(dialog.locator(".coordinates")).toHaveText(coordinates);
    await expect(dialog.locator(".leaflet-marker-icon")).toBeVisible();
  }
  await dialog.getByRole("button", { name: "完成", exact: true }).click();
  await expect(page.locator(".location-name strong")).toHaveText("地图选点");
  const [lat, lon] = coordinates.match(/-?\d+\.\d+/g).map(Number);
  await expect(page.locator(".location-name .coordinates")).toContainText(lat.toFixed(4));
  await expect(page.locator(".location-name .coordinates")).toContainText(lon.toFixed(4));
});

test("map grids fit phone and desktop in both themes and preserve values after rebuilding", async ({ page }, testInfo) => {
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await fixture(page);
  await mapPage(page);
  await loadGrid(page);
  for (const [width, height] of [[390, 667], [768, 720], [1024, 720], [1440, 720]]) {
    await page.setViewportSize({ width, height });
    for (const theme of ["light", "dark"]) {
      await settings(page);
      await page.getByRole("group", { name: "主题", exact: true }).getByRole("button", { name: theme === "dark" ? "深色" : "浅色", exact: true }).click();
      await mapPage(page);
      await expectGridPixels(page);
      const sizes = await mapDialog(page).locator(".leaflet-container").evaluate((host) => {
        const rect = host.getBoundingClientRect();
        return {
          overflow: document.documentElement.scrollWidth > innerWidth,
          width: rect.width, height: rect.height,
          inside: rect.left >= 0 && rect.top >= 0 && rect.right <= innerWidth && rect.bottom <= innerHeight,
        };
      });
      expect(sizes.overflow).toBe(false);
      expect(sizes.inside).toBe(true);
      expect(sizes.width).toBeGreaterThan(200);
      expect(sizes.height).toBeGreaterThanOrEqual(180);
      await page.screenshot({ path: testInfo.outputPath(`openfreemap-${width}-${theme}.png`), fullPage: true });
    }
  }
  const dialog = mapDialog(page);
  await dialog.getByRole("button", { name: "聚焦 2 · 0", exact: true }).click();
  await expectPopup(page, "峰值 0.000");
  await dialog.locator(".fs-fixture summary").click();
  await dialog.getByRole("button", { name: "重建对象（保留配置）", exact: true }).click();
  await expectPopup(page, "峰值 0.000");
  await expectGridPixels(page);
  await dialog.getByRole("button", { name: "清除网格", exact: true }).click();
  await expect(dialog.locator("canvas.firesky-forecast-grid")).toHaveCount(0);
  await expect(dialog.locator(".leaflet-popup-content")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("selected point and zoom survive repeated light and dark theme changes", async ({ page }) => {
  const pageErrors = [];
  page.on("pageerror", (error) => pageErrors.push(error.message));
  await fixture(page, "mapDebug=1");
  await openFreeStyle(page);
  await mapPage(page);
  await expectWebGLPixels(page);
  const dialog = mapDialog(page);
  const surface = dialog.locator(".leaflet-container");
  const pane = dialog.locator(".leaflet-map-pane");
  const scaleSignature = () => dialog.locator(".leaflet-control-scale-line").evaluate((scale) => ({
    text: scale.textContent, width: scale.style.width,
  }));
  const snapshot = () => dialog.evaluate((root) => ({
    coordinates: root.querySelector(".coordinates")?.textContent,
    scale: root.querySelector(".leaflet-control-scale-line")?.textContent,
    scaleWidth: root.querySelector(".leaflet-control-scale-line")?.getAttribute("style") || "",
    marker: root.querySelector(".leaflet-marker-icon")?.getAttribute("style") || "",
  }));
  const box = await surface.boundingBox();
  await surface.click({ position: { x: box.width * .35, y: box.height * .4 } });
  await expect(dialog.locator(".coordinates")).not.toHaveText("30.27410°, 120.15510°");
  const initialScale = await scaleSignature();
  await dialog.locator(".leaflet-control-zoom-in").click();
  await expect.poll(scaleSignature).not.toEqual(initialScale);
  await expect(pane).not.toHaveClass(/leaflet-zoom-anim/);
  const signature = await snapshot();
  expect(signature.coordinates).toMatch(/-?\d+\.\d+°/);
  expect(signature.scale).toBeTruthy();
  for (const theme of ["dark", "light", "dark", "light"]) {
    await dialog.locator(".leaflet-control-zoom-out").click();
    await expect(pane).not.toHaveClass(/leaflet-zoom-anim/);
    await page.waitForTimeout(250);
    // Remove the old GL adapter while its zoom transition callback is pending.
    await dialog.locator(".leaflet-control-zoom-in").click();
    await settings(page);
    await page.getByRole("group", { name: "主题", exact: true }).getByRole("button", { name: theme === "dark" ? "深色" : "浅色", exact: true }).click();
    await mapPage(page);
    await page.waitForTimeout(500);
    const next = await snapshot();
    expect(next.coordinates).toBe(signature.coordinates);
    expect(next.scale).toBe(signature.scale);
    expect(next.scaleWidth).toBe(signature.scaleWidth);
    expect(next.marker).toBe(signature.marker);
  }
  await page.waitForTimeout(700);
  expect(pageErrors).toEqual([]);
});

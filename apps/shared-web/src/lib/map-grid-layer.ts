import L from "leaflet";
import { gridColor } from "./map-grid";
import type { GridCell } from "./map-grid";
import { gridSampler, regionalFill, writeRegionalFill, type GridStyle } from "./grid-interpolation";

/** One viewport canvas for all cells, following desktop/assets/map.html:608-697. */
export class ForecastGridLayer extends L.Layer {
  private owner: L.Map | null = null;
  private canvas: HTMLCanvasElement | null = null;
  private cells: readonly GridCell[] = [];
  private spacing = 0.25;
  private style: GridStyle = { smooth: false, outlines: true, samples: false };
  private raster: HTMLCanvasElement | null = null;
  private rasterBounds: [[number, number], [number, number]] | null = null;
  painted = 0;

  constructor(private onError: () => void) { super(); }

  setData(cells: readonly GridCell[], spacing: number): void {
    this.cells = cells;
    this.spacing = spacing;
    this.raster = null;
    this.draw();
  }

  setStyle(style: GridStyle): void { this.style = style; this.draw(); }

  private smoothRaster(): void {
    if (this.raster || !this.cells.length) return;
    let south = Infinity, north = -Infinity, west = Infinity, east = -Infinity;
    for (const [lat, lon] of this.cells) { south = Math.min(south, lat); north = Math.max(north, lat); west = Math.min(west, lon); east = Math.max(east, lon); }
    if (east - west > 350 || ((north - south) / this.spacing + 1) * ((east - west) / this.spacing + 1) > 400000) return;
    const half = this.spacing / 2;
    const sw = L.CRS.EPSG3857.project(L.latLng(Math.max(-85.05, south - half), west - half));
    const ne = L.CRS.EPSG3857.project(L.latLng(Math.min(85.05, north + half), east + half));
    const width = ne.x - sw.x, height = ne.y - sw.y, scale = 960 / Math.max(width, height);
    const raster = document.createElement("canvas");
    raster.width = Math.max(1, Math.ceil(width * scale)); raster.height = Math.max(1, Math.ceil(height * scale));
    const ctx = raster.getContext("2d");
    if (!ctx) return;
    const sample = gridSampler(this.cells, this.spacing);
    const pixels = ctx.createImageData(raster.width, raster.height);
    for (let y = 0; y < raster.height; y++) {
      const lat = L.CRS.EPSG3857.unproject(L.point(sw.x, ne.y - (y + .5) / raster.height * height)).lat;
      for (let x = 0; x < raster.width; x++) {
        const lon = west - half + (x + .5) / raster.width * (east - west + this.spacing);
        const value = sample(lat, lon);
        if (value === null) continue;
        writeRegionalFill(value, pixels.data, (y * raster.width + x) * 4);
      }
    }
    ctx.putImageData(pixels, 0, 0); this.raster = raster;
    this.rasterBounds = [[Math.min(85.05, north + half), west - half], [Math.max(-85.05, south - half), east + half]];
  }

  onAdd(owner: L.Map): this {
    this.owner = owner;
    // Keep the same canvas across setGrid / clear / setGrid cycles.
    this.canvas ??= L.DomUtil.create("canvas", "firesky-forecast-grid");
    this.canvas.style.pointerEvents = "none";
    this.canvas.setAttribute("aria-hidden", "true");
    owner.getPanes().overlayPane.appendChild(this.canvas);
    owner.on("move zoom resize viewreset", this.draw, this);
    this.draw();
    return this;
  }

  onRemove(owner: L.Map): this {
    owner.off("move zoom resize viewreset", this.draw, this);
    this.canvas?.remove();
    this.owner = null;
    return this;
  }

  draw(): void {
    const map = this.owner, canvas = this.canvas;
    if (!map || !canvas) return;
    const size = map.getSize(), ratio = window.devicePixelRatio || 1;
    const targetWidth = Math.round(size.x * ratio);
    const targetHeight = Math.round(size.y * ratio);
    const resized = canvas.width !== targetWidth || canvas.height !== targetHeight;
    if (resized) {
      canvas.width = targetWidth;
      canvas.height = targetHeight;
      canvas.style.width = `${size.x}px`;
      canvas.style.height = `${size.y}px`;
    }
    L.DomUtil.setPosition(canvas, map.containerPointToLayerPoint([0, 0]));
    const ctx = canvas.getContext("2d");
    if (!ctx) { this.onError(); return; }
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    if (!resized) ctx.clearRect(0, 0, size.x, size.y);
    const bounds = map.getBounds(), half = this.spacing / 2;
    if (this.style.smooth) this.smoothRaster();
    const interpolated = this.style.smooth && this.raster && this.rasterBounds;
    if (interpolated && this.raster && this.rasterBounds) {
      const nw = map.latLngToContainerPoint(this.rasterBounds[0]), se = map.latLngToContainerPoint(this.rasterBounds[1]);
      ctx.drawImage(this.raster, nw.x, nw.y, se.x - nw.x, se.y - nw.y);
    }
    this.painted = 0;
    if (interpolated && !this.style.outlines && !this.style.samples) {
      ctx.globalAlpha = 1;
      return;
    }
    const mercatorLat = (value: number) => Math.max(-85.05, Math.min(85.05, value));
    for (const cell of this.cells) {
      const [lat, lon, value] = cell;
      if (lat + half < bounds.getSouth() || lat - half > bounds.getNorth() ||
          lon + half < bounds.getWest() || lon - half > bounds.getEast()) continue;
      const nw = map.latLngToContainerPoint([mercatorLat(lat + half), lon - half]);
      const se = map.latLngToContainerPoint([mercatorLat(lat - half), lon + half]);
      const width = Math.max(1, se.x - nw.x), height = Math.max(1, se.y - nw.y);
      if (!interpolated) {
        ctx.globalAlpha = value === null ? 0.25 : 0.65;
        ctx.fillStyle = gridColor(value);
        if (this.style.nativePalette && value !== null) {
          const [r, g, b, alpha] = regionalFill(value);
          ctx.fillStyle = `rgb(${r}, ${g}, ${b})`; ctx.globalAlpha = alpha / 255;
        }
        ctx.fillRect(nw.x, nw.y, width, height);
      }
      if (this.style.outlines && width >= 5 && height >= 5) {
        ctx.globalAlpha = 0.5;
        ctx.strokeStyle = value === null ? "#f1f3f5" : "#ffffff";
        ctx.lineWidth = 0.5;
        ctx.strokeRect(nw.x, nw.y, width, height);
        if (value === null) {
          ctx.beginPath(); ctx.moveTo(nw.x, nw.y); ctx.lineTo(se.x, se.y); ctx.stroke();
        }
      }
      if (this.style.samples && this.painted < 2000 && value !== null) {
        const center = map.latLngToContainerPoint([lat, lon]);
        ctx.globalAlpha = .8; ctx.fillStyle = "#ffffff"; ctx.beginPath(); ctx.arc(center.x, center.y, 2, 0, Math.PI * 2); ctx.fill();
      }
      this.painted += 1;
    }
    ctx.globalAlpha = 1;
  }
}

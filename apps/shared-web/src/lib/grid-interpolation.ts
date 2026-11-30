import type { GridCell } from "./map-grid";

export interface GridStyle { smooth: boolean; outlines: boolean; samples: boolean; nativePalette?: boolean }

export function regionalFill(quality: number): [number, number, number, number] {
  const t = Math.min(1, Math.max(0, quality / 2.5));
  const stops = [[0, 253, 230, 220], [.2, 251, 176, 122], [.45, 245, 124, 102], [.7, 237, 91, 130], [1, 201, 60, 145]];
  const index = Math.max(1, stops.findIndex((stop) => t <= stop[0]));
  const left = stops[index - 1], right = stops[index], f = (t - left[0]) / (right[0] - left[0]);
  return [1, 2, 3].map((channel) => Math.round(left[channel] + (right[channel] - left[channel]) * f)).concat(t <= .001 ? 12 : Math.round(42 + 190 * Math.sqrt(t))) as [number, number, number, number];
}

/** Match the native renderer: missing nearest cells remain holes. */
export function gridSampler(cells: readonly GridCell[], spacing: number) {
  const values = new Map<string, number | null>();
  if (!cells.length || !Number.isFinite(spacing) || spacing <= 0) return () => null;
  const south = cells[0][0], west = cells[0][1];
  for (const [lat, lon, value] of cells) values.set(`${Math.round((lat - south) / spacing)},${Math.round((lon - west) / spacing)}`, value);
  return (lat: number, lon: number): number | null => {
    const r = (lat - south) / spacing, c = (lon - west) / spacing;
    if (values.get(`${Math.round(r)},${Math.round(c)}`) == null) return null;
    const r0 = Math.floor(r), c0 = Math.floor(c), dr = r - r0, dc = c - c0;
    let total = 0, weight = 0;
    for (const [row, col, w] of [[r0, c0, (1 - dr) * (1 - dc)], [r0 + 1, c0, dr * (1 - dc)], [r0, c0 + 1, (1 - dr) * dc], [r0 + 1, c0 + 1, dr * dc]]) {
      const value = values.get(`${row},${col}`);
      if (value != null) { total += value * w; weight += w; }
    }
    return weight > 0 ? total / weight : null;
  };
}

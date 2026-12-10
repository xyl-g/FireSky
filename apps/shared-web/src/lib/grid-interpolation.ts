import type { GridCell } from "./map-grid";

export interface GridStyle { smooth: boolean; outlines: boolean; samples: boolean; nativePalette?: boolean }

const REGIONAL_STOPS: readonly (readonly [number, number, number, number])[] = [
  [0, 253, 230, 220],
  [0.2, 251, 176, 122],
  [0.45, 245, 124, 102],
  [0.7, 237, 91, 130],
  [1, 201, 60, 145],
];

export function writeRegionalFill(quality: number, target: Uint8ClampedArray, offset: number): void {
  if (!Number.isFinite(quality)) {
    target[offset] = 0;
    target[offset + 1] = 0;
    target[offset + 2] = 0;
    target[offset + 3] = 0;
    return;
  }
  const t = Math.min(1, Math.max(0, quality / 2.5));
  let index = 1;
  if (t > 0.7) index = 4;
  else if (t > 0.45) index = 3;
  else if (t > 0.2) index = 2;
  const left = REGIONAL_STOPS[index - 1], right = REGIONAL_STOPS[index];
  const f = (t - left[0]) / (right[0] - left[0]);
  target[offset] = Math.round(left[1] + (right[1] - left[1]) * f);
  target[offset + 1] = Math.round(left[2] + (right[2] - left[2]) * f);
  target[offset + 2] = Math.round(left[3] + (right[3] - left[3]) * f);
  target[offset + 3] = t <= 0.001 ? 12 : Math.round(42 + 190 * Math.sqrt(t));
}

export function regionalFill(quality: number): [number, number, number, number] {
  if (!Number.isFinite(quality)) return [0, 0, 0, 0];
  const t = Math.min(1, Math.max(0, quality / 2.5));
  let index = 1;
  if (t > 0.7) index = 4;
  else if (t > 0.45) index = 3;
  else if (t > 0.2) index = 2;
  const left = REGIONAL_STOPS[index - 1], right = REGIONAL_STOPS[index];
  const f = (t - left[0]) / (right[0] - left[0]);
  return [
    Math.round(left[1] + (right[1] - left[1]) * f),
    Math.round(left[2] + (right[2] - left[2]) * f),
    Math.round(left[3] + (right[3] - left[3]) * f),
    t <= 0.001 ? 12 : Math.round(42 + 190 * Math.sqrt(t)),
  ];
}

/** Match the native renderer: missing nearest cells remain holes. */
export function gridSampler(cells: readonly GridCell[], spacing: number) {
  if (!cells.length || !Number.isFinite(spacing) || spacing <= 0) return () => null;
  const validCells = cells.filter((cell) => Number.isFinite(cell[0]) && Number.isFinite(cell[1]));
  if (!validCells.length) return () => null;
  const south = validCells[0][0], west = validCells[0][1];
  let minRow = Infinity, maxRow = -Infinity, minCol = Infinity, maxCol = -Infinity;
  for (let i = 0; i < validCells.length; i++) {
    const row = Math.round((validCells[i][0] - south) / spacing);
    const col = Math.round((validCells[i][1] - west) / spacing);
    if (row < minRow) minRow = row;
    if (row > maxRow) maxRow = row;
    if (col < minCol) minCol = col;
    if (col > maxCol) maxCol = col;
  }
  const rowSpan = maxRow - minRow + 1;
  const colSpan = maxCol - minCol + 1;
  if (rowSpan > 0 && colSpan > 0 && rowSpan * colSpan <= 1_000_000) {
    const grid = new Float64Array(rowSpan * colSpan);
    grid.fill(Number.NaN);
    for (let i = 0; i < validCells.length; i++) {
      const [lat, lon, value] = validCells[i];
      const row = Math.round((lat - south) / spacing) - minRow;
      const col = Math.round((lon - west) / spacing) - minCol;
      grid[row * colSpan + col] = value !== null && Number.isFinite(value) ? value : Number.NaN;
    }
    return (lat: number, lon: number): number | null => {
      if (!Number.isFinite(lat) || !Number.isFinite(lon)) return null;
      const r = (lat - south) / spacing;
      const c = (lon - west) / spacing;
      const nr = Math.round(r) - minRow;
      const nc = Math.round(c) - minCol;
      if (nr < 0 || nr >= rowSpan || nc < 0 || nc >= colSpan || Number.isNaN(grid[nr * colSpan + nc])) {
        return null;
      }
      const r0 = Math.floor(r) - minRow;
      const c0 = Math.floor(c) - minCol;
      const dr = r - (r0 + minRow);
      const dc = c - (c0 + minCol);
      const r1 = r0 + 1;
      const c1 = c0 + 1;
      let total = 0, weight = 0;
      if (r0 >= 0 && r0 < rowSpan && c0 >= 0 && c0 < colSpan) {
        const v = grid[r0 * colSpan + c0];
        if (!Number.isNaN(v)) { const w = (1 - dr) * (1 - dc); total += v * w; weight += w; }
      }
      if (r1 >= 0 && r1 < rowSpan && c0 >= 0 && c0 < colSpan) {
        const v = grid[r1 * colSpan + c0];
        if (!Number.isNaN(v)) { const w = dr * (1 - dc); total += v * w; weight += w; }
      }
      if (r0 >= 0 && r0 < rowSpan && c1 >= 0 && c1 < colSpan) {
        const v = grid[r0 * colSpan + c1];
        if (!Number.isNaN(v)) { const w = (1 - dr) * dc; total += v * w; weight += w; }
      }
      if (r1 >= 0 && r1 < rowSpan && c1 >= 0 && c1 < colSpan) {
        const v = grid[r1 * colSpan + c1];
        if (!Number.isNaN(v)) { const w = dr * dc; total += v * w; weight += w; }
      }
      return weight > 0 ? total / weight : null;
    };
  }
  const values = new Map<string, number | null>();
  for (const [lat, lon, value] of validCells) {
    values.set(
      `${Math.round((lat - south) / spacing)},${Math.round((lon - west) / spacing)}`,
      value !== null && Number.isFinite(value) ? value : null,
    );
  }
  return (lat: number, lon: number): number | null => {
    if (!Number.isFinite(lat) || !Number.isFinite(lon)) return null;
    const r = (lat - south) / spacing, c = (lon - west) / spacing;
    if (values.get(`${Math.round(r)},${Math.round(c)}`) == null) return null;
    const r0 = Math.floor(r), c0 = Math.floor(c), dr = r - r0, dc = c - c0;
    let total = 0, weight = 0;
    for (const [row, col, w] of [[r0, c0, (1 - dr) * (1 - dc)], [r0 + 1, c0, dr * (1 - dc)], [r0, c0 + 1, (1 - dr) * dc], [r0 + 1, c0 + 1, dr * dc]]) {
      const value = values.get(`${row},${col}`);
      if (value != null && Number.isFinite(value)) { total += value * w; weight += w; }
    }
    return weight > 0 ? total / weight : null;
  };
}

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";
import ts from "typescript";

const source = ts.transpileModule(readFileSync(new URL("./grid-interpolation.ts", import.meta.url), "utf8"), {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS },
}).outputText;
const exports = {};
vm.runInNewContext(source, { exports });
const { gridSampler, regionalFill, writeRegionalFill } = exports;

test("native interpolation keeps real zero, missing nearest cells and absent grid cells distinct", () => {
  const sample = gridSampler([[0, 0, 0], [0, 1, 2], [1, 0, null], [1, 1, 1]], 1);
  assert.equal(sample(0, 0), 0);
  assert.equal(sample(0, .25), .5);
  assert.equal(sample(1, 0), null);
  assert.equal(sample(.75, .1), null);
  assert.equal(sample(4, 4), null);
  assert.equal(gridSampler([], .25)(0, 0), null);
});

test("bilinear weights renormalize valid neighbors without treating missing samples as zero", () => {
  const sample = gridSampler([[30, 120, 0], [30, 120.25, 2], [30.25, 120, null], [30.25, 120.25, 1]], .25);
  assert.ok(Math.abs(sample(30.0625, 120.0625) - 7 / 13) < 1e-10);
});

test("nonfinite cells, queries and fill scores remain transparent holes across dense and sparse grids", () => {
  assert.deepEqual(Array.from(regionalFill(Number.NaN)), [0, 0, 0, 0]);
  const pixels = new Uint8ClampedArray([255, 255, 255, 255]);
  writeRegionalFill(Number.NaN, pixels, 0);
  assert.deepEqual(Array.from(pixels), [0, 0, 0, 0]);

  const dense = gridSampler([[Number.NaN, 0, 1], [0, 0, 0], [0, 1, Number.NaN], [1, 1, 2]], 1);
  assert.equal(dense(0, 0), 0);
  assert.equal(dense(0, 1), null);
  assert.equal(dense(Number.NaN, 0), null);

  const sparse = gridSampler([[0, 0, 0], [0, 1, Number.NaN], [2000, 2000, 2]], 1);
  assert.equal(sparse(0, 0), 0);
  assert.equal(sparse(0, 1), null);
  assert.equal(sparse(0, Number.NaN), null);
});

import assert from 'node:assert/strict';
import { BUNDLED_CATALOG, getModelFit } from '../src/model-catalog.ts';

const GiB = 1024 ** 3;
const hardware = { gpuFreeBytes: 10.2 * GiB, ramAvailableBytes: 3.1 * GiB };
const model = BUNDLED_CATALOG.models.find(({ id }) => id === 'gemma3:1b');
assert.ok(model);

const fit = getModelFit(model, hardware);
assert.equal(fit.status, 'recommended');
assert.equal(fit.mode, 'gpu');
assert.equal(fit.score, 100);
assert.equal(getModelFit(model, hardware, 4096, 'ram').status, 'limited');
assert.equal(getModelFit(model, { ...hardware, ramAvailableBytes: 1.5 * GiB }).status, 'caution');
assert.equal(getModelFit(model, { ...hardware, ramAvailableBytes: null }).status, 'caution');
assert.equal(getModelFit({ ...model, metadataStatus: 'partial' }, hardware).status, 'caution');
assert.equal(getModelFit({ ...model, maxContext: 4096 }, hardware, 8192).status, 'limited');
console.log('Model fit checks passed');

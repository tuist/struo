import assert from 'node:assert/strict';
import { test } from 'node:test';
import { greeting } from './greeting.mjs';

test('greets the user', () => {
  assert.equal(greeting('Struo'), 'Hello, Struo');
});

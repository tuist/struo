require('node:test')('loads the workspace relay', () => {
  require('node:assert/strict').equal(require('relay').trim(), 'original');
});

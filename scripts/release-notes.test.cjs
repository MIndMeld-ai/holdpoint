const { test } = require('node:test');
const assert = require('node:assert/strict');
const { releaseNotes } = require('./release-notes.cjs');

test('release notes contain only the tagged version entry', () => {
  const notes = releaseNotes('0.1.0', '# Changes\n## [Unreleased]\nFuture work\n## [0.1.0] - Initial preview\n### Added\n- Embedded terminals\n## [0.0.1]\nOld content\n');
  assert.match(notes, /HoldPoint 0\.1\.0/);
  assert.match(notes, /Embedded terminals/);
  assert.doesNotMatch(notes, /Future work|Old content/);
});
test('missing or empty changelog entries block release note generation', () => {
  assert.throws(() => releaseNotes('0.1.0', '## [Unreleased]\nFuture work'), /no entry/);
  assert.throws(() => releaseNotes('0.1.0', '## [0.1.0]\n\n## [0.0.1]\nOld content'), /no release notes/);
});
test('changelog link definitions stay out of the release body', () => {
  const notes = releaseNotes('0.1.0', '## [0.1.0]\n- Initial preview\n\n[0.1.0]: https://example.com\n');
  assert.match(notes, /Initial preview/);
  assert.doesNotMatch(notes, /https:\/\/example.com/);
});

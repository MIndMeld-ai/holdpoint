const { test } = require('node:test');
const assert = require('node:assert/strict');
const { TaskDiffViewer, renderPatch } = require('./diff.js');

const tick = () => new Promise(setImmediate);
function deferred() { let resolve; const promise = new Promise((done) => { resolve = done; }); return { promise, resolve }; }
function viewer(invoke) {
  const nodes = new Map();
  const get = (id) => {
    if (!nodes.has(id)) nodes.set(id, {
      value: '', textContent: '', innerHTML: '', disabled: false,
      handlers: {}, addEventListener(event, handler) { this.handlers[event] = handler; },
      focus() {}, querySelectorAll() { return []; }
    });
    return nodes.get(id);
  };
  const root = { hidden: true, handlers: {}, querySelector: (selector) => get(selector.slice(1)),
    querySelectorAll() { return []; }, addEventListener(event, handler) { this.handlers[event] = handler; } };
  let closed = 0;
  return { view: new TaskDiffViewer({ root, invoke, onClose: () => { closed++; } }), root, get, closed: () => closed };
}
const file = (path, layer = 'unstaged') => ({ path, layer, status: 'modified' });
const repo = (name, files, error = null) => ({ name, path: `/worktrees/${name}/TASK-1`, files, error });
const patch = (text) => ({ patch: text, binary: false, truncated: false });

test('patch highlighting preserves Git metadata and escapes file content', () => {
  const html = renderPatch('diff --git a/file b/file\n--- a/file\n+++ b/file\n@@ -1 +1 @@\n-old\n+<img src=x onerror="bad()">');
  assert.match(html, /diff-meta">\+\+\+ b\/file/);
  assert.match(html, /diff-hunk/);
  assert.match(html, /diff-remove">-old/);
  assert.match(html, /diff-add">\+&lt;img/);
  assert.doesNotMatch(html, /<img/);
  const body = renderPatch('@@ -1 +1 @@\n--- actual removed content\n+++ actual added content');
  assert.match(body, /diff-remove">--- actual removed content/);
  assert.match(body, /diff-add">\+\+\+ actual added content/);
});

test('opening and switching repositories routes requests to the selected task and change layer', async () => {
  const calls = [];
  const ui = viewer(async (command, args) => {
    calls.push({ command, args });
    if (command === 'list_task_changes') return [repo('api', [file('same.txt', 'staged'), file('same.txt')]), repo('web', [file('new.txt', 'untracked')])];
    return patch(`+${args.repository}:${args.layer}`);
  });
  await ui.view.open('TASK-1', 'Test task'); await tick();
  assert.equal(ui.root.hidden, false);
  assert.equal(ui.get('diff-repository').disabled, false);
  assert.deepEqual(calls[1].args, { ticket_id: 'TASK-1', repository: 'api', path: 'same.txt', layer: 'staged' });
  await ui.view.selectFile(1);
  assert.match(ui.get('diff-patch').innerHTML, /api:unstaged/);
  ui.get('diff-repository').value = 'web'; ui.get('diff-repository').handlers.change(); await tick();
  assert.deepEqual(calls.at(-1).args, { ticket_id: 'TASK-1', repository: 'web', path: 'new.txt', layer: 'untracked' });
  assert.equal(calls.some(({ command }) => /spawn|stop|input|resize/.test(command)), false);
});

test('out-of-order file responses cannot replace the current file preview', async () => {
  const old = deferred();
  const ui = viewer(async (command, args) => {
    if (command === 'list_task_changes') return [repo('api', [file('old.txt'), file('current.txt')])];
    return args.path === 'old.txt' ? old.promise : patch('+current');
  });
  await ui.view.open('TASK-1', 'Task');
  await ui.view.selectFile(1);
  old.resolve(patch('+stale')); await tick();
  assert.match(ui.get('diff-patch').innerHTML, /current/);
  assert.doesNotMatch(ui.get('diff-patch').innerHTML, /stale/);
});

test('closing prevents late task results from reopening or updating the viewer', async () => {
  const loaded = deferred(); const calls = [];
  const ui = viewer(async (command) => { calls.push(command); return loaded.promise; });
  const opening = ui.view.open('TASK-1', 'Task');
  ui.view.close(); loaded.resolve([repo('api', [file('late.txt')])]); await opening;
  assert.equal(ui.root.hidden, true);
  assert.equal(ui.closed(), 1);
  assert.equal(ui.get('diff-files').innerHTML, '');
  assert.deepEqual(calls, ['list_task_changes']);
});

test('refresh preserves the selected repository and file when still changed', async () => {
  const ui = viewer(async (command) => command === 'list_task_changes'
    ? [repo('api', [file('first.txt'), file('chosen.txt')]), repo('web', [])] : patch('+content'));
  await ui.view.open('TASK-1', 'Task'); await ui.view.selectFile(1);
  await ui.view.refresh(); await tick();
  assert.equal(ui.view.file.path, 'chosen.txt');
  assert.equal(ui.get('diff-repository').value, 'api');
});

test('clean, missing-worktree, binary, and large-file states are explicit', async () => {
  const ui = viewer(async (command) => command === 'list_task_changes'
    ? [repo('clean', []), repo('missing', [], 'This task has no worktree yet.'), repo('binary', [file('image.png')])]
    : { patch: '', binary: true, truncated: false });
  await ui.view.open('TASK-1', 'Task');
  assert.match(ui.get('diff-status').textContent, /No uncommitted changes/);
  ui.get('diff-repository').value = 'missing'; ui.view.selectRepository();
  assert.match(ui.get('diff-status').textContent, /no worktree/);
  ui.get('diff-repository').value = 'binary'; ui.view.selectRepository(); await tick();
  assert.match(ui.get('diff-file-notice').textContent, /Binary or large file/);
});

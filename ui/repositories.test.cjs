const { test } = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');

// Exercise the application's event handlers and task submission without spawning agents.
async function app() {
  const elements = new Map();
  const document = {
    addEventListener() {},
    getElementById(id) {
      if (!elements.has(id)) elements.set(id, {
        value: '', innerHTML: '', textContent: '', hidden: false, disabled: false, style: {},
        handlers: {}, classList: { toggle() {}, contains() { return false; } },
        addEventListener(name, handler) { this.handlers[name] = handler; },
        querySelectorAll() { return []; },
        querySelector() { return { focus() {} }; },
        focus() {}, contains() { return false; }
      });
      return elements.get(id);
    }
  };
  const context = vm.createContext({ document, window: {}, console });
  vm.runInContext(fs.readFileSync(path.join(__dirname, 'app.js'), 'utf8'), context);
  await new Promise(setImmediate);
  const run = (source) => vm.runInContext(source, context);
  run(`workspaceRepo = '/projects/current';
    availableRepos = Array.from({ length: 100 }, (_, i) => '/projects/repo-' + String(i).padStart(3, '0'));
    availableRepos.push('/projects/current', '.');
    openNewTicketModal();`);
  return { run, el: (id) => elements.get(id), setInvoke: (invoke) => { context.window.__TAURI__ = { core: { invoke } }; } };
}
function check(ui, repo, checked) {
  ui.el('new-ticket-repo-options').handlers.change({ target: {
    closest: () => ({ value: repo, checked })
  } });
}

test('large repo catalog defaults to the workspace and preserves selections while searching', async () => {
  const ui = await app();
  assert.equal(ui.run('selectedTaskRepos.size'), 1);
  assert.equal(ui.run("selectedTaskRepos.has('/projects/current')"), true);
  assert.equal((ui.el('new-ticket-repo-options').innerHTML.match(/class="repo-option"/g) || []).length, 101);
  check(ui, '/projects/repo-072', true);
  ui.el('new-ticket-repo-search').value = 'REPO-072';
  ui.el('new-ticket-repo-search').handlers.input();
  assert.equal((ui.el('new-ticket-repo-options').innerHTML.match(/class="repo-option"/g) || []).length, 1);
  assert.match(ui.el('new-ticket-repo-options').innerHTML, /checked/);
  assert.match(ui.el('new-ticket-repos').innerHTML, /current/);
  assert.match(ui.el('new-ticket-repos').innerHTML, /repo-072/);
  ui.el('new-ticket-repo-search').value = 'not-a-repository';
  ui.el('new-ticket-repo-search').handlers.input();
  assert.match(ui.el('new-ticket-repo-options').innerHTML, /No repositories match/);
  assert.equal(ui.run('selectedTaskRepos.size'), 2);
});

test('search matches paths and distinguishes repositories sharing a name', async () => {
  const ui = await app();
  ui.run("availableRepos = ['/teams/one/api', '/teams/two/api'];");
  ui.el('new-ticket-repo-search').value = '/teams/two';
  ui.el('new-ticket-repo-search').handlers.input();
  assert.match(ui.el('new-ticket-repo-options').innerHTML, /\/teams\/two\/api/);
  assert.doesNotMatch(ui.el('new-ticket-repo-options').innerHTML, /\/teams\/one\/api/);
});

test('chip removal updates selection and prevents submitting without a repository', async () => {
  const ui = await app();
  ui.el('new-ticket-repos').handlers.click({ target: {
    closest: () => ({ dataset: { repo: '/projects/current' } })
  } });
  assert.equal(ui.run('selectedTaskRepos.size'), 0);
  assert.equal(ui.el('new-ticket-create').disabled, true);
  check(ui, '/projects/repo-003', true);
  assert.equal(ui.el('new-ticket-create').disabled, false);
});

test('task creation submits selected repositories even when search hides them', async () => {
  const ui = await app();
  check(ui, '/projects/current', false);
  check(ui, '/projects/repo-003', true);
  check(ui, '/projects/repo-072', true);
  ui.el('new-ticket-repo-search').value = 'repo-003';
  ui.el('new-ticket-repo-search').handlers.input();
  ui.el('new-ticket-title').value = 'Repository selection check';
  ui.el('new-ticket-components').value = '';
  // Browser preview uses the same selected-repository payload as the desktop command.
  await ui.run('createNewTicket()');
  assert.deepEqual(Array.from(ui.run('tickets[0].repos')), ['/projects/repo-003', '/projects/repo-072']);
  assert.match(ui.el('repo-summary').innerHTML, /2 repositories/);
  assert.doesNotMatch(ui.el('repo-summary').innerHTML, /repo-099/);
});

test('header displays only assigned repositories and escapes their names', async () => {
  const ui = await app();
  ui.run("renderRepoSummary({ repos: ['/projects/<api>'] });");
  assert.match(ui.el('repo-summary').innerHTML, /&lt;api&gt;/);
  assert.doesNotMatch(ui.el('repo-summary').innerHTML, /<api>/);
  ui.run('renderRepoSummary({ repos: [] });');
  assert.match(ui.el('repo-summary').innerHTML, />current</);
  assert.doesNotMatch(ui.el('repo-summary').innerHTML, /repo-000/);
});


test('desktop task creation sends the shared ticket draft through IPC', async () => {
  const ui = await app();
  let submitted;
  ui.setInvoke(async (command, args) => {
    if (command === 'create_ticket') {
      submitted = args.draft;
      return { id: 'LOCAL-DESKTOP', ...submitted };
    }
    if (command === 'fetch_tickets') return [{ id: 'LOCAL-DESKTOP', ...submitted }];
    throw new Error(`Unexpected command: ${command}`);
  });
  ui.el('new-ticket-title').value = 'Desktop task';
  ui.el('new-ticket-cli').value = 'codex';
  await ui.run('createNewTicket()');
  assert.equal(submitted.title, 'Desktop task');
  assert.equal(submitted.agent, 'codex');
  assert.deepEqual(Array.from(submitted.repos), ['/projects/current']);
  assert.equal(ui.el('new-ticket-modal').hidden, true);
});

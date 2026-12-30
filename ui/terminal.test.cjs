const { test } = require('node:test');
const assert = require('node:assert/strict');
const { TerminalWorkspace } = require('./terminal.js');

global.ResizeObserver = class { observe() {} };
global.document = { createElement: () => ({ hidden: false, remove() { this.removed = true; } }) };
class Terminal {
  constructor({ rows, cols }) { Object.assign(this, { rows, cols, writes: [], notices: [] }); }
  loadAddon() {} open() {} focus() {} dispose() { this.disposed = true; }
  reset() { this.resets = (this.resets || 0) + 1; }
  onData(handler) { this.data = handler; }
  write(bytes, done) { this.writes.push(bytes); done(); }
  writeln(text) { this.notices.push(text); }
}
class FitAddon { fit() {} }
const session = (task, id = task) => ({ ticket_id: task, session_id: id, rows: 24, cols: 80, state: 'running', agent: 'codex' });
const deferred = () => { let resolve; const promise = new Promise((r) => { resolve = r; }); return { promise, resolve }; };
function workspace(invoke) {
  return new TerminalWorkspace({ host: { clientWidth: 800, clientHeight: 500, appendChild() {} },
    invoke, Terminal, FitAddon, onSession() {}, onError(error) { throw error; } });
}
const dispose = (ws) => { for (const view of ws.views.values()) { view.retired = true; clearTimeout(view.timer); } };

test('switching tasks preserves terminal identity and routes keys to the captured session', async () => {
  const calls = [];
  const ws = workspace(async (command, args) => {
    calls.push({ command, args });
    if (command === 'read_pty_output') return new Promise(() => {});
  });
  try {
    let launches = 0;
    await ws.open('A', async () => { launches++; return session('A'); });
    const a = ws.current();
    await ws.open('B', async () => { launches++; return session('B'); });
    const b = ws.current();
    a.term.data('\x1b[A'); // ANSI arrow key from A must never reach B.
    b.term.data('\x03'); // Ctrl-C belongs to B.
    await a.input; await b.input;
    await ws.open('A', () => { throw new Error('must not relaunch'); });
    assert.equal(ws.current(), a);
    assert.equal(a.node.hidden, false);
    assert.equal(b.node.hidden, true);
    assert.equal(launches, 2);
    assert.deepEqual(calls.filter((x) => x.command === 'send_pty_input').map((x) => x.args), [
      { session_id: 'A', data: '\x1b[A' }, { session_id: 'B', data: '\x03' }
    ]);
    assert.equal(calls.some((x) => x.command === 'stop_agent'), false);
  } finally { dispose(ws); }
});

test('rapid selection during launch cannot replace the currently selected task', async () => {
  const aReady = deferred();
  const ws = workspace(async () => new Promise(() => {}));
  try {
    let launches = 0;
    const first = ws.open('A', () => { launches++; return aReady.promise; });
    const duplicate = ws.open('A', () => { launches++; throw new Error('duplicate spawn'); });
    await ws.open('B', async () => session('B'));
    aReady.resolve(session('A'));
    await Promise.all([first, duplicate]);
    assert.equal(launches, 1);
    assert.equal(ws.selected, 'B');
    assert.equal(ws.current().session.session_id, 'B');
    assert.equal(ws.views.get('A').node.hidden, true);
  } finally { dispose(ws); }
});

test('output is delivered as untouched bytes to the corresponding emulator, including split UTF-8 and ANSI', async () => {
  const chunks = [[0xe2], [0x9c, 0x93, 0x1b, 0x5b, 0x32, 0x4a]];
  const offsets = [];
  let index = 0;
  const finished = deferred();
  const ws = workspace(async (command, args) => {
    if (command !== 'read_pty_output') return;
    offsets.push(args.offset);
    const bytes = chunks[index++];
    if (index === 2) finished.resolve();
    return { session: { ...session('A'), state: index === 2 ? 'exited' : 'running', exit_code: 0 },
      bytes, offset: index === 1 ? 1 : 7, truncated: false, eof: index === 2 };
  });
  try {
    await ws.open('A', async () => session('A'));
    await finished.promise;
    await new Promise(setImmediate);
    assert.deepEqual(ws.current().term.writes.map((x) => [...x]), chunks);
    assert.deepEqual(offsets, [0, 1]);
    assert.equal(ws.current().offset, 7);
  } finally { dispose(ws); }
});

test('restart retires the old frontend while retaining the replacement session identity', async () => {
  const ws = workspace(async () => new Promise(() => {}));
  try {
    await ws.open('A', async () => session('A', 'old'));
    const old = ws.current();
    ws.attach(session('A', 'new'));
    assert.equal(old.retired, true);
    assert.equal(old.term.disposed, true);
    assert.equal(ws.current().session.session_id, 'new');
    await ws.send(old, 'must not be sent');
  } finally { dispose(ws); }
});

test('resizing only targets the currently visible session', async () => {
  const calls = [];
  const ws = workspace(async (cmd, args) => {
    if (cmd === 'read_pty_output') return new Promise(() => {});
    calls.push({ cmd, args });
  });
  try {
    await ws.open('A', async () => session('A'));
    await ws.open('B', async () => session('B'));
    ws.current().term.rows = 39; ws.current().term.cols = 101;
    ws.fit();
    assert.deepEqual(calls, [{ cmd: 'resize_pty', args: { session_id: 'B', rows: 39, cols: 101 } }]);
  } finally { dispose(ws); }
});

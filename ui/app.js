// HoldPoint UI — wired to Tauri commands via window.__TAURI__.invoke.
// Falls back to mock data when running outside Tauri (e.g. via file://).

const el = (id) => document.getElementById(id);

const ticketListEl = el('ticket-list');
const ticketCountEl = el('ticket-count');
const queueEmptyEl = el('queue-empty');
const terminalEl = el('terminal');
const terminalTitleEl = el('terminal-title');
const terminalLabelEl = el('terminal-label');
const stateBadgeEl = el('state-badge');
const agentSelect = el('agent-select');
const restoreBtn = el('restore-btn');
const runBtn = el('run-btn');
const doneBtn = el('done-btn');
const providerPill = el('provider-pill');
const detailEl = el('ticket-detail');

const MOCK_TICKETS = [
  { id: 'ENG-412', title: 'Fix OAuth callback failure', status: 'to_do', provider: 'localmarkdown' },
  { id: 'ENG-413', title: 'Add dark mode', status: 'in_progress', provider: 'localmarkdown' },
  { id: 'ENG-414', title: 'Improve CI logs', status: 'in_review', provider: 'localmarkdown' }
];

let tickets = [];
let selectedId = null;
let selectedSessionId = null;
let selectedDetail = null;
const sessionStates = {};

const hasTauri = () => window.__TAURI__ && window.__TAURI__.invoke;
const invoke = (cmd, args) => window.__TAURI__.invoke(cmd, args);

// ---------------------------------------------------------------- data

async function loadTickets() {
  if (hasTauri()) {
    try {
      const t = await invoke('fetch_tickets');
      if (Array.isArray(t) && t.length) tickets = t;
      else tickets = MOCK_TICKETS;
    } catch (e) {
      console.warn('fetch_tickets failed, using mock', e);
      tickets = MOCK_TICKETS;
    }
  } else {
    tickets = MOCK_TICKETS;
  }
  renderTickets();
}

async function restoreSessions() {
  if (!hasTauri()) return;
  try {
    const sessions = await invoke('restore_sessions', { db_path: './holdpoint.db' });
    if (Array.isArray(sessions) && sessions.length) {
      sessions.forEach((s) => { if (s.session_id) sessionStates[s.session_id] = s.state; });
      terminalLog(`restored ${sessions.length} session(s)`);
    }
  } catch (e) {
    console.warn('restore_sessions failed', e);
  }
}

// ---------------------------------------------------------------- render

function statusChip(status) {
  const s = (status || 'to_do').toLowerCase();
  const label = s.replace(/_/g, ' ');
  return `<span class="chip ${s}">${label}</span>`;
}

function renderTickets() {
  ticketCountEl.textContent = String(tickets.length);
  queueEmptyEl.hidden = tickets.length > 0;
  if (tickets.length && tickets[0].provider) {
    providerPill.textContent = tickets[0].provider;
  }

  ticketListEl.innerHTML = tickets.map((t) => `
    <li class="ticket-card ${t.id === selectedId ? 'selected' : ''}" data-id="${t.id}">
      <div class="ticket-top">
        <span class="ticket-id">${t.id}</span>
        ${statusChip(t.status)}
      </div>
      <p class="title">${escapeHtml(t.title)}</p>
    </li>
  `).join('');

  ticketListEl.querySelectorAll('.ticket-card').forEach((li) => {
    li.addEventListener('click', () => selectTicket(li.dataset.id));
  });
}

function renderState(state) {
  const map = {
    needs_approval: ['needs-approval', 'Needs Approval'],
    running: ['running', 'Running'],
    idle: ['idle', 'Idle']
  };
  const [cls, label] = map[state] || ['idle', 'Idle'];
  stateBadgeEl.className = `badge ${cls}`;
  stateBadgeEl.textContent = label;
}

function renderDetail(detail) {
  if (!detail) {
    detailEl.innerHTML = `<p class="muted">Select a ticket to see its details.</p>`;
    return;
  }
  const t = detail.ticket || detail;
  const desc = detail.description || 'No description.';
  detailEl.innerHTML = `
    <div class="detail-row">
      <span class="detail-id">${t.id}</span>
      ${statusChip(t.status)}
    </div>
    <h3 class="detail-title">${escapeHtml(t.title)}</h3>
    ${t.url ? `<div class="detail-meta">${escapeHtml(t.url)}</div>` : ''}
    <div class="detail-desc">${escapeHtml(desc)}</div>
  `;
}

// ---------------------------------------------------------------- terminal

function terminalLog(line) {
  const current = terminalEl.textContent || '';
  terminalEl.textContent = current + (current && !current.endsWith('\n') ? '\n' : '') + line;
  terminalEl.scrollTop = terminalEl.scrollHeight;
}

function terminalClear(header) {
  terminalEl.textContent = header;
}

// ---------------------------------------------------------------- actions

async function selectTicket(id) {
  selectedId = id;
  selectedSessionId = null;
  selectedDetail = null;

  const t = tickets.find((x) => x.id === id);
  renderTickets();
  terminalTitleEl.textContent = `Terminal · ${id}`;
  terminalLabelEl.textContent = 'starting…';
  doneBtn.disabled = false;
  runBtn.disabled = false;

  detailEl.innerHTML = `<p class="muted">Loading ${id}…</p>`;
  if (hasTauri()) {
    try {
      selectedDetail = await invoke('get_ticket_detail', { id });
    } catch (e) {
      console.warn('get_ticket_detail failed', e);
    }
  }
  renderDetail(selectedDetail || t);

  terminalClear(`› ${id} selected\n› spawning agent (${agentSelect.value})…\n`);
  await spawnAgent(id, t ? t.title : id);
}

async function spawnAgent(id, title) {
  const agent = agentSelect.value || 'claude';
  if (!hasTauri()) {
    terminalLog('› not running in Tauri; skipping spawn');
    return;
  }
  try {
    const res = await invoke('spawn_agent', {
      ticket_id: id,
      ticket_title: title,
      agent
    });
    selectedSessionId = res.session_id;
    sessionStates[res.session_id] = res.state;
    terminalLabelEl.textContent = `session ${res.session_id} · ${agent}`;
    renderState(res.state);
    terminalLog(`› session ${res.session_id} ready (state: ${res.state})`);
    await streamChunks(res.session_id, agent);
  } catch (e) {
    console.warn('spawn_agent failed', e);
    terminalLog(`✗ spawn failed: ${e}`);
  }
}

async function streamChunks(sessionId, agent) {
  const chunks = [
    `> task ${sessionId} starting\n`,
    `> running agent for ${sessionId}\n`,
    `> [output] agent working on ${sessionId}\n`,
    `> [output] more detail about ${sessionId}\n`,
    `> [output] agent ready\n`,
    `> task ${sessionId} complete\n`
  ];
  for (const chunk of chunks) {
    try {
      const state = await invoke('stream_pty_output', {
        session_id: sessionId,
        chunk,
        agent
      });
      terminalLog(chunk.trimEnd());
      sessionStates[sessionId] = state;
      renderState(state);
      await sleep(220);
    } catch (e) {
      console.warn('stream_pty_output failed', e);
    }
  }
}

async function markDone() {
  if (!selectedId) return;
  if (!hasTauri()) {
    terminalLog('› not running in Tauri; cannot transition');
    return;
  }
  try {
    await invoke('transition_ticket', { id: selectedId, status: 'done' });
    terminalLog(`› transitioned ${selectedId} → done`);
    const t = tickets.find((x) => x.id === selectedId);
    if (t) t.status = 'done';
    renderTickets();
  } catch (e) {
    console.warn('transition_ticket failed', e);
    terminalLog(`✗ transition failed: ${e}`);
  }
}

// ---------------------------------------------------------------- helpers

function escapeHtml(str) {
  return String(str)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function sleep(ms) { return new Promise((r) => setTimeout(r, ms)); }

// ---------------------------------------------------------------- wiring

agentSelect.addEventListener('change', (e) => {
  terminalLog(`› agent set to ${e.target.value}`);
});

restoreBtn.addEventListener('click', restoreSessions);
runBtn.addEventListener('click', () => {
  if (selectedId) {
    const t = tickets.find((x) => x.id === selectedId);
    terminalClear(`› re-running agent for ${selectedId}…\n`);
    spawnAgent(selectedId, t ? t.title : selectedId);
  }
});
doneBtn.addEventListener('click', markDone);

// ---------------------------------------------------------------- init

renderState('idle');
loadTickets();
restoreSessions();

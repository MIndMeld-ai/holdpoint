// HoldPoint UI — wired to Tauri commands via window.__TAURI__.invoke.
// Falls back to sample data when running outside Tauri (e.g. via file://).

const el = (id) => document.getElementById(id);

const ticketListEl = el('ticket-list');
const queueEmptyEl = el('queue-empty');
const holdingCountEl = el('holding-count');
const doneCountEl = el('done-count');
const progressFillEl = el('progress-fill');
const terminalEl = el('terminal');
const ticketTitleEl = el('ticket-title');
const ticketPathEl = el('ticket-path');
const agentInputEl = el('agent-input');
const filterTabsEl = el('filter-tabs');
const repoChipsEl = el('repo-chips');
const addTicketBtn = el('add-ticket-btn');
const newTicketModal = el('new-ticket-modal');
const newTicketTitle = el('new-ticket-title');
const newTicketDesc = el('new-ticket-desc');
const newTicketRepos = el('new-ticket-repos');

const settingsBtn = el('settings-btn');
const settingsModal = el('settings-modal');
const settingTicketing = el('setting-ticketing');
const settingVcs = el('setting-vcs');
const settingCliPlatforms = el('setting-cli-platforms');
const sprintSection = el('sprint-section');
const sprintName = el('sprint-name');
const newTicketHeading = el('new-ticket-heading');
const agentSelect = el('agent-select');

const AGENT_LABELS = {
  claude: 'Claude Code',
  codex: 'Codex CLI',
  gemini: 'Google Gemini',
  copilot: 'GitHub Copilot',
  opencode: 'OpenCode'
};

const PROVIDER_LABELS = {
  jira: 'Jira',
  shortcut: 'Shortcut',
  linear: 'Linear',
  github: 'GitHub Issues'
};

let availableRepos = [];
let settings = {
  ticketing: 'local',
  version_control: 'github',
  cli_platforms: ['claude', 'codex', 'opencode']
};

// Solo (local markdown) vs. enterprise (tracked provider) changes the sidebar:
// no sprint section, and "task" wording instead of "ticket".
function applyMode() {
  const solo = (settings.ticketing || 'local') === 'local';
  if (sprintSection) sprintSection.hidden = solo;
  if (addTicketBtn) addTicketBtn.textContent = solo ? '+ New task' : '+ Add ticket';
  if (newTicketHeading) newTicketHeading.textContent = solo ? 'New task' : 'New ticket';
  if (queueEmptyEl) {
    queueEmptyEl.innerHTML = solo
      ? '<p>No tasks yet.</p><p>Create your first task to get started.</p>'
      : '<p>No tickets found.</p><p>Add markdown tickets to <code>tickets/</code>.</p>';
  }
  if (!solo && sprintName) {
    sprintName.textContent = `Sprint · ${PROVIDER_LABELS[settings.ticketing] || settings.ticketing}`;
  }
}

// Rebuild the agent dropdown to only show enabled CLI platforms.
function renderAgentOptions() {
  if (!agentSelect) return;
  const platforms = (settings.cli_platforms && settings.cli_platforms.length)
    ? settings.cli_platforms
    : ['claude'];
  const current = agentSelect.value;
  agentSelect.innerHTML = platforms.map((p) => {
    const label = AGENT_LABELS[p] || p;
    return `<option value="${p}">${label}</option>`;
  }).join('');
  if (platforms.includes(current)) agentSelect.value = current;
}

async function loadSettings() {
  if (hasTauri()) {
    try {
      const s = await invoke('get_settings');
      if (s && s.ticketing) settings = { ...settings, ...s };
    } catch (e) {
      console.warn('get_settings failed', e);
    }
  }
  renderAgentOptions();
  applyMode();
}

function openSettingsModal() {
  settingTicketing.value = settings.ticketing || 'local';
  settingVcs.value = settings.version_control || 'github';
  settingCliPlatforms.querySelectorAll('.repo-chip').forEach((chip) => {
    const on = (settings.cli_platforms || []).includes(chip.dataset.cli);
    chip.classList.toggle('on', on);
  });
  settingsModal.hidden = false;
}

function closeSettingsModal() {
  settingsModal.hidden = true;
}

async function saveSettings() {
  const platforms = Array.from(settingCliPlatforms.querySelectorAll('.repo-chip.on'))
    .map((c) => c.dataset.cli);
  if (!platforms.length) {
    // keep at least one
    platforms.push('claude');
  }
  settings = {
    ticketing: settingTicketing.value,
    version_control: settingVcs.value,
    cli_platforms: platforms
  };
  settingsModal.hidden = true;
  if (hasTauri()) {
    try {
      await invoke('save_settings', { settings });
    } catch (e) {
      console.warn('save_settings failed', e);
    }
  }
  renderAgentOptions();
  applyMode();
  // Ticket provider may have changed — reload tickets from the new provider.
  await loadTickets();
  if (tickets.length) await selectTicket(tickets[0].id);
}

const MOCK_TICKETS = [
  { id: 'ENG-412', title: 'Fix auth token refresh race', status: 'in_progress', provider: 'localmarkdown' },
  { id: 'ENG-418', title: 'Add rate limit to login endpoint', status: 'in_progress', provider: 'localmarkdown' },
  { id: 'ENG-421', title: 'Migrate session cookies to SameSite=Lax', status: 'to_do', provider: 'localmarkdown' },
  { id: 'ENG-425', title: 'Passwordless email link expiry', status: 'in_progress', provider: 'localmarkdown' },
  { id: 'ENG-430', title: 'Audit log for admin role changes', status: 'to_do', provider: 'localmarkdown' },
  { id: 'ENG-433', title: 'Update OAuth provider docs', status: 'to_do', provider: 'localmarkdown' }
];

let tickets = [];
let selectedId = null;
let selectedSessionId = null;
let liveSessionId = null;
let currentFilter = 'all';
const sessionStates = {}; // session_id -> state
const ticketMeta = {};     // ticket_id -> { agent, state }

const hasTauri = () => window.__TAURI__ && window.__TAURI__.invoke;
const invoke = (cmd, args) => window.__TAURI__.invoke(cmd, args);

// ---------------------------------------------------------------- data

async function loadTickets() {
  if (hasTauri()) {
    try {
      const t = await invoke('fetch_tickets');
      tickets = Array.isArray(t) && t.length ? t : MOCK_TICKETS;
    } catch (e) {
      console.warn('fetch_tickets failed, using sample data', e);
      tickets = MOCK_TICKETS;
    }
  } else {
    tickets = MOCK_TICKETS;
  }
  seedMeta();
  renderTickets();
  renderSprint();
}

function seedMeta() {
  const agents = (settings.cli_platforms && settings.cli_platforms.length)
    ? settings.cli_platforms
    : ['claude'];
  tickets.forEach((t, i) => {
    if (!ticketMeta[t.id]) {
      ticketMeta[t.id] = {
        agent: agents[i % agents.length],
        state: 'idle'
      };
    }
  });
}

async function restoreSessions() {
  if (!hasTauri()) return;
  try {
    const sessions = await invoke('restore_sessions', { db_path: './holdpoint.db' });
    if (Array.isArray(sessions)) {
      sessions.forEach((s) => {
        if (s.session_id) sessionStates[s.session_id] = s.state;
      });
    }
  } catch (e) {
    console.warn('restore_sessions failed', e);
  }
}

// ---------------------------------------------------------------- state display

function stateDisplay(state) {
  switch (state) {
    case 'needs_approval': return { cls: 'amber', label: 'Needs you' };
    case 'running': return { cls: 'blue', label: 'Working' };
    default: return { cls: 'gray', label: 'Idle' };
  }
}

function holdingCount() {
  return Object.values(ticketMeta).filter((m) => m.state === 'needs_approval').length;
}

// ---------------------------------------------------------------- render

function renderSprint() {
  const total = tickets.length;
  const done = tickets.filter((t) => (t.status || '').toLowerCase() === 'done').length;
  doneCountEl.textContent = `${done} of ${total} done`;
  progressFillEl.style.width = total ? `${Math.round((done / total) * 100)}%` : '0%';
}

function renderTickets() {
  const filtered = tickets.filter((t) => {
    const st = (ticketMeta[t.id] || {}).state || 'idle';
    if (currentFilter === 'working') return st === 'running';
    if (currentFilter === 'needs') return st === 'needs_approval';
    return true;
  });

  queueEmptyEl.hidden = filtered.length > 0;

  ticketListEl.innerHTML = filtered.map((t) => {
    const meta = ticketMeta[t.id] || { agent: 'claude', state: 'idle' };
    const sd = stateDisplay(meta.state);
    return `
      <li class="ticket-card ${t.id === selectedId ? 'selected' : ''}" data-id="${t.id}">
        <div class="card-top">
          <span class="tid">${t.id}</span>
          <span class="dot ${sd.cls}"></span>
        </div>
        <div class="card-title">${escapeHtml(t.title)}</div>
        <div class="card-bottom">
          <span class="agent-chip">${meta.agent}</span>
          <span class="state-label ${sd.cls}">${sd.label}</span>
        </div>
      </li>
    `;
  }).join('');

  ticketListEl.querySelectorAll('.ticket-card').forEach((card) => {
    card.addEventListener('click', () => selectTicket(card.dataset.id));
  });

  holdingCountEl.textContent = String(holdingCount());
  renderSprint();
}

// ---------------------------------------------------------------- terminal

const terminalLines = [];

function termReset() {
  terminalLines.length = 0;
  terminalEl.innerHTML = '';
}

function termLine(text, cls = '') {
  terminalLines.push({ text, cls });
  const div = document.createElement('div');
  if (cls) div.className = cls;
  div.textContent = text;
  terminalEl.appendChild(div);
  terminalEl.scrollTop = terminalEl.scrollHeight;
}

function termCursor() {
  const div = document.createElement('div');
  div.className = 'line-muted';
  div.innerHTML = '<span class="cursor"></span>';
  terminalEl.appendChild(div);
  terminalEl.scrollTop = terminalEl.scrollHeight;
}

// ---------------------------------------------------------------- actions

async function loadRepos() {
  if (hasTauri()) {
    try {
      const r = await invoke('list_repos');
      availableRepos = Array.isArray(r) ? r : [];
    } catch (e) {
      console.warn('list_repos failed', e);
      availableRepos = [];
    }
  } else {
    availableRepos = ['.'];
  }
}

function renderRepoChips(ticket) {
  if (!availableRepos.length) { repoChipsEl.innerHTML = ''; return; }
  const assigned = (ticket && ticket.repos) || [];
  repoChipsEl.innerHTML = '<span class="repo-label">REPOS</span>' + availableRepos.map((r) => {
    const on = assigned.includes(r);
    return `<button class="repo-chip ${on ? 'on' : ''}" data-repo="${escapeHtml(r)}"><span class="tick">✓</span>${escapeHtml(r)}</button>`;
  }).join('');
  repoChipsEl.querySelectorAll('.repo-chip').forEach((btn) => {
    btn.addEventListener('click', () => toggleRepo(ticket.id, btn.dataset.repo));
  });
}

async function toggleRepo(ticketId, repo) {
  const t = tickets.find((x) => x.id === ticketId);
  if (!t) return;
  let repos = t.repos ? [...t.repos] : [];
  if (repos.includes(repo)) repos = repos.filter((r) => r !== repo);
  else repos.push(repo);
  t.repos = repos;
  renderRepoChips(t);
  if (hasTauri()) {
    try {
      await invoke('set_ticket_repos', { id: ticketId, repos });
    } catch (e) {
      console.warn('set_ticket_repos failed', e);
    }
  }
}

function openNewTicketModal() {
  newTicketTitle.value = '';
  newTicketDesc.value = '';
  newTicketRepos.innerHTML = availableRepos.map((r) =>
    `<label class="repo-chip on" data-repo="${escapeHtml(r)}"><span class="tick">✓</span>${escapeHtml(r)}</label>`
  ).join('');
  newTicketRepos.querySelectorAll('.repo-chip').forEach((chip) => {
    chip.addEventListener('click', (e) => { e.preventDefault(); chip.classList.toggle('on'); });
  });
  newTicketModal.hidden = false;
  newTicketTitle.focus();
}

function closeNewTicketModal() {
  newTicketModal.hidden = true;
}

async function createNewTicket() {
  const title = newTicketTitle.value.trim();
  if (!title) return;
  const desc = newTicketDesc.value.trim();
  const repos = Array.from(newTicketRepos.querySelectorAll('.repo-chip.on')).map((c) => c.dataset.repo);

  if (hasTauri()) {
    try {
      const created = await invoke('create_ticket', { title, description: desc, repos });
      newTicketModal.hidden = true;
      await loadTickets();
      await selectTicket(created.id);
      return;
    } catch (e) {
      console.warn('create_ticket failed', e);
    }
  }
  // Fallback (non-Tauri)
  newTicketModal.hidden = true;
  const id = 'LOCAL-' + String(tickets.length + 1).padStart(3, '0');
  tickets.unshift({ id, title, status: 'to_do', provider: 'localmarkdown', repos });
  seedMeta();
  renderTickets();
  await selectTicket(id);
}

async function selectTicket(id) {
  selectedId = id;
  selectedSessionId = null;
  const t = tickets.find((x) => x.id === id);
  if (!t) return;

  ticketTitleEl.textContent = `${t.id} · ${t.title}`;
  ticketPathEl.textContent = `../.holdpoint-worktrees/feat/${t.id}-${slugify(t.title)}`;

  termReset();
  renderTickets();
  renderRepoChips(t);

  await spawnAndStream(t);
}

async function spawnAndStream(t) {
  const meta = ticketMeta[t.id] || (ticketMeta[t.id] = { agent: 'claude', state: 'idle' });
  // The composer dropdown decides which enabled CLI runs this ticket.
  const agent = (agentSelect && agentSelect.value) || meta.agent;
  meta.agent = agent;

  termLine(`$ ${agent} --allowedTools "Edit,Write,Bash(git diff:*)"`, 'line-muted');
  termLine(`Reading ticket ${t.id} from ${(t.provider || 'local').replace('localmarkdown', 'markdown')}…`, 'line-bright');
  termLine(`Branch: feat/${t.id}-${slugify(t.title)} (worktree ready)`, 'line-bright');
  termLine('✓ Bootstrap: .env copied · node_modules linked · APP_PORT=4100', 'line-ok');

  // Spawn via Tauri if available
  let spawnRes = null;
  if (hasTauri()) {
    try {
      const res = await invoke('spawn_agent', {
        ticket_id: t.id,
        ticket_title: t.title,
        agent,
        repos: t.repos || []
      });
      spawnRes = res;
      selectedSessionId = res.session_id;
      sessionStates[res.session_id] = res.state;
      meta.state = res.state;
      if (res.worktrees && res.worktrees.length) {
        res.worktrees.forEach((w) => termLine(`✓ worktree ${w.repo}: ${w.path}`, 'line-ok'));
      }
      if (res.worktree_error) {
        termLine(`! worktree: ${res.worktree_error}`, 'line-warn');
      }
      renderTickets();
    } catch (e) {
      console.warn('spawn_agent failed', e);
    }
  }

  // Real PTY: output arrives via the `pty-output` event listener.
  if (spawnRes && spawnRes.live) {
    liveSessionId = spawnRes.session_id;
    termLine(`› live PTY session started (${agent})`, 'line-ok');
    return;
  }
  if (spawnRes && spawnRes.spawn_error) {
    termLine(`! spawn failed: ${spawnRes.spawn_error} — showing simulated output`, 'line-warn');
  }

  const narrative = [
    `Found issue in ${slugify(t.title)}: edge case not handled.`,
    'Proposed change: serialize the operation with a single in-flight promise.',
    `? Approve edit to src/${slugify(t.title).slice(0, 20)}.ts (+18 −6)? [y/N]`
  ];

  // Simulated PTY chunks driving the attention state machine
  const chunks = [
    { text: narrative[0], state: 'running' },
    { text: narrative[1], state: 'running' },
    { text: narrative[2], state: 'needs_approval' }
  ];

  for (const ch of chunks) {
    if (hasTauri() && selectedSessionId) {
      try {
        const state = await invoke('stream_pty_output', {
          session_id: selectedSessionId,
          chunk: ch.text + '\n',
          agent
        });
        meta.state = state;
        sessionStates[selectedSessionId] = state;
        renderTickets();
        termLine(ch.text, ch.state === 'needs_approval' ? 'line-warn' : 'line-bright');
        await sleep(350);
        continue;
      } catch (e) {
        console.warn('stream_pty_output failed', e);
      }
    }
    // Fallback (non-Tauri): animate locally
    meta.state = ch.state;
    renderTickets();
    termLine(ch.text, ch.state === 'needs_approval' ? 'line-warn' : 'line-bright');
    await sleep(400);
  }
  termCursor();
}

function slugify(s) {
  return String(s)
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 32);
}

async function sendToAgent() {
  const text = agentInputEl.value.trim();
  if (!text || !selectedId) return;
  agentInputEl.value = '';
  termLine(`› ${text}`, 'line-bright');
  const meta = ticketMeta[selectedId] || { agent: 'claude', state: 'idle' };

  // Live PTY: forward the message to the running process stdin.
  if (hasTauri() && liveSessionId && liveSessionId === selectedSessionId) {
    try {
      await invoke('send_pty_input', { session_id: selectedSessionId, data: text + '\n' });
      return;
    } catch (e) {
      console.warn('send_pty_input failed', e);
    }
  }

  if (hasTauri() && selectedSessionId) {
    try {
      const state = await invoke('stream_pty_output', {
        session_id: selectedSessionId,
        chunk: text + '\n',
        agent: meta.agent
      });
      meta.state = state;
      renderTickets();
    } catch (e) {
      console.warn('stream_pty_output failed', e);
    }
  } else {
    meta.state = 'running';
    renderTickets();
  }
  termCursor();
}

async function approve() {
  if (!selectedId) return;
  // Live PTY: send approval keystroke to the process.
  if (hasTauri() && liveSessionId && liveSessionId === selectedSessionId) {
    try {
      await invoke('send_pty_input', { session_id: selectedSessionId, data: 'y\n' });
      termLine('✓ approved — sent to process', 'line-ok');
      return;
    } catch (e) {
      console.warn('approve send_pty_input failed', e);
    }
  }
  if (hasTauri() && selectedSessionId) {
    try {
      const state = await invoke('stream_pty_output', {
        session_id: selectedSessionId,
        chunk: 'y\n',
        agent: (ticketMeta[selectedId] || {}).agent || 'claude'
      });
      ticketMeta[selectedId].state = state;
      renderTickets();
      termLine('✓ approved — continuing', 'line-ok');
      return;
    } catch (e) {
      console.warn('approve failed', e);
    }
  }
  ticketMeta[selectedId].state = 'running';
  renderTickets();
  termLine('✓ approved — continuing', 'line-ok');
}

async function restartAgent() {
  if (!selectedId) return;
  const t = tickets.find((x) => x.id === selectedId);
  if (!t) return;
  termReset();
  liveSessionId = null;
  ticketMeta[t.id].state = 'idle';
  renderTickets();
  await spawnAndStream(t);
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

// Append raw text (from a live PTY) to the terminal.
function termAppend(text) {
  const span = document.createElement('span');
  span.textContent = text;
  terminalEl.appendChild(span);
  terminalEl.scrollTop = terminalEl.scrollHeight;
}

// Listen for real PTY output events emitted by the backend.
async function setupPtyListener() {
  if (!hasTauri() || !window.__TAURI__.event) return;
  try {
    await window.__TAURI__.event.listen('pty-output', (ev) => {
      const payload = ev && ev.payload ? ev.payload : ev;
      if (!payload) return;
      if (payload.session_id && payload.session_id !== (liveSessionId || selectedSessionId)) return;
      if (payload.chunk) termAppend(payload.chunk);
      if (payload.state) {
        const meta = ticketMeta[payload.session_id];
        if (meta) meta.state = payload.state;
        renderTickets();
      }
    });
  } catch (e) {
    console.warn('pty listener failed', e);
  }
}

// ---------------------------------------------------------------- wiring

filterTabsEl.addEventListener('click', (e) => {
  const tab = e.target.closest('.tab');
  if (!tab) return;
  currentFilter = tab.dataset.filter;
  filterTabsEl.querySelectorAll('.tab').forEach((x) => x.classList.toggle('active', x === tab));
  renderTickets();
});

agentInputEl.addEventListener('keydown', (e) => {
  if (e.key === 'Enter') sendToAgent();
});

el('approve-btn').addEventListener('click', approve);
el('restart-btn').addEventListener('click', restartAgent);
el('diff-btn').addEventListener('click', () => termLine('› diff viewer not wired yet', 'line-muted'));

addTicketBtn.addEventListener('click', openNewTicketModal);
el('new-ticket-cancel').addEventListener('click', closeNewTicketModal);
el('new-ticket-create').addEventListener('click', createNewTicket);
newTicketTitle.addEventListener('keydown', (e) => { if (e.key === 'Enter') createNewTicket(); });
newTicketModal.addEventListener('click', (e) => { if (e.target === newTicketModal) closeNewTicketModal(); });

settingsBtn.addEventListener('click', openSettingsModal);
el('settings-cancel').addEventListener('click', closeSettingsModal);
el('settings-save').addEventListener('click', saveSettings);
settingsModal.addEventListener('click', (e) => { if (e.target === settingsModal) closeSettingsModal(); });
settingCliPlatforms.addEventListener('click', (e) => {
  const chip = e.target.closest('.repo-chip');
  if (!chip) return;
  e.preventDefault();
  chip.classList.toggle('on');
});

// ---------------------------------------------------------------- init

(async () => {
  renderTickets();
  await setupPtyListener();
  await loadRepos();
  await loadSettings();
  applyMode();
  await loadTickets();
  await restoreSessions();
  if (tickets.length) {
    await selectTicket(tickets[0].id);
  }
})();

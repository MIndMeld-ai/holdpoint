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
const settingReposDir = el('setting-repos-dir');
const soloSprintsRow = el('solo-sprints-row');
const soloSprintsToggle = el('solo-sprints-toggle');
const sprintSection = el('sprint-section');
const sprintSelect = el('sprint-select');
const sprintDatesEl = el('sprint-dates');
const newTicketHeading = el('new-ticket-heading');
const newTicketSprintRow = el('new-ticket-sprint-row');
const newTicketSprint = el('new-ticket-sprint');
const newTicketSizing = el('new-ticket-sizing');
const newTicketComponents = el('new-ticket-components');
const newTicketCli = el('new-ticket-cli');
const agentSelect = el('agent-select');

// Sprint management
const manageSprintsBtn = el('manage-sprints-btn');
const sprintsModal = el('sprints-modal');
const sprintManageList = el('sprint-manage-list');
const sprintFormHeading = el('sprint-form-heading');
const sprintNameInput = el('sprint-name-input');
const sprintStartInput = el('sprint-start');
const sprintEndInput = el('sprint-end');
const sprintStateSelect = el('sprint-state');
const sprintSaveBtn = el('sprint-save-btn');

const AGENT_LABELS = {
  claude: 'Claude Code',
  codex: 'Codex CLI',
  gemini: 'Google Gemini',
  copilot: 'GitHub Copilot',
  opencode: 'OpenCode'
};

let availableRepos = [];
let settings = {
  ticketing: 'local',
  version_control: 'github',
  cli_platforms: ['claude', 'codex', 'opencode'],
  solo_sprints: false,
  repos_dir: ''
};

// Solo (local markdown) vs. enterprise (tracked provider) changes the sidebar:
// "task" wording instead of "ticket", and sprints only when opted in.
function applyMode() {
  const solo = (settings.ticketing || 'local') === 'local';
  const showSprints = !solo || !!settings.solo_sprints;
  if (sprintSection) sprintSection.hidden = !showSprints;
  if (newTicketSprintRow) newTicketSprintRow.hidden = !showSprints;
  if (addTicketBtn) addTicketBtn.textContent = solo ? '+ New task' : '+ Add ticket';
  if (newTicketHeading) newTicketHeading.textContent = solo ? 'New task' : 'New ticket';
  if (queueEmptyEl) {
    queueEmptyEl.innerHTML = solo
      ? '<p>No tasks yet.</p><p>Create your first task to get started.</p>'
      : '<p>No tickets found.</p><p>Add markdown tickets to <code>tickets/</code>.</p>';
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
  if (settingReposDir) settingReposDir.value = settings.repos_dir || '';
  settingCliPlatforms.querySelectorAll('.repo-chip').forEach((chip) => {
    const on = (settings.cli_platforms || []).includes(chip.dataset.cli);
    chip.classList.toggle('on', on);
  });
  syncSoloSprintsRow();
  settingsModal.hidden = false;
}

/** The "Group tasks into sprints" toggle only makes sense in solo mode. */
function syncSoloSprintsRow() {
  if (!soloSprintsRow || !soloSprintsToggle) return;
  soloSprintsRow.hidden = settingTicketing.value !== 'local';
  soloSprintsToggle.classList.toggle('on', !!settings.solo_sprints);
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
    cli_platforms: platforms,
    solo_sprints: !!(soloSprintsToggle && soloSprintsToggle.classList.contains('on')),
    repos_dir: (settingReposDir && settingReposDir.value.trim()) || ''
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
  // Provider, sprints, and the repo list may all have changed.
  await loadRepos();
  await loadSprints();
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
let sprints = [];
let selectedSprintId = null; // null = all tickets
let sprintsEditable = false;  // full CRUD only on the local provider
let editingSprintId = null;    // sprint form: null = creating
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

// ---------------------------------------------------------------- sprints

async function loadSprints() {
  if (hasTauri()) {
    try {
      const s = await invoke('fetch_sprints');
      sprints = Array.isArray(s) ? s : [];
    } catch (e) {
      console.warn('fetch_sprints failed', e);
      sprints = [];
    }
    try {
      sprintsEditable = await invoke('sprint_management_supported');
    } catch (e) {
      sprintsEditable = false;
    }
  } else {
    // Fallback (non-Tauri) behaves like local mode; keep any sprints added
    // in this session so the mock CRUD flow works.
    sprintsEditable = true;
  }
  // Default the selection to the active sprint (per user: "current sprint is default").
  const stillThere = sprints.some((s) => s.id === selectedSprintId);
  if (!stillThere) {
    const active = sprints.find((s) => s.state === 'active');
    selectedSprintId = active ? active.id : null;
  }
  renderSprintSelect();
  renderTickets();
  renderSprint();
}

function renderSprintSelect() {
  if (!sprintSelect) return;
  const options = ['<option value="">All tickets</option>']
    .concat(sprints.map((s) => {
      const state = s.state === 'active' ? '' : (s.state === 'future' ? ' · upcoming' : ' · closed');
      return `<option value="${escapeHtml(s.id)}">${escapeHtml(s.name)}${state}</option>`;
    }));
  sprintSelect.innerHTML = options.join('');
  sprintSelect.value = selectedSprintId || '';
}

function formatSprintDates(sprint) {
  const fmt = (d) => {
    if (!d) return null;
    const dt = new Date(String(d).length === 10 ? d + 'T00:00:00' : d);
    if (isNaN(dt)) return null;
    return dt.toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
  };
  const start = sprint ? fmt(sprint.start_date) : null;
  const end = sprint ? fmt(sprint.end_date) : null;
  if (start && end) return `${start} – ${end}`;
  if (end) return `ends ${end}`;
  return '—';
}

/** Tickets visible under the current sprint selection (unassigned tickets stay visible). */
function sprintFiltered(all) {
  if (!selectedSprintId) return all;
  return all.filter((t) => !t.sprint || t.sprint === selectedSprintId);
}

// ------------------------------------------------------- sprint management

const SPRINT_STATE_LABELS = { active: 'Active', future: 'Upcoming', closed: 'Closed' };

function openSprintsModal() {
  resetSprintForm();
  renderSprintManageList();
  sprintsModal.hidden = false;
  sprintNameInput.focus();
}

function closeSprintsModal() {
  sprintsModal.hidden = true;
}

function resetSprintForm() {
  editingSprintId = null;
  sprintFormHeading.textContent = 'NEW SPRINT';
  sprintSaveBtn.textContent = 'Add sprint';
  sprintNameInput.value = '';
  sprintStartInput.value = '';
  sprintEndInput.value = '';
  sprintStateSelect.value = 'active';
}

function renderSprintManageList(message) {
  if (!sprintManageList) return;
  if (message) {
    sprintManageList.innerHTML = `<li class="sprints-empty">${escapeHtml(message)}</li>`;
    return;
  }
  if (!sprints.length) {
    sprintManageList.innerHTML = '<li class="sprints-empty">No sprints yet.</li>';
    return;
  }
  const canEdit = sprintsEditable;
  sprintManageList.innerHTML = sprints.map((s) => `
    <li class="sprint-manage-row" data-id="${escapeHtml(s.id)}">
      <span class="sprint-manage-name">${escapeHtml(s.name)}</span>
      <span class="sprint-state-badge ${s.state}">${SPRINT_STATE_LABELS[s.state] || s.state}</span>
      <span class="sprint-manage-dates">${escapeHtml(formatSprintDates(s))}</span>
      ${canEdit ? `
        <button class="mini-btn edit" title="Edit">✎</button>
        <button class="mini-btn danger delete" title="Delete">✕</button>
      ` : ''}
    </li>
  `).join('');
  if (canEdit) {
    sprintManageList.querySelectorAll('.mini-btn.edit').forEach((btn) => {
      btn.addEventListener('click', () => {
        const row = btn.closest('.sprint-manage-row');
        editSprint(row.dataset.id);
      });
    });
    sprintManageList.querySelectorAll('.mini-btn.delete').forEach((btn) => {
      btn.addEventListener('click', () => deleteSprintArmed(btn));
    });
  }
}

function editSprint(id) {
  const s = sprints.find((x) => x.id === id);
  if (!s) return;
  editingSprintId = id;
  sprintFormHeading.textContent = `EDIT · ${s.name}`;
  sprintSaveBtn.textContent = 'Save changes';
  sprintNameInput.value = s.name;
  sprintStartInput.value = s.start_date ? String(s.start_date).slice(0, 10) : '';
  sprintEndInput.value = s.end_date ? String(s.end_date).slice(0, 10) : '';
  sprintStateSelect.value = s.state || 'active';
  sprintNameInput.focus();
}

/** Two-click delete: first click arms the button, second click removes. */
function deleteSprintArmed(btn) {
  if (btn.classList.contains('armed')) {
    const row = btn.closest('.sprint-manage-row');
    doDeleteSprint(row.dataset.id);
    return;
  }
  btn.classList.add('armed');
  btn.textContent = 'Sure?';
  setTimeout(() => {
    btn.classList.remove('armed');
    btn.textContent = '✕';
  }, 2500);
}

async function doDeleteSprint(id) {
  if (hasTauri()) {
    try {
      await invoke('delete_sprint', { id });
    } catch (e) {
      console.warn('delete_sprint failed', e);
      renderSprintManageList(`Delete failed: ${e}`);
      return;
    }
  } else {
    sprints = sprints.filter((s) => s.id !== id);
  }
  await loadSprints();
  renderSprintManageList();
}

async function saveSprint() {
  const name = sprintNameInput.value.trim();
  if (!name) return;
  const startDate = sprintStartInput.value || null;
  const endDate = sprintEndInput.value || null;
  const state = sprintStateSelect.value;

  if (editingSprintId) {
    const sprint = {
      id: editingSprintId,
      name,
      state,
      start_date: startDate,
      end_date: endDate
    };
    if (hasTauri()) {
      try {
        await invoke('update_sprint', { sprint });
      } catch (e) {
        console.warn('update_sprint failed', e);
        renderSprintManageList(`Update failed: ${e}`);
        return;
      }
    }
  } else {
    if (hasTauri()) {
      try {
        await invoke('create_sprint', {
          name,
          start_date: startDate,
          end_date: endDate,
          state
        });
      } catch (e) {
        console.warn('create_sprint failed', e);
        renderSprintManageList(`Create failed: ${e}`);
        return;
      }
    } else {
      sprints.push({
        id: 'sprint-' + (sprints.length + 1),
        name,
        state,
        start_date: startDate,
        end_date: endDate
      });
    }
  }
  resetSprintForm();
  await loadSprints();
  renderSprintManageList();
  sprintNameInput.focus();
}

function seedMeta() {
  const agents = (settings.cli_platforms && settings.cli_platforms.length)
    ? settings.cli_platforms
    : ['claude'];
  tickets.forEach((t, i) => {
    if (!ticketMeta[t.id]) {
      ticketMeta[t.id] = {
        // A ticket's stored CLI choice wins; otherwise cycle the enabled platforms.
        agent: t.agent || agents[i % agents.length],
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
  const sprint = sprints.find((s) => s.id === selectedSprintId) || null;
  if (sprintDatesEl) sprintDatesEl.textContent = formatSprintDates(sprint);
  const inSprint = sprintFiltered(tickets);
  const total = inSprint.length;
  const done = inSprint.filter((t) => (t.status || '').toLowerCase() === 'done').length;
  doneCountEl.textContent = `${done} of ${total} done`;
  progressFillEl.style.width = total ? `${Math.round((done / total) * 100)}%` : '0%';
}

function renderTickets() {
  const filtered = sprintFiltered(tickets).filter((t) => {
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
          ${t.sizing ? `<span class="size-chip">${escapeHtml(t.sizing)}</span>` : ''}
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
  newTicketComponents.value = '';
  newTicketSizing.value = '';

  // Sprint select: default to the current sprint selection.
  if (newTicketSprint) {
    newTicketSprint.innerHTML = ['<option value="">No sprint</option>']
      .concat(sprints.map((s) => `<option value="${escapeHtml(s.id)}">${escapeHtml(s.name)}</option>`))
      .join('');
    newTicketSprint.value = selectedSprintId || '';
  }

  // CLI select: enabled platforms (multi-CLI users choose per ticket).
  if (newTicketCli) {
    const platforms = (settings.cli_platforms && settings.cli_platforms.length)
      ? settings.cli_platforms
      : ['claude'];
    newTicketCli.innerHTML = ['<option value="">Default</option>']
      .concat(platforms.map((p) => `<option value="${p}">${AGENT_LABELS[p] || p}</option>`))
      .join('');
    if (agentSelect && agentSelect.value) newTicketCli.value = agentSelect.value;
  }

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
  const components = newTicketComponents.value
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
  const sizing = newTicketSizing.value || null;
  const sprint = (newTicketSprint && newTicketSprint.value) || null;
  const agent = (newTicketCli && newTicketCli.value) || null;

  if (hasTauri()) {
    try {
      const created = await invoke('create_ticket', {
        title,
        description: desc,
        repos,
        components,
        sizing,
        sprint,
        agent
      });
      newTicketModal.hidden = true;
      await loadTickets();
      await selectTicket(created.id);
      return;
    } catch (e) {
      console.warn('create_ticket failed', e);
      termLine(`! create ticket failed: ${e}`, 'line-warn');
    }
  }
  // Fallback (non-Tauri)
  newTicketModal.hidden = true;
  const id = 'LOCAL-' + String(tickets.length + 1).padStart(3, '0');
  tickets.unshift({ id, title, status: 'to_do', provider: 'localmarkdown', repos, sprint, sizing, components, agent });
  seedMeta();
  renderTickets();
  await selectTicket(id);
}

async function selectTicket(id) {
  selectedId = id;
  selectedSessionId = null;
  const t = tickets.find((x) => x.id === id);
  if (!t) return;

  // A ticket's stored CLI choice drives the composer selector.
  if (agentSelect && t.agent) {
    if (Array.from(agentSelect.options).some((o) => o.value === t.agent)) {
      agentSelect.value = t.agent;
    }
  }
  const meta = ticketMeta[t.id];
  if (meta && t.agent) meta.agent = t.agent;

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

// Strip ANSI escape sequences so live CLI output stays readable in the pane.
function stripAnsi(s) {
  return s
    .replace(/\x1b\[[0-9;?]*[a-zA-Z]/g, '')   // CSI sequences (colors, cursor)
    .replace(/\x1b\][^\x07]*(\x07|\x1b\\)/g, '') // OSC sequences (window titles)
    .replace(/[\x00-\x08\x0b\x0c\x0e-\x1f]/g, ''); // other control chars
}

// Append raw text (from a live PTY) to the terminal.
function termAppend(text) {
  const span = document.createElement('span');
  span.textContent = stripAnsi(text);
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

// Sprint selection filters the ticket queue; dates/progress update live.
if (sprintSelect) {
  sprintSelect.addEventListener('change', () => {
    selectedSprintId = sprintSelect.value || null;
    renderTickets();
    renderSprint();
  });
}

// Sprint management modal.
if (manageSprintsBtn) manageSprintsBtn.addEventListener('click', openSprintsModal);
if (sprintSaveBtn) sprintSaveBtn.addEventListener('click', saveSprint);
el('sprints-close').addEventListener('click', closeSprintsModal);
sprintsModal.addEventListener('click', (e) => { if (e.target === sprintsModal) closeSprintsModal(); });
sprintNameInput.addEventListener('keydown', (e) => { if (e.key === 'Enter') saveSprint(); });

// Changing the composer CLI stores it as this ticket's preferred agent.
if (agentSelect) {
  agentSelect.addEventListener('change', async () => {
    if (!selectedId || !agentSelect.value) return;
    const t = tickets.find((x) => x.id === selectedId);
    if (t) t.agent = agentSelect.value;
    const meta = ticketMeta[selectedId];
    if (meta) meta.agent = agentSelect.value;
    if (hasTauri()) {
      try {
        await invoke('set_ticket_agent', { id: selectedId, agent: agentSelect.value });
      } catch (e) {
        console.warn('set_ticket_agent failed', e);
      }
    }
    renderTickets();
  });
}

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

// Solo sprint toggle: chip toggles, ticketing select shows/hides the row.
if (soloSprintsToggle) {
  soloSprintsToggle.addEventListener('click', (e) => {
    e.preventDefault();
    soloSprintsToggle.classList.toggle('on');
  });
}
settingTicketing.addEventListener('change', syncSoloSprintsRow);

// ---------------------------------------------------------------- init

(async () => {
  renderTickets();
  await setupPtyListener();
  await loadRepos();
  await loadSettings();
  applyMode();
  await loadSprints();
  await loadTickets();
  await restoreSessions();
  if (tickets.length) {
    await selectTicket(tickets[0].id);
  }
})();

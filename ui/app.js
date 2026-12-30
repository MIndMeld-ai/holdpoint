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
const filterTabsEl = el('filter-tabs');
const repoSummaryEl = el('repo-summary');
const addTicketBtn = el('add-ticket-btn');
const newTicketModal = el('new-ticket-modal');
const newTicketTitle = el('new-ticket-title');
const newTicketDesc = el('new-ticket-desc');
const newTicketRepos = el('new-ticket-repos');
const repoPicker = el('new-ticket-repo-picker');
const repoSearch = el('new-ticket-repo-search');
const repoOptionsEl = el('new-ticket-repo-options');
const selectedTaskRepos = new Set();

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
let workspaceRepo = '.';
let settings = {
  ticketing: 'local',
  version_control: 'github',
  cli_platforms: ['claude', 'codex'],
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
  const platforms = [...new Set([
    ...(settings.cli_platforms?.length ? settings.cli_platforms : ['claude']),
    ...[...taskSessions.values()].filter((s) => s.state === 'running').map((s) => s.agent)
  ])];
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
      if (typeof s?.workspace_repo === 'string') workspaceRepo = s.workspace_repo;
    } catch (e) {
      console.warn('get_settings failed', e);
    }
  }
  renderAgentOptions();
  applyMode();
}

function openSettingsModal() {
  el('settings-error').textContent = '';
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
  const nextSettings = {
    ticketing: settingTicketing.value,
    version_control: settingVcs.value,
    cli_platforms: platforms,
    solo_sprints: !!(soloSprintsToggle && soloSprintsToggle.classList.contains('on')),
    repos_dir: (settingReposDir && settingReposDir.value.trim()) || ''
  };
  if (hasTauri()) {
    try {
      await invoke('save_settings', { settings: nextSettings });
    } catch (e) {
      console.warn('save_settings failed', e);
      el('settings-error').textContent = `Could not save settings: ${e}`;
      return;
    }
  }
  settings = nextSettings;
  settingsModal.hidden = true;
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
let terminalWorkspace;
let diffViewer;
const taskSessions = new Map();
let currentFilter = 'all';
const ticketMeta = {};     // ticket_id -> { agent, state }

const hasTauri = () => !!window.__TAURI__?.core?.invoke;
const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);

// ---------------------------------------------------------------- data

async function loadTickets() {
  if (hasTauri()) {
    try {
      const t = await invoke('fetch_tickets');
      tickets = Array.isArray(t) ? t : [];
    } catch (e) {
      termLine(`Could not load tasks: ${e}`);
      tickets = [];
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
        await invoke('create_sprint', { draft: {
          name,
          start_date: startDate,
          end_date: endDate,
          state
        } });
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
  tickets.forEach((t) => {
    if (!ticketMeta[t.id]) {
      ticketMeta[t.id] = {
        // A ticket's stored CLI choice wins; otherwise use the first enabled platform.
        agent: t.agent || agents[0],
        state: 'idle'
      };
    }
  });
}

async function restoreSessions() {
  if (!hasTauri()) return;
  try {
    const sessions = await invoke('restore_sessions');
    // Prefer current live sessions over historical records.
    for (const s of sessions) {
      if (!taskSessions.has(s.ticket_id)) taskSessions.set(s.ticket_id, s);
    }
  } catch (e) { termLine(`Could not restore sessions: ${e}`); }
}

// ---------------------------------------------------------------- state display

function stateDisplay(state) {
  switch (state) {
    case 'needs_approval': return { cls: 'amber', label: 'Needs you' };
    case 'running': return { cls: 'blue', label: 'Running' };
    case 'exited': return { cls: 'gray', label: 'Exited' };
    case 'stopped': return { cls: 'gray', label: 'Stopped' };
    case 'interrupted': return { cls: 'amber', label: 'Restart needed' };
    case 'error': return { cls: 'amber', label: 'Error' };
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

function termLine(text) {
  const notice = el('terminal-notice');
  notice.textContent = text;
  notice.hidden = false;
}

function sessionUpdated(session) {
  const old = taskSessions.get(session.ticket_id);
  taskSessions.set(session.ticket_id, session);
  const meta = ticketMeta[session.ticket_id] || (ticketMeta[session.ticket_id] = {});
  meta.agent = session.agent; meta.state = session.state;
  if (session.ticket_id === selectedId) {
    ticketPathEl.textContent = session.worktree_path;
    agentSelect.disabled = session.state === 'running';
    if (agentSelect.disabled) agentSelect.value = session.agent;
    el('stop-btn').disabled = session.state !== 'running';
    if (session.error && session.error !== old?.error) termLine(session.error);
  }
  if (!old || old.state !== session.state || old.agent !== session.agent) renderTickets();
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

function normalizedRepo(repo) {
  return repo === '.' ? workspaceRepo : repo;
}

function repoName(repo) {
  const path = normalizedRepo(repo);
  return path === '.' ? 'Current workspace' : path.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || path;
}

function renderRepoSummary(ticket) {
  const assigned = [...new Set((ticket.repos?.length ? ticket.repos : ['.']).map(normalizedRepo))];
  if (assigned.length === 1) {
    repoSummaryEl.innerHTML = `<span class="assigned-repo" title="${escapeHtml(assigned[0])}">${escapeHtml(repoName(assigned[0]))}</span>`;
    return;
  }
  repoSummaryEl.innerHTML = `<details class="assigned-repos">
    <summary>${assigned.length} repositories</summary>
    <ul>${assigned.map((repo) => `<li><strong>${escapeHtml(repoName(repo))}</strong><span>${escapeHtml(repo)}</span></li>`).join('')}</ul>
  </details>`;
}

function renderRepoOptions() {
  const all = [...new Set([workspaceRepo, ...availableRepos.map(normalizedRepo)].filter(Boolean))];
  const query = repoSearch.value.trim().toLocaleLowerCase();
  const matches = all.filter((repo) => `${repoName(repo)} ${repo} ${repo === workspaceRepo ? 'current workspace' : ''}`.toLocaleLowerCase().includes(query));
  el('new-ticket-repo-results').textContent = `${matches.length} of ${all.length} repositories`;
  repoOptionsEl.innerHTML = matches.length ? matches.map((repo) => `
    <label class="repo-option">
      <input type="checkbox" value="${escapeHtml(repo)}" ${selectedTaskRepos.has(repo) ? 'checked' : ''} />
      <span><strong>${escapeHtml(repoName(repo))}${repo === workspaceRepo ? ' <small>Current workspace</small>' : ''}</strong><span class="repo-option-path">${escapeHtml(repo)}</span></span>
    </label>`).join('') : '<div class="repo-no-results">No repositories match your search.</div>';
}

function renderSelectedRepos() {
  const count = selectedTaskRepos.size;
  el('new-ticket-repo-count').textContent = count ? `${count} ${count === 1 ? 'repository' : 'repositories'} selected` : 'Choose repositories';
  el('new-ticket-create').disabled = count === 0;
  newTicketRepos.innerHTML = [...selectedTaskRepos].map((repo) => `
    <button type="button" class="repo-chip on" data-repo="${escapeHtml(repo)}" title="${escapeHtml(repo)}" aria-label="Remove ${escapeHtml(repoName(repo))} (${escapeHtml(repo)})">
      <span class="selected-repo-name">${escapeHtml(repoName(repo))}</span><span aria-hidden="true">×</span>
    </button>`).join('');
}

function openNewTicketModal() {
  el('new-ticket-error').textContent = '';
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

  selectedTaskRepos.clear();
  if (workspaceRepo) selectedTaskRepos.add(workspaceRepo);
  repoSearch.value = '';
  repoPicker.open = false;
  renderRepoOptions();
  renderSelectedRepos();
  newTicketModal.hidden = false;
  newTicketTitle.focus();
}

function closeNewTicketModal() {
  repoPicker.open = false;
  newTicketModal.hidden = true;
  addTicketBtn.focus();
}

async function createNewTicket() {
  const title = newTicketTitle.value.trim();
  if (!title || !selectedTaskRepos.size) return;
  const desc = newTicketDesc.value.trim();
  const repos = [...selectedTaskRepos];
  const components = newTicketComponents.value
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
  const sizing = newTicketSizing.value || null;
  const sprint = (newTicketSprint && newTicketSprint.value) || null;
  const agent = (newTicketCli && newTicketCli.value) || null;

  if (hasTauri()) {
    try {
      const created = await invoke('create_ticket', { draft: {
        title,
        description: desc,
        repos,
        components,
        sizing,
        sprint,
        agent
      } });
      closeNewTicketModal();
      await loadTickets();
      // Remote providers may not persist a local CLI preference in their ticket fields.
      const task = tickets.find((t) => t.id === created.id);
      if (task && agent) {
        task.agent = agent;
        ticketMeta[task.id].agent = agent;
      }
      await selectTicket(created.id);
      return;
    } catch (e) {
      console.warn('create_ticket failed', e);
      el('new-ticket-error').textContent = `Could not create task: ${e}`;
      return;
    }
  }
  // Fallback (non-Tauri)
  closeNewTicketModal();
  const id = 'LOCAL-' + String(tickets.length + 1).padStart(3, '0');
  tickets.unshift({ id, title, status: 'to_do', provider: 'localmarkdown', repos, sprint, sizing, components, agent });
  seedMeta();
  renderTickets();
  await selectTicket(id);
}

async function selectTicket(id) {
  selectedId = id;
  el('diff-btn').disabled = false;
  const t = tickets.find((x) => x.id === id);
  if (!t) return;
  const session = taskSessions.get(id);
  agentSelect.disabled = session?.state === 'running';
  agentSelect.value = (agentSelect.disabled ? session.agent : t.agent) || ticketMeta[id]?.agent || 'claude';
  ticketTitleEl.textContent = `${t.id} · ${t.title}`;
  ticketPathEl.textContent = session?.worktree_path || 'Preparing isolated worktree…';
  el('terminal-notice').hidden = true;
  el('stop-btn').disabled = session?.state !== 'running';
  renderTickets(); renderRepoSummary(t);
  if (!hasTauri()) {
    termLine('Interactive terminals require the HoldPoint desktop app.');
    return;
  }
  if (!terminalWorkspace) { termLine('Terminal emulator failed to load. Rebuild the bundled terminal assets.'); return; }
  try {
    await terminalWorkspace.open(id, async () => {
      if (session) return session;
      return invoke('spawn_agent', { ticket_id: id, agent: t.agent || ticketMeta[id]?.agent || 'claude', restart: false, rows: 24, cols: 80 });
    });
    if (selectedId === id) {
      sessionUpdated(terminalWorkspace.current().session);
      terminalWorkspace.focus();
    }
  } catch (e) {
    if (selectedId === id) { ticketPathEl.textContent = 'Session could not start'; termLine(String(e)); }
  }
}

async function stopAgent() {
  const view = terminalWorkspace?.current();
  if (!view) return;
  try { await invoke('stop_agent', { session_id: view.session.session_id }); }
  catch (e) { termLine(String(e)); }
}

async function restartAgent() {
  if (!selectedId || !hasTauri()) return;
  const id = selectedId;
  const agent = agentSelect.value;
  const btn = el('restart-btn'); btn.disabled = true;
  try {
    const session = await invoke('spawn_agent', { ticket_id: id, agent, restart: true, rows: 24, cols: 80 });
    terminalWorkspace.attach(session);
    if (selectedId === id) { el('terminal-notice').hidden = true; terminalWorkspace.focus(); }
  } catch (e) { if (selectedId === id) termLine(String(e)); }
  finally { btn.disabled = false; }
}

// ---------------------------------------------------------------- helpers

function escapeHtml(str) {
  return String(str)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

// ---------------------------------------------------------------- wiring

filterTabsEl.addEventListener('click', (e) => {
  const tab = e.target.closest('.tab');
  if (!tab) return;
  currentFilter = tab.dataset.filter;
  filterTabsEl.querySelectorAll('.tab').forEach((x) => x.classList.toggle('active', x === tab));
  renderTickets();
});

el('stop-btn').addEventListener('click', stopAgent);
el('restart-btn').addEventListener('click', restartAgent);
el('diff-btn').addEventListener('click', () => {
  const task = tickets.find((ticket) => ticket.id === selectedId);
  if (!task) return;
  if (!hasTauri()) { termLine('The diff viewer requires the HoldPoint desktop app.'); return; }
  diffViewer?.open(task.id, task.title);
});

addTicketBtn.addEventListener('click', openNewTicketModal);
el('new-ticket-cancel').addEventListener('click', closeNewTicketModal);
el('new-ticket-create').addEventListener('click', createNewTicket);
newTicketTitle.addEventListener('keydown', (e) => { if (e.key === 'Enter') createNewTicket(); });
newTicketModal.addEventListener('click', (e) => { if (e.target === newTicketModal) closeNewTicketModal(); });
repoSearch.addEventListener('input', renderRepoOptions);
repoOptionsEl.addEventListener('change', (e) => {
  const checkbox = e.target.closest('input[type="checkbox"]');
  if (!checkbox) return;
  if (checkbox.checked) selectedTaskRepos.add(checkbox.value);
  else selectedTaskRepos.delete(checkbox.value);
  renderSelectedRepos();
});
newTicketRepos.addEventListener('click', (e) => {
  const button = e.target.closest('button[data-repo]');
  if (!button) return;
  selectedTaskRepos.delete(button.dataset.repo);
  renderSelectedRepos();
  renderRepoOptions();
  repoPicker.querySelector('summary').focus();
});
repoPicker.addEventListener('toggle', () => {
  if (repoPicker.open) repoSearch.focus();
});
newTicketModal.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape') return;
  e.preventDefault();
  if (repoPicker.open) {
    repoPicker.open = false;
    repoPicker.querySelector('summary').focus();
  } else closeNewTicketModal();
});
document.addEventListener('click', (e) => {
  if (!repoPicker.contains(e.target)) repoPicker.open = false;
  if (!repoSummaryEl.contains(e.target)) {
    const details = repoSummaryEl.querySelector('details');
    if (details) details.open = false;
  }
});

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

// Changing the header CLI stores it as this ticket's preferred agent.
if (agentSelect) {
  agentSelect.addEventListener('change', async () => {
    if (!selectedId || !agentSelect.value) return;
    const t = tickets.find((x) => x.id === selectedId);
    if (t) t.agent = agentSelect.value;
    const meta = ticketMeta[selectedId];
    if (meta && !taskSessions.has(selectedId)) meta.agent = agentSelect.value;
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
  if (typeof TaskDiffViewer !== 'undefined') {
    diffViewer = new TaskDiffViewer({ root: el('diff-modal'), invoke,
      onClose: () => { if (terminalWorkspace?.current()) terminalWorkspace.focus(); else el('diff-btn').focus(); }
    });
  }
  if (hasTauri() && window.Terminal && window.FitAddon) {
    terminalWorkspace = new TerminalWorkspace({
      host: terminalEl, invoke, Terminal: window.Terminal, FitAddon: window.FitAddon.FitAddon,
      onSession: sessionUpdated,
      onError: (error, ticketId) => { if (selectedId === ticketId) termLine(String(error)); }
    });
  }
  await loadSettings();
  await loadRepos();
  applyMode();
  await loadSprints();
  await loadTickets();
  await restoreSessions();
  if (tickets.length) {
    await selectTicket(tickets[0].id);
  }
})();

// HoldPoint UI — wired to Tauri commands via window.__TAURI__.invoke.
// Falls back to mock data when running outside Tauri (e.g. via file://).

const tickets = [
  { id: 'ENG-412', title: 'Fix auth bug' },
  { id: 'ENG-413', title: 'Add dark mode' },
  { id: 'ENG-414', title: 'Improve CI logs' }
];

const ticketList = document.getElementById('ticket-list');
const terminal = document.getElementById('terminal');
const badges = document.getElementById('badges');
const agentSelect = document.getElementById('agent-select');
const restoreBtn = document.getElementById('restore-btn');

let selectedTicket = null;
let selectedSessionId = null;

// Current attention badge per session.
const sessionStates = {};

// Try to use Tauri IPC; otherwise fall back to mock data.
async function loadTickets() {
  if (window.__TAURI__ && window.__TAURI__.invoke) {
    try {
      const t = await window.__TAURI__.invoke('fetch_tickets');
      if (Array.isArray(t)) { tickets.length = 0; tickets.push(...t); }
    } catch (e) {
      console.warn('fetch_tickets failed, using mock', e);
    }
  }
  renderTickets();
}

async function restoreSessions() {
  if (window.__TAURI__ && window.__TAURI__.invoke) {
    try {
      const db_path = './holdpoint.db';
      const sessions = await window.__TAURI__.invoke('restore_sessions', { db_path });
      console.log('restored sessions:', sessions);
      // TODO: populate UI with session cards, etc.
    } catch (e) {
      console.warn('restore_sessions failed, db may not exist yet', e);
    }
  }
}

function renderTickets() {
  ticketList.innerHTML = tickets.map(t => `<li>${t.id}: ${t.title}</li>`).join('');
}

// Spawn an agent session for a ticket via the spawn_agent command.
async function spawnAgent(ticket) {
  if (!window.__TAURI__ || !window.__TAURI__.invoke) return;
  const agent = agentSelect.value || 'claude';
  try {
    const res = await window.__TAURI__.invoke('spawn_agent', {
      ticket_id: ticket.id,
      ticket_title: ticket.title,
      agent: agent
    });
    selectedSessionId = res.session_id;
    sessionStates[res.session_id] = res.state;
    renderBadges();
    return res;
  } catch (e) {
    console.warn('spawn_agent failed', e);
  }
}

// Stream PTY output chunks for a session via stream_pty_output.
async function streamPTYChunks(id, agent) {
  if (!window.__TAURI__ || !window.__TAURI__.invoke) return;
  const chunks = [
    `> task ${id} starting\n`,
    `> running agent for ${id}\n`,
    `> [output] agent working on ${id}\n`,
    `> [output] more detail about ${id}\n`,
    `> [output] agent ready\n`,
    `> task ${id} complete\n`
  ];
  for (const chunk of chunks) {
    try {
      const state = await window.__TAURI__.invoke('stream_pty_output', {
        session_id: id,
        chunk: chunk,
        agent: agent || 'claude'
      });
      // Update badge from the returned state string
      if (state && state.state) {
        sessionStates[id] = state.state;
        renderBadges();
      }
    } catch (e) {
      console.warn('stream_pty_output failed', e);
    }
  }
}

function stateBadgeText(state) {
  switch (state) {
    case 'needs_approval': return 'Needs Approval';
    case 'running': return 'Running';
    case 'idle': return 'Idle';
    default: return 'Idle';
  }
}

function renderBadges() {
  let text = 'Idle';
  if (selectedSessionId && sessionStates[selectedSessionId]) {
    text = stateBadgeText(sessionStates[selectedSessionId]);
  }
  if (text === 'Needs Approval') {
    badges.innerHTML = `<span class="badge needs-approval">Needs Approval</span>`;
  } else if (text === 'Running') {
    badges.innerHTML = `<span class="badge running">Running</span>`;
  } else {
    badges.innerHTML = `<span class="badge idle">Idle</span>`;
  }
}

async function selectTicket(id) {
  selectedTicket = id;
  const ticket = tickets.find(t => t.id === id);
  if (window.Terminal && selectedTicket) {
    terminal.textContent = `> running agent for ${selectedTicket}\n> task started\n> needs approval\n`;
  }
  const items = ticketList.querySelectorAll('li');
  for (const li of items) {
    li.classList.toggle('selected', li.textContent.startsWith(id + ':'));
  }
  // Spawn an agent session for the ticket and stream PTY output chunks.
  if (ticket) {
    await spawnAgent(ticket);
    const agent = agentSelect.value || 'claude';
    await streamPTYChunks(selectedSessionId || id, agent);
  }
}

// Agent selector: just log for now.
agentSelect.addEventListener('change', e => {
  console.log('agent changed to', e.target.value);
});

// Restore Sessions button handler.
restoreBtn.addEventListener('click', restoreSessions);

// Initialize xterm if loaded (from CDN).
if (window.Terminal) {
  const term = new window.Terminal({ screenElement: document.getElementById('terminal') });
  term.open();
  // Fallback: hide the original div and let xterm take over its container.
  const orig = document.getElementById('terminal');
  orig.style.display = 'none';
}

loadTickets();
restoreSessions();

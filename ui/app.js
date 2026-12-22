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

async function streamPTYChunks(id) {
  // Simulate streaming PTY output chunks to the backend via stream_pty_output
  const chunks = [
    `> task ${id} starting\n`,
    `> running agent for ${id}\n`,
    `> [output] agent working on ${id}\n`,
    `> [output] more detail about ${id}\n`,
    `> [output] agent ready\n`,
    `> task ${id} complete\n`
  ];
  for (const chunk of chunks) {
    if (window.__TAURI__ && window.__TAURI__.invoke) {
      try {
        await window.__TAURI__.invoke('stream_pty_output', { session_id: id, chunk });
      } catch (e) {
        console.warn('stream_pty_output failed', e);
      }
    }
  }
}

async function selectTicket(id) {
  selectedTicket = id;
  if (window.Terminal && selectedTicket) {
    terminal.textContent = `> running agent for ${selectedTicket}\n> task started\n> needs approval\n`;
  }
  badges.innerHTML = `<span class="badge needs-approval">Needs Approval</span>`;
  const items = ticketList.querySelectorAll('li');
  for (const li of items) {
    li.classList.toggle('selected', li.textContent.startsWith(id + ':'));
  }
  // Stream PTY output chunks for this ticket
  await streamPTYChunks(id);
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

/* Backend sessions outlive these views. No view operation implicitly stops a PTY. */
class TerminalWorkspace {
  constructor({ host, invoke, Terminal, FitAddon, onSession, onError }) {
    Object.assign(this, { host, invoke, Terminal, FitAddon, onSession, onError });
    this.views = new Map();
    this.pending = new Map();
    this.selected = null;
    this.observer = new ResizeObserver(() => this.fit());
    this.observer.observe(host);
  }

  async open(ticketId, launch) {
    this.selected = ticketId;
    this.show();
    if (!this.views.has(ticketId)) {
      if (!this.pending.has(ticketId)) {
        const pending = launch().then((session) => this.attach(session))
          .finally(() => this.pending.delete(ticketId));
        this.pending.set(ticketId, pending);
      }
      await this.pending.get(ticketId);
    }
    this.show();
  }

  attach(session) {
    const previous = this.views.get(session.ticket_id);
    if (previous && previous.session.session_id === session.session_id) return previous;
    if (previous) { previous.retired = true; clearTimeout(previous.timer); previous.term.dispose(); previous.node.remove(); }
    const node = document.createElement('div');
    node.className = 'terminal-session';
    node.hidden = session.ticket_id !== this.selected;
    this.host.appendChild(node);
    const term = new this.Terminal({
      cursorBlink: true, scrollback: 10000, fontSize: 13,
      fontFamily: 'Menlo, Consolas, monospace',
      theme: { background: '#070a0f', foreground: '#cfd8e3' },
      cols: session.cols, rows: session.rows,
      allowProposedApi: false
    });
    const fit = new this.FitAddon();
    term.loadAddon(fit); term.open(node);
    const view = { session, node, term, fit, offset: 0, retired: false, input: Promise.resolve() };
    this.views.set(session.ticket_id, view);
    // Capture this view's ID, never a mutable globally selected session ID.
    term.onData((data) => this.send(view, data));
    this.onSession(session);
    if (session.state === 'interrupted') {
      term.writeln(session.error);
    } else {
      this.poll(view);
    }
    this.show();
    return view;
  }

  show() {
    for (const [ticket, view] of this.views) view.node.hidden = ticket !== this.selected;
    this.fit();
  }

  fit() {
    const view = this.views.get(this.selected);
    if (!view || view.node.hidden || !this.host.clientWidth || !this.host.clientHeight) return;
    view.fit.fit();
    const { rows, cols } = view.term;
    if (view.session.rows === rows && view.session.cols === cols) return;
    view.session.rows = rows; view.session.cols = cols;
    if (view.session.state === 'running') {
      this.invoke('resize_pty', { session_id: view.session.session_id, rows, cols })
        .catch((error) => this.onError(error, view.session.ticket_id));
    }
  }

  send(view, data) {
    if (view.retired || view.session.state !== 'running') return Promise.resolve();
    view.input = view.input.then(() => this.invoke('send_pty_input', {
      session_id: view.session.session_id, data
    })).catch((error) => this.onError(error, view.session.ticket_id));
    return view.input;
  }

  async poll(view) {
    try {
      const batch = await this.invoke('read_pty_output', {
        session_id: view.session.session_id, offset: view.offset
      });
      if (view.retired) return;
      if (batch.truncated) {
        view.term.reset();
        view.term.writeln('[Older terminal output exceeded the 16 MiB replay buffer.]');
      }
      view.session = batch.session;
      // xterm's streaming UTF-8 decoder preserves code points split across PTY reads.
      if (batch.bytes.length) {
        await new Promise((resolve) => view.term.write(new Uint8Array(batch.bytes), resolve));
      }
      if (view.retired) return;
      view.offset = batch.offset;
      this.onSession(batch.session);
      if (batch.eof && batch.session.state !== 'running') {
        view.term.writeln(`\r\n[${batch.session.state}; exit ${batch.session.exit_code ?? 'unknown'}]`);
        if (batch.session.error) view.term.writeln(batch.session.error);
        return;
      }
      view.timer = setTimeout(() => this.poll(view), this.selected === view.session.ticket_id ? 40 : 200);
    } catch (error) {
      if (!view.retired) {
        this.onError(error, view.session.ticket_id);
        // A temporary IPC failure does not discard session identity or output position.
        view.timer = setTimeout(() => this.poll(view), 1000);
      }
    }
  }

  focus() { this.views.get(this.selected)?.term.focus(); }
  current() { return this.views.get(this.selected); }
}
if (typeof module !== 'undefined') module.exports = { TerminalWorkspace };

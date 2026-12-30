// Read-only task worktree review. Opening or closing this view never touches a PTY.
function escapeDiffText(text) {
  return String(text).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}
function renderPatch(patch) {
  let inHunk = false;
  return patch.split('\n').map((line) => {
    let cls = 'diff-context';
    if (line.startsWith('diff ')) { inHunk = false; cls = 'diff-meta'; }
    else if (line.startsWith('@@')) { inHunk = true; cls = 'diff-hunk'; }
    else if (inHunk && line.startsWith('+')) cls = 'diff-add';
    else if (inHunk && line.startsWith('-')) cls = 'diff-remove';
    else if (/^(diff |index |--- |\+\+\+ |new file |deleted file |old mode |new mode |rename |similarity |Binary )/.test(line)) cls = 'diff-meta';
    else if (line.startsWith('+')) cls = 'diff-add';
    else if (line.startsWith('-')) cls = 'diff-remove';
    return `<span class="diff-line ${cls}">${escapeDiffText(line) || ' '}</span>`;
  }).join('');
}

class TaskDiffViewer {
  constructor({ root, invoke, onClose }) {
    Object.assign(this, { root, invoke, onClose });
    this.repos = [];
    this.generation = 0;
    this.fileRequest = 0;
    this.get = (id) => root.querySelector(`#${id}`);
    this.get('diff-close').addEventListener('click', () => this.close());
    this.get('diff-refresh').addEventListener('click', () => this.refresh());
    this.get('diff-repository').addEventListener('change', () => this.selectRepository());
    this.get('diff-files').addEventListener('click', (event) => {
      const button = event.target.closest('button[data-file]');
      if (button) this.selectFile(Number(button.dataset.file));
    });
    root.addEventListener('click', (event) => { if (event.target === root) this.close(); });
    root.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') { event.preventDefault(); this.close(); }
      if (event.key === 'Tab') {
        const controls = [...root.querySelectorAll('button:not(:disabled), select:not(:disabled), [tabindex="0"]')];
        const first = controls[0]; const last = controls[controls.length - 1];
        if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last?.focus(); }
        else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first?.focus(); }
      }
    });
  }

  async open(ticketId, title) {
    this.ticketId = ticketId;
    this.repos = [];
    this.file = null;
    this.get('diff-title').textContent = `${ticketId} · ${title}`;
    this.get('diff-repository').innerHTML = '';
    this.root.hidden = false;
    this.get('diff-close').focus();
    await this.refresh();
  }

  close() {
    this.generation++; this.fileRequest++;
    this.root.hidden = true;
    this.onClose?.();
  }

  async refresh() {
    const generation = ++this.generation;
    this.fileRequest++;
    const previousRepo = this.get('diff-repository').value;
    const previousFile = this.file;
    this.repos = []; this.repo = null; this.file = null;
    this.get('diff-worktree').textContent = '';
    this.get('diff-refresh').disabled = true;
    this.get('diff-repository').disabled = true;
    this.get('diff-status').textContent = 'Loading changes…';
    this.get('diff-files').innerHTML = '';
    this.get('diff-patch').innerHTML = '';
    this.get('diff-file-title').textContent = 'Select a file';
    this.get('diff-file-notice').textContent = '';
    try {
      const repos = await this.invoke('list_task_changes', { ticket_id: this.ticketId });
      if (generation !== this.generation) return;
      this.repos = repos;
      this.get('diff-repository').innerHTML = repos.map((repo) => `<option value="${escapeDiffText(repo.name)}">${escapeDiffText(repo.name)} (${repo.files.length})</option>`).join('');
      this.get('diff-repository').value = repos.some((repo) => repo.name === previousRepo) ? previousRepo : repos[0]?.name || '';
      this.selectRepository(previousRepo === this.get('diff-repository').value ? previousFile : null);
    } catch (error) {
      if (generation === this.generation) this.get('diff-status').textContent = `Could not load changes: ${error}`;
    } finally {
      if (generation === this.generation) {
        this.get('diff-refresh').disabled = false;
        this.get('diff-repository').disabled = this.repos.length < 2;
      }
    }
  }

  selectRepository(previousFile = null) {
    this.fileRequest++;
    const repo = this.repos.find((item) => item.name === this.get('diff-repository').value);
    this.repo = repo; this.file = null;
    this.get('diff-patch').innerHTML = '';
    this.get('diff-file-title').textContent = 'Select a file';
    this.get('diff-file-notice').textContent = '';
    if (!repo) { this.get('diff-status').textContent = 'No repositories assigned to this task.'; return; }
    this.get('diff-worktree').textContent = repo.path;
    this.get('diff-status').textContent = repo.error || (repo.files.length ? `${repo.files.length} file ${repo.files.length === 1 ? 'change' : 'changes'}` : 'No uncommitted changes in this worktree.');
    let layer = '';
    this.get('diff-files').innerHTML = repo.files.map((file, index) => {
      const heading = file.layer !== layer ? `<li class="diff-group">${escapeDiffText(file.layer)}</li>` : '';
      layer = file.layer;
      const description = `${file.path}${file.previous_path ? ` (from ${file.previous_path})` : ''}`;
      return `${heading}<li><button class="diff-file" type="button" data-file="${index}" title="${escapeDiffText(description)}">
        <span>${escapeDiffText(file.path)}</span><small>${escapeDiffText(file.status.replace(/_/g, ' '))}</small>
      </button></li>`;
    }).join('');
    if (repo.files.length) {
      const previous = previousFile ? repo.files.findIndex((file) => file.path === previousFile.path && file.layer === previousFile.layer) : -1;
      this.selectFile(previous < 0 ? 0 : previous);
    }
  }

  async selectFile(index) {
    const repo = this.repo;
    const file = repo?.files[index];
    if (!file) return;
    this.file = file;
    const request = ++this.fileRequest;
    const generation = this.generation;
    this.get('diff-files').querySelectorAll('button[data-file]').forEach((button) => {
      const selected = Number(button.dataset.file) === index;
      button.classList.toggle('active', selected);
      button.setAttribute('aria-pressed', String(selected));
    });
    this.get('diff-file-title').textContent = `${file.path} · ${file.layer}`;
    this.get('diff-file-notice').textContent = 'Loading diff…';
    this.get('diff-patch').innerHTML = '';
    try {
      const result = await this.invoke('read_task_diff', { ticket_id: this.ticketId, repository: repo.name, path: file.path, layer: file.layer });
      if (generation !== this.generation || request !== this.fileRequest) return;
      this.get('diff-file-notice').textContent = result.binary ? 'Binary or large file: text preview unavailable.' : result.truncated ? 'Large diff: showing a limited preview.' : !result.patch ? 'No text differences available. Refresh if the file has changed.' : '';
      this.get('diff-patch').innerHTML = renderPatch(result.patch);
      this.get('diff-patch').scrollTop = 0;
      this.get('diff-patch').scrollLeft = 0;
    } catch (error) {
      if (generation === this.generation && request === this.fileRequest) this.get('diff-file-notice').textContent = `Could not load diff: ${error}`;
    }
  }
}
if (typeof module !== 'undefined') module.exports = { TaskDiffViewer, renderPatch };

const fs = require('node:fs');
const path = require('node:path');

function releaseNotes(version, changelog) {
  const lines = changelog.split(/\r?\n/);
  const start = lines.findIndex((line) => line.startsWith(`## [${version}]`));
  if (start < 0) throw new Error(`CHANGELOG.md has no entry for ${version}`);
  const next = lines.findIndex((line, index) => index > start && /^## \[/.test(line));
  const body = lines.slice(start + 1, next < 0 ? undefined : next)
    .filter((line) => !/^\[[^\]]+\]: /.test(line)).join('\n').trim();
  if (!body) throw new Error(`CHANGELOG.md has no release notes for ${version}`);
  return `HoldPoint ${version}\n\n${body}\n`;
}

if (require.main === module) {
  const root = path.resolve(__dirname, '..');
  const config = JSON.parse(fs.readFileSync(path.join(root, 'src-tauri/tauri.conf.json'), 'utf8'));
  const cargo = fs.readFileSync(path.join(root, 'src-tauri/Cargo.toml'), 'utf8');
  const cargoVersion = cargo.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
  if (cargoVersion !== config.version) throw new Error('Cargo.toml and tauri.conf.json versions must match');
  if (process.env.GITHUB_REF_TYPE === 'tag' && process.env.GITHUB_REF_NAME !== `v${config.version}`) {
    throw new Error(`Release tag must be v${config.version}`);
  }
  const notes = releaseNotes(config.version, fs.readFileSync(path.join(root, 'CHANGELOG.md'), 'utf8'));
  if (process.env.GITHUB_OUTPUT) {
    const delimiter = `notes_${require('node:crypto').randomUUID()}`;
    fs.appendFileSync(process.env.GITHUB_OUTPUT, `notes<<${delimiter}\n${notes}\n${delimiter}\n`);
  }
  process.stdout.write(notes);
}
module.exports = { releaseNotes };
